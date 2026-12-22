//! Limits password guessing and stops half-open connections from crowding out the owner.

use std::collections::HashMap;
use std::net::{IpAddr, Shutdown, TcpStream};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MAX_FAILURES: u32 = 8;
const WINDOW: Duration = Duration::from_secs(300);
const HANDSHAKE_LIMIT: Duration = Duration::from_secs(15);
const MAX_PENDING: usize = 256;
const MAX_PENDING_PER_IP: usize = 12;

struct Pending {
    id: u64,
    ip: IpAddr,
    since: Instant,
    stream: TcpStream,
}

#[derive(Default)]
struct State {
    failures: HashMap<IpAddr, (u32, Instant)>,
    pending: Vec<Pending>,
    next: u64,
}

#[derive(Default)]
pub struct Guard(Mutex<State>);

/// One attacker usually controls a whole IPv6 /64, so that counts as one address.
fn key(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => {
            let mut s = v6.segments();
            s[4..].fill(0);
            IpAddr::V6(s.into())
        }
        v4 => v4,
    }
}

impl Guard {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn blocked(&self, ip: IpAddr) -> bool {
        self.state().failures.get(&key(ip)).is_some_and(|(n, t)| *n >= MAX_FAILURES && t.elapsed() < WINDOW)
    }

    /// Returns true when this failure is the one that locks the address out.
    pub fn failed(&self, ip: IpAddr) -> bool {
        let mut s = self.state();
        s.failures.retain(|_, (_, t)| t.elapsed() < WINDOW);
        let e = s.failures.entry(key(ip)).or_insert((0, Instant::now()));
        e.0 += 1;
        e.1 = Instant::now();
        e.0 == MAX_FAILURES
    }

    pub fn succeeded(&self, ip: IpAddr) {
        self.state().failures.remove(&key(ip));
    }

    /// Track a connection that has not signed in yet. When full, the oldest gives way.
    pub fn begin(&self, ip: IpAddr, stream: TcpStream) -> Option<u64> {
        let ip = key(ip);
        let mut s = self.state();
        if s.pending.iter().filter(|p| p.ip == ip).count() >= MAX_PENDING_PER_IP {
            return None;
        }
        if s.pending.len() >= MAX_PENDING {
            let _ = s.pending.remove(0).stream.shutdown(Shutdown::Both);
        }
        s.next += 1;
        let id = s.next;
        s.pending.push(Pending { id, ip, since: Instant::now(), stream });
        Some(id)
    }

    pub fn end(&self, id: u64) {
        self.state().pending.retain(|p| p.id != id);
    }

    /// Hang up on handshakes that are taking too long. Called once a second.
    pub fn sweep(&self) {
        let mut s = self.state();
        // Drop expired lock-outs so the table cannot keep growing after an attack stops.
        s.failures.retain(|_, (_, t)| t.elapsed() < WINDOW);
        s.pending.retain(|p| {
            let keep = p.since.elapsed() < HANDSHAKE_LIMIT;
            if !keep {
                let _ = p.stream.shutdown(Shutdown::Both);
            }
            keep
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locks_one_address_only() {
        let g = Guard::default();
        let (bad, good): (IpAddr, IpAddr) = ("203.0.113.9".parse().unwrap(), "203.0.113.10".parse().unwrap());
        for i in 1..=MAX_FAILURES {
            assert!(!g.blocked(bad));
            assert_eq!(g.failed(bad), i == MAX_FAILURES);
        }
        assert!(g.blocked(bad));
        assert!(g.blocked("::ffff:203.0.113.9".parse().unwrap()));
        assert!(!g.blocked(good));
    }

    #[test]
    fn success_clears_failures() {
        let g = Guard::default();
        let ip: IpAddr = "2001:db8::1".parse().unwrap();
        for _ in 1..MAX_FAILURES {
            g.failed(ip);
        }
        g.succeeded(ip);
        assert!(!g.failed("2001:db8::2".parse().unwrap()));
    }
}
