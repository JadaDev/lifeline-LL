//! Blocking client for the LL Receiver, used by the desktop app and the tests.

use lifeline_proto::auth::{self, AuthError};
use lifeline_proto::*;
use serde_json::Value;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

pub use lifeline_proto as proto;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
/// The receiver drops control connections after two idle minutes; reuse ends well before that.
const POOL_IDLE: Duration = Duration::from_secs(45);

pub type Result<T> = std::result::Result<T, String>;

pub struct Conn {
    pub rx: SecureReader<TcpStream>,
    pub tx: SecureWriter<TcpStream>,
}

/// Closes the underlying socket, which unblocks any thread reading from it.
#[derive(Clone)]
pub struct Closer(Arc<TcpStream>);

impl Closer {
    pub fn close(&self) {
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

impl Conn {
    pub fn closer(&self) -> Result<Closer> {
        self.tx.get_ref().try_clone().map(|s| Closer(Arc::new(s))).map_err(|e| e.to_string())
    }

    fn call(&mut self, req: &Request) -> io::Result<Reply> {
        self.tx.json(req)?;
        self.rx.json()
    }
}

/// Split "host", "host:port", "[v6]:port" or a bare IPv6 address.
pub fn parse_address(input: &str) -> Result<(String, u16)> {
    let s = input.trim();
    let port = |p: &str| p.parse::<u16>().ok().filter(|p| *p > 0).ok_or(format!("\"{p}\" is not a valid port"));
    let (host, port) = if let Some(rest) = s.strip_prefix('[') {
        let (host, tail) = rest.split_once(']').ok_or("missing ] in address")?;
        match tail.strip_prefix(':') {
            Some(p) => (host, port(p)?),
            None => (host, DEFAULT_PORT),
        }
    } else if s.matches(':').count() == 1 {
        let (host, p) = s.split_once(':').unwrap();
        (host, port(p)?)
    } else {
        (s, DEFAULT_PORT)
    };
    if host.is_empty() || host.contains(char::is_whitespace) {
        return Err("Enter an IP address or host name".into());
    }
    Ok((host.to_string(), port))
}

fn dial(host: &str, port: u16, timeout: Duration) -> Result<TcpStream> {
    let addrs = (host, port)
        .to_socket_addrs()
        .map_err(|_| format!("Could not find a machine called {host}"))?;
    let mut last = format!("{host} has no address");
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(s) => return Ok(s),
            Err(e) => {
                last = match e.kind() {
                    io::ErrorKind::TimedOut => format!(
                        "{host} did not answer on port {port}. It may be off, or a firewall is blocking the port."
                    ),
                    io::ErrorKind::ConnectionRefused => {
                        format!("{host} is up, but nothing is listening on port {port}. The receiver may not be running.")
                    }
                    _ => format!("Could not reach {host}: {e}"),
                }
            }
        }
    }
    Err(last)
}

/// Time a bare TCP connection. Sends nothing, so it never counts as a sign-in attempt.
pub fn probe(host: &str, port: u16) -> Result<Duration> {
    let addr = (host, port).to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("no address")?;
    let t = Instant::now();
    TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| e.to_string())?;
    Ok(t.elapsed())
}

pub struct Client {
    host: String,
    port: u16,
    password: Zeroizing<String>,
    pool: Mutex<Vec<(Conn, Instant)>>,
    pub welcome: Welcome,
}

impl Client {
    pub fn connect(host: &str, port: u16, password: &str) -> Result<Client> {
        let (conn, welcome) = open(host, port, password, &Open::Control)?;
        Ok(Client {
            host: host.into(),
            port,
            password: Zeroizing::new(password.into()),
            pool: Mutex::new(vec![(conn, Instant::now())]),
            welcome,
        })
    }

    pub fn open(&self, what: &Open) -> Result<Conn> {
        open(&self.host, self.port, &self.password, what).map(|(c, _)| c)
    }

    pub fn call(&self, req: &Request) -> Result<Value> {
        let mut conn = self.idle_conn()?;
        let reply = conn.call(req).map_err(|e| {
            // Not retried: the receiver may already have carried out the request.
            format!("Lost the connection before the machine answered: {e}")
        })?;
        self.pool.lock().unwrap().push((conn, Instant::now()));
        match reply.error {
            Some(e) => Err(e),
            None => Ok(reply.data),
        }
    }

    pub fn get<T: serde::de::DeserializeOwned>(&self, req: &Request) -> Result<T> {
        serde_json::from_value(self.call(req)?).map_err(|e| e.to_string())
    }

    /// A pooled connection that has just proven to be alive, or a new one.
    fn idle_conn(&self) -> Result<Conn> {
        loop {
            let Some((mut conn, since)) = self.pool.lock().unwrap().pop() else { break };
            if since.elapsed() < Duration::from_secs(2)
                || (since.elapsed() < POOL_IDLE && conn.call(&Request::Ping).is_ok())
            {
                return Ok(conn);
            }
        }
        self.open(&Open::Control)
    }

    /// Download one file, or everything below a folder, into `dest_dir`.
    pub fn download(
        &self,
        path: &str,
        is_dir: bool,
        dest_dir: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Summary> {
        let name = safe_name(base_name(path));
        let mut skipped = Vec::new();
        let (root, files) = if is_dir {
            let report: WalkReport = self.get(&Request::Walk { path: path.into() })?;
            skipped = report.skipped;
            (unique(&dest_dir.join(name)), report.files)
        } else {
            let file = WalkFile { path: path.into(), relative: vec![name], size: 0 };
            (dest_dir.to_path_buf(), vec![file])
        };
        fs::create_dir_all(&root).map_err(|e| e.to_string())?;

        let total: u64 = files.iter().map(|f| f.size).sum();
        let mut remote = self.fetcher()?;
        let mut done = 0u64;
        let mut saved = 0usize;
        let count = files.len();
        for (i, f) in files.iter().enumerate() {
            let mut target = root.clone();
            // The names come from a machine that may be compromised: never let one
            // climb out of the destination folder.
            target.extend(f.relative.iter().map(|c| safe_name(c)));
            if let Some(dir) = target.parent() {
                fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            let target = unique(&target);
            let size = match remote.begin(&f.path) {
                Ok(size) => size,
                Err(Failure::File(message)) if is_dir => {
                    skipped.push(format!("{}: {message}", f.path));
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            let total = if is_dir { total } else { size };
            let part = PathBuf::from(format!("{}.part", target.display()));
            let result = (|| -> Result<bool> {
                let mut out = File::create(&part).map_err(|e| format!("{}: {e}", part.display()))?;
                let copied = remote.copy(&mut out, cancel, &mut |n| {
                    done += n;
                    progress(Progress { done, total, file: i + 1, files: count });
                });
                match copied {
                    Ok(()) => Ok(true),
                    Err(Failure::File(message)) if is_dir => {
                        skipped.push(format!("{}: {message}", f.path));
                        Ok(false)
                    }
                    Err(e) => Err(e.into()),
                }
            })();
            match result {
                Ok(true) => {
                    fs::rename(&part, &target).map_err(|e| e.to_string())?;
                    saved += 1;
                }
                Ok(false) => {
                    let _ = fs::remove_file(&part);
                }
                Err(e) => {
                    let _ = fs::remove_file(&part);
                    return Err(e);
                }
            }
        }
        Ok(Summary { files: saved, bytes: done, skipped })
    }

    /// Read files from the machine one after another, over a connection of their own.
    pub fn fetcher(&self) -> Result<Fetcher> {
        self.open(&Open::Transfer).map(Fetcher)
    }

    pub fn upload(
        &self,
        local: &Path,
        remote: &str,
        overwrite: bool,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Summary> {
        let mut file = File::open(local).map_err(|e| format!("{}: {e}", local.display()))?;
        let meta = file.metadata().map_err(|e| e.to_string())?;
        if meta.is_dir() {
            return Err("Folders can't be uploaded. Zip the folder first.".into());
        }
        self.send(&mut file, meta.len(), remote, overwrite, cancel, progress)
    }

    /// Write `size` bytes from `from` to a file on the machine. The old file stays until all of it has arrived.
    pub fn send(
        &self,
        from: &mut dyn Read,
        size: u64,
        remote: &str,
        overwrite: bool,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Summary> {
        let mut conn = self.open(&Open::Transfer)?;
        conn.tx.json(&TransferRequest::Put { path: remote.into(), size, overwrite }).map_err(lost)?;
        match conn.rx.json().map_err(lost)? {
            TransferReply::Ready { .. } => {}
            TransferReply::Error { message } => return Err(message),
            TransferReply::Done => return Err("Unexpected reply from the machine".into()),
        }
        let mut buf = vec![0u8; CHUNK];
        let mut done = 0u64;
        while done < size {
            if cancel.load(Ordering::Relaxed) {
                return Err("Cancelled".into());
            }
            let want = (size - done).min(CHUNK as u64) as usize;
            let n = from.read(&mut buf[..want]).map_err(|e| e.to_string())?;
            if n == 0 {
                return Err("The file got shorter while it was being sent".into());
            }
            if let Err(e) = conn.tx.data(&buf[..n]) {
                // The receiver says why before it hangs up, for example a full disk.
                return Err(match conn.rx.json() {
                    Ok(TransferReply::Error { message }) => message,
                    _ => lost(e),
                });
            }
            done += n as u64;
            progress(Progress { done, total: size, file: 1, files: 1 });
        }
        match conn.rx.json().map_err(lost)? {
            TransferReply::Done => Ok(Summary { files: 1, bytes: done, skipped: vec![] }),
            TransferReply::Error { message } => Err(message),
            TransferReply::Ready { .. } => Err("Unexpected reply from the machine".into()),
        }
    }
}

/// Why a file did not arrive.
#[derive(Debug)]
pub enum Failure {
    /// The machine could not read this file. The next one may still work.
    File(String),
    /// Cancelled, disconnected, or a problem on this computer. The connection is of no further use.
    Stop(String),
}

impl From<Failure> for String {
    fn from(f: Failure) -> String {
        match f {
            Failure::File(m) | Failure::Stop(m) => m,
        }
    }
}

pub struct Fetcher(Conn);

impl Fetcher {
    /// Ask for a file. After `Ok(size)`, `copy` must follow.
    pub fn begin(&mut self, path: &str) -> std::result::Result<u64, Failure> {
        let gone = |e| Failure::Stop(lost(e));
        self.0.tx.json(&TransferRequest::Get { path: path.into() }).map_err(gone)?;
        match self.0.rx.json().map_err(gone)? {
            TransferReply::Ready { size } => Ok(size),
            TransferReply::Error { message } => Err(Failure::File(message)),
            TransferReply::Done => Err(unexpected()),
        }
    }

    /// Receive the file asked for with `begin`. `read` hears how many bytes each step brought.
    pub fn copy(&mut self, out: &mut dyn Write, cancel: &AtomicBool, read: &mut dyn FnMut(u64)) -> std::result::Result<(), Failure> {
        let gone = |e| Failure::Stop(lost(e));
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(Failure::Stop("Cancelled".into()));
            }
            match self.0.rx.next().map_err(gone)? {
                Record::Data(d) => {
                    out.write_all(&d).map_err(|e| Failure::Stop(e.to_string()))?;
                    read(d.len() as u64);
                }
                r => {
                    return match r.parse().map_err(gone)? {
                        TransferReply::Done => Ok(()),
                        TransferReply::Error { message } => Err(Failure::File(message)),
                        TransferReply::Ready { .. } => Err(unexpected()),
                    }
                }
            }
        }
    }
}

fn unexpected() -> Failure {
    Failure::Stop("Unexpected reply from the machine".into())
}

#[derive(serde::Serialize, Clone, Copy, Debug)]
pub struct Progress {
    pub done: u64,
    pub total: u64,
    pub file: usize,
    pub files: usize,
}

#[derive(serde::Serialize, Clone, Debug)]
pub struct Summary {
    pub files: usize,
    pub bytes: u64,
    pub skipped: Vec<String>,
}

fn lost<E: std::fmt::Display>(e: E) -> String {
    format!("Lost the connection: {e}")
}

fn open(host: &str, port: u16, password: &str, what: &Open) -> Result<(Conn, Welcome)> {
    let s = dial(host, port, CONNECT_TIMEOUT)?;
    let _ = s.set_nodelay(true);
    let _ = s.set_read_timeout(Some(Duration::from_secs(15)));
    let (mut rx, mut tx) = auth::client(s, password).map_err(|e| match e {
        AuthError::BadPassword => "Wrong password for this machine.".to_string(),
        AuthError::NotLifeline => format!(
            "Port {port} answered, but the receiver refused the connection. After several wrong passwords it ignores an address for a few minutes."
        ),
        AuthError::Io(e) => lost(e),
    })?;
    let welcome: Welcome = rx.json().map_err(lost)?;
    tx.json(what).map_err(lost)?;
    // Repairs and service restarts can legitimately take a while to answer.
    let timeout = if matches!(what, Open::Control) { Some(Duration::from_secs(180)) } else { None };
    let _ = rx.get_ref().set_read_timeout(timeout);
    Ok((Conn { rx, tx }, welcome))
}

pub fn base_name(path: &str) -> &str {
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("")
}

/// Turn one remote path component into a name that is safe on this computer.
pub fn safe_name(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c })
        .collect();
    let kept = out.trim_end_matches(['.', ' ']).len();
    out.truncate(kept);
    if out.is_empty() {
        return "_".into();
    }
    let stem = out.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let numbered = |p: &str| {
        stem.strip_prefix(p).is_some_and(|r| r.len() == 1 && r.chars().all(|c| c.is_ascii_digit()))
    };
    if ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) || numbered("COM") || numbered("LPT") {
        out.insert(0, '_');
    }
    out
}

/// `path`, or "name (2).ext" and so on if it is taken.
pub fn unique(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..)
        .map(|n| path.with_file_name(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(parse_address(" 10.0.0.5 ").unwrap(), ("10.0.0.5".into(), DEFAULT_PORT));
        assert_eq!(parse_address("vps.example.com:9000").unwrap(), ("vps.example.com".into(), 9000));
        assert_eq!(parse_address("2001:db8::1").unwrap(), ("2001:db8::1".into(), DEFAULT_PORT));
        assert_eq!(parse_address("[2001:db8::1]:9000").unwrap(), ("2001:db8::1".into(), 9000));
        for bad in ["", "host:", "host:0", "host:99999", "a b"] {
            assert!(parse_address(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn hostile_names_stay_inside_the_folder() {
        for (name, want) in [
            ("..", "_"),
            (".", "_"),
            ("", "_"),
            ("..\\..\\x", ".._.._x"),
            ("a/b", "a_b"),
            ("C:evil", "C_evil"),
            ("file.txt:stream", "file.txt_stream"),
            ("nul.txt", "_nul.txt"),
            ("COM1", "_COM1"),
            ("COMMON", "COMMON"),
            ("trailing. ", "trailing"),
            ("naïve 文件.txt", "naïve 文件.txt"),
        ] {
            assert_eq!(safe_name(name), want, "{name}");
        }
    }
}
