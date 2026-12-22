use crate::{audit::Audit, config::Config, files, guard::Guard, platform, shell, system};
use lifeline_proto::*;
use serde::Serialize;
use serde_json::Value;
use socket2::{Domain, Protocol, SockAddr, Socket, TcpKeepalive, Type};
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

pub struct Server {
    config_path: PathBuf,
    config: Mutex<Config>,
    audit: Audit,
    guard: Guard,
    welcome: Welcome,
    last_sign_in: Mutex<Vec<(String, u64)>>,
}

fn listen(port: u16, local: bool) -> io::Result<TcpListener> {
    if local {
        return TcpListener::bind((Ipv4Addr::LOCALHOST, port));
    }
    let v6 = || -> io::Result<Socket> {
        let s = Socket::new(Domain::IPV6, Type::STREAM, Some(Protocol::TCP))?;
        s.set_only_v6(false)?;
        #[cfg(unix)]
        s.set_reuse_address(true)?;
        s.bind(&SockAddr::from(SocketAddr::from((Ipv6Addr::UNSPECIFIED, port))))?;
        Ok(s)
    };
    // Machines with IPv6 switched off still need the receiver.
    let s = match v6() {
        Ok(s) => s,
        Err(_) => {
            let s = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
            #[cfg(unix)]
            s.set_reuse_address(true)?;
            s.bind(&SockAddr::from(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port))))?;
            s
        }
    };
    s.listen(128)?;
    Ok(s.into())
}

/// Accept connections until `stop` is set. Survives a port that is briefly taken.
/// `local` accepts connections from this machine only, for testing.
pub fn run(config_path: PathBuf, manage_firewall: bool, local: bool, stop: Arc<AtomicBool>) -> io::Result<()> {
    let config = Config::load(&config_path)?;
    let port = config.port;
    let server = Arc::new(Server {
        audit: Audit::new(config_path.with_file_name("audit.log")),
        config_path,
        config: Mutex::new(config),
        guard: Guard::default(),
        welcome: Welcome {
            hostname: sysinfo::System::host_name().unwrap_or_default(),
            os: sysinfo::System::long_os_version().unwrap_or_default().trim().to_string(),
            platform: std::env::consts::OS.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            privileged: platform::privileged(),
        },
        last_sign_in: Mutex::default(),
    });
    platform::prepare();

    {
        let (server, stop) = (server.clone(), stop.clone());
        thread::spawn(move || {
            let mut tick = 0u32;
            while !stop.load(Ordering::Relaxed) {
                server.guard.sweep();
                if manage_firewall && tick % 60 == 0 {
                    let keep = server.config().keep_reachable;
                    for note in platform::keep_port_open(port, keep) {
                        server.audit.log("receiver", note, true);
                    }
                }
                tick = tick.wrapping_add(1);
                thread::sleep(Duration::from_secs(1));
            }
        });
    }

    let listener = loop {
        // The way in that the owner already has always comes first.
        let bound = if !local && platform::reserved_port(port) {
            Err(io::Error::other("this port belongs to the machine's own remote access"))
        } else {
            listen(port, local)
        };
        match bound {
            Ok(l) => break l,
            Err(e) => {
                eprintln!("Port {port}: {e}. Trying again in 5 seconds.");
                for _ in 0..25 {
                    if stop.load(Ordering::Relaxed) {
                        return Ok(());
                    }
                    thread::sleep(Duration::from_millis(200));
                }
            }
        }
    };
    listener.set_nonblocking(true)?;
    // A hard ceiling on connections being handled at once. The guard already caps half-open
    // handshakes; this stops a connection flood (e.g. a botnet) from spawning threads faster
    // than they finish. Comfortably above the guard's own limit, so normal use never hits it.
    const MAX_INFLIGHT: usize = 512;
    let in_flight = Arc::new(AtomicUsize::new(0));
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((s, addr)) => {
                // Over the ceiling: drop the connection now (closing it) instead of doing work.
                if in_flight.load(Ordering::Relaxed) >= MAX_INFLIGHT {
                    continue;
                }
                in_flight.fetch_add(1, Ordering::Relaxed);
                let server = server.clone();
                let counter = in_flight.clone();
                let spawned = thread::Builder::new().spawn(move || {
                    let _ = server.handle(s, addr);
                    counter.fetch_sub(1, Ordering::Relaxed);
                });
                if spawned.is_err() {
                    in_flight.fetch_sub(1, Ordering::Relaxed);
                }
            }
            // Includes running out of handles, which passes once connections close.
            Err(_) => thread::sleep(Duration::from_millis(25)),
        }
    }
    Ok(())
}

/// True when nobody else could administer the machine without this account.
fn last_admin(users: &[User], name: &str) -> bool {
    let usable = |u: &&User| u.admin && u.remote && u.enabled && !u.locked;
    let same = |u: &&User| if cfg!(windows) { u.name.eq_ignore_ascii_case(name) } else { u.name == name };
    // On Linux "locked" accounts can still sign in with SSH keys, so they may be the last way in.
    let counts = |u: &User| u.admin && u.remote && u.enabled && (!u.locked || cfg!(unix));
    users.iter().filter(same).any(counts) && !users.iter().filter(usable).any(|u| !same(&u))
}

fn to_value<T: Serialize>(v: T) -> Result<Value, String> {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

impl Server {
    /// Reread on every sign-in so a new password applies at once. If the file is
    /// deleted or damaged, the last good copy keeps the owner's way in open.
    fn config(&self) -> Config {
        let mut cached = self.config.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(c) = Config::load(&self.config_path) {
            *cached = c;
        }
        cached.clone()
    }

    fn handle(&self, s: TcpStream, addr: SocketAddr) -> io::Result<()> {
        let ip = addr.ip().to_canonical();
        if self.guard.blocked(ip) {
            return Ok(());
        }
        s.set_nonblocking(false)?;
        s.set_nodelay(true)?;
        s.set_read_timeout(Some(Duration::from_secs(10)))?;
        s.set_write_timeout(Some(Duration::from_secs(60)))?;
        let keepalive = TcpKeepalive::new().with_time(Duration::from_secs(30)).with_interval(Duration::from_secs(10));
        let _ = socket2::SockRef::from(&s).set_tcp_keepalive(&keepalive);

        let Some(id) = self.guard.begin(ip, s.try_clone()?) else { return Ok(()) };
        let peer = ip.to_string();
        let result = (|| {
            let mut s = s;
            let hello = auth::server_hello(&mut s)?;
            auth::server(s, &hello, &self.config().verifier()?).map_err(|_| {
                let locked = self.guard.failed(ip);
                self.audit.log(&peer, if locked { "Wrong password. Address locked out for 5 minutes" } else { "Wrong password" }, false);
                io::Error::from(io::ErrorKind::PermissionDenied)
            })
        })();
        self.guard.end(id);
        let (mut rx, mut tx) = result?;
        self.guard.succeeded(ip);

        tx.json(&self.welcome)?;
        let open: Open = rx.json()?;
        rx.get_ref().set_read_timeout(None)?;
        match open {
            Open::Control => {
                self.note_sign_in(&peer);
                rx.get_ref().set_read_timeout(Some(Duration::from_secs(120)))?;
                loop {
                    let req: Request = rx.json()?;
                    let reply = match self.dispatch(&peer, req) {
                        Ok(data) => Reply { error: None, data },
                        Err(e) => Reply { error: Some(e), data: Value::Null },
                    };
                    tx.json(&reply)?;
                }
            }
            Open::Shell { shell, cols, rows } => {
                self.audit.log(&peer, "Opened a terminal", true);
                shell::serve(rx, tx, &shell, cols, rows)
            }
            Open::Screen { session, quality } => {
                self.audit.log(&peer, "Started remote control", true);
                platform::screen(rx, tx, session, quality)
            }
            Open::Transfer => files::serve(&mut rx, &mut tx, &|event, ok| self.audit.log(&peer, event, ok)),
        }
    }

    /// The controller opens many connections, so repeats within 10 minutes are one sign-in.
    fn note_sign_in(&self, peer: &str) {
        let now = crate::audit::now();
        let mut seen = self.last_sign_in.lock().unwrap_or_else(|e| e.into_inner());
        seen.retain(|(_, t)| now.saturating_sub(*t) < 600);
        match seen.iter_mut().find(|(p, _)| p == peer) {
            Some(e) => e.1 = now,
            None => {
                seen.push((peer.into(), now));
                self.audit.log(peer, "Signed in", true);
            }
        }
    }

    fn dispatch(&self, peer: &str, req: Request) -> Result<Value, String> {
        use Request::*;
        let io = |r: io::Result<()>| r.map_err(|e| e.to_string());
        // Everything that changes the machine goes through here and is logged.
        let act = |event: String, r: Result<(), String>| {
            self.audit.log(peer, event, r.is_ok());
            r.map(|_| Value::Null)
        };
        match req {
            Ping => Ok(Value::Null),
            Overview => to_value(system::overview()),
            AccessCheck => to_value(platform::access_check()),
            AccessRepair => {
                let r = platform::access_repair();
                let ok = r.steps.iter().all(|s| s.ok);
                self.audit.log(peer, format!("Repaired {} access", r.after.kind), ok);
                to_value(r)
            }
            Users => to_value(platform::users()?),
            SetPassword { user, password } => act(format!("Changed the password of {user}"), platform::set_password(&user, &password)),
            EnableUser { user, enabled } => {
                let r = if !enabled && platform::users().is_ok_and(|l| last_admin(&l, &user)) {
                    Err("That is the last administrator who can sign in. Enable or create another one first.".into())
                } else {
                    platform::enable_user(&user, enabled)
                };
                act(format!("{} account {user}", if enabled { "Enabled" } else { "Disabled" }), r)
            }
            UnlockUser { user } => act(format!("Unlocked account {user}"), platform::unlock_user(&user)),
            CreateAdmin { user, password } => act(format!("Created administrator {user}"), platform::create_admin(&user, &password)),
            Services => to_value(platform::services()?),
            ServiceAction { name, action } => {
                let risky = matches!(action, ServiceVerb::Stop | ServiceVerb::Restart | ServiceVerb::Disable);
                let short = name.trim_end_matches(".service").to_lowercase();
                let stops = matches!(action, ServiceVerb::Stop | ServiceVerb::Disable);
                let own = name.trim_end_matches(".service").eq_ignore_ascii_case(platform::SERVICE);
                let r = if risky && own {
                    Err("That is the LL Receiver. Stopping it would cut you off.".into())
                } else if (stops || risky && short.starts_with("dbus")) && platform::VITAL_SERVICES.contains(&short.as_str()) {
                    Err("The machine needs that service to start, reach the network or let anyone sign in.".into())
                } else {
                    platform::service_action(&name, action)
                };
                act(format!("Service {name}: {}", format!("{action:?}").to_lowercase()), r)
            }
            Processes => to_value(system::processes()),
            KillProcess { pid } => {
                let r = system::kill(pid);
                let name = r.clone().unwrap_or_default();
                act(format!("Ended process {name} ({pid})").replace("  ", " "), r.map(|_| ()))
            }
            Sessions => to_value(platform::sessions()?),
            SignOutSession { id } => act(format!("Signed out session {id}"), platform::sign_out(id)),
            Power { action } => {
                act(if action == PowerVerb::Restart { "Restarted the machine" } else { "Shut down the machine" }.into(), platform::power(action))
            }
            Audit { limit } => to_value(self.audit.recent(limit)),
            Roots => to_value(platform::roots()),
            ListDir { path } => to_value(files::list(&path).map_err(|e| e.to_string())?),
            Walk { path } => to_value(files::walk(&path).map_err(|e| e.to_string())?),
            MakeDir { path } => act(format!("Created folder {path}"), io(files::make_dir(&path))),
            Rename { from, to } => act(format!("Renamed {from} to {to}"), io(files::rename(&from, &to))),
            Delete { path } => act(format!("Deleted {path}"), io(files::delete(&path))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_administrator_is_protected() {
        let user = |name: &str, admin, enabled, locked| User { name: name.into(), full_name: String::new(), enabled, locked, admin, remote: true, last_logon: 0 };
        let mut l = vec![user("boss", true, true, false), user("guest", false, true, false), user("Administrator", true, false, false), user("old", true, true, true)];
        assert!(last_admin(&l, "boss"), "a disabled and a locked administrator do not count");
        assert!(!last_admin(&l, "guest") && !last_admin(&l, "Administrator") && !last_admin(&l, "nobody"));
        l.push(user("second", true, true, false));
        assert!(!last_admin(&l, "boss"));
    }

    #[test]
    fn ways_in_are_never_taken_or_switched_off() {
        assert!(platform::reserved_port(22) && !platform::reserved_port(DEFAULT_PORT));
        assert!(!cfg!(windows) || platform::reserved_port(3389));
        // The names are compared in lower case.
        for list in [platform::VITAL_SERVICES, platform::VITAL_PROCESSES] {
            assert!(list.iter().all(|n| **n == n.to_lowercase()));
        }
    }
}
