//! Runs a real agent in the foreground and drives it through the real client.
//! Nothing here changes accounts, services or the firewall of the test machine.

use lifeline_client::proto::*;
use lifeline_client::{Client, Failure, Progress};
use std::fs;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::thread;
use std::time::{Duration, Instant};

const PASSWORD: &str = "a test password only";

struct Agent {
    child: Child,
    port: u16,
    dir: PathBuf,
}

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn exe() -> String {
    std::env::var("LL_RDP_BIN").unwrap_or(env!("CARGO_BIN_EXE_LL_RDP").into())
}

impl Agent {
    fn start(name: &str) -> Agent {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let dir = std::env::temp_dir().join(format!("lifeline-test-{name}-{}", std::process::id()));
        fs::create_dir_all(dir.join("files")).unwrap();
        let a = Agent { child: Command::new(exe()).arg("--version").stdout(Stdio::null()).spawn().unwrap(), port, dir };
        a.write_config(PASSWORD);
        let mut a = a;
        let _ = a.child.wait();
        a.child = Command::new(exe()).args(["run", "--local", "--config"]).arg(a.config()).spawn().unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            assert!(Instant::now() < end, "the agent did not start");
            thread::sleep(Duration::from_millis(50));
        }
        a
    }

    fn config(&self) -> PathBuf {
        self.dir.join("agent.json")
    }

    fn write_config(&self, password: &str) {
        let mut c = Command::new(exe())
            .args(["hash-config", "--port", &self.port.to_string(), "--config"])
            .arg(self.config())
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(c.stdin.take().unwrap(), "{password}").unwrap();
        assert!(c.wait().unwrap().success());
    }

    fn connect(&self, password: &str) -> Result<Client, String> {
        Client::connect("127.0.0.1", self.port, password)
    }

    fn path(&self, name: &str) -> String {
        self.dir.join("files").join(name).to_string_lossy().into_owned()
    }
}

fn quiet() -> impl FnMut(Progress) {
    |_| {}
}

#[test]
fn guessing_locks_the_address_out() {
    let a = Agent::start("guess");
    // A port scan is not a guess, however often it happens.
    for _ in 0..20 {
        let _ = TcpStream::connect(("127.0.0.1", a.port)).unwrap().write_all(b"GET / HTTP/1.1\r\n\r\n");
    }
    for _ in 0..7 {
        assert_eq!(a.connect("wrong password!").err().unwrap(), "Wrong password for this machine.");
    }
    // A success wipes the slate, so an owner's typos never add up.
    let c = a.connect(PASSWORD).expect("seven typos must not lock the owner out");
    for _ in 0..8 {
        assert!(a.connect("wrong password!").err().unwrap().contains("Wrong password"));
    }
    assert!(a.connect(PASSWORD).err().unwrap().contains("refused"));
    // A connection that is already signed in keeps working.
    let log: Vec<AuditEntry> = c.get(&Request::Audit { limit: 50 }).unwrap();
    assert!(log[0].event.contains("locked out"));
    assert_eq!(log.iter().filter(|e| e.event.starts_with("Wrong password")).count(), 15);
}

/// Someone who finds the address and port, but not the password.
#[test]
fn strangers_learn_nothing() {
    use std::io::Read;
    let a = Agent::start("stranger");
    // What scanners send: web, TLS, SSH, RDP and noise. Not one byte comes back.
    let probes: [&[u8]; 6] = [b"GET / HTTP/1.1\r\nHost: x\r\n\r\n", b"\x16\x03\x01\x02\x00\x01\x00\x01\xfc\x03\x03", b"SSH-2.0-scan\r\n", b"\x03\x00\x00\x13\x0e\xe0\x00\x00\x00\x00\x00\x01", b"\0\0\0\0\0\0\0\0", &[0xff; 64]];
    for p in probes {
        let mut s = TcpStream::connect(("127.0.0.1", a.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.write_all(p).unwrap();
        let mut got = Vec::new();
        let _ = s.read_to_end(&mut got);
        assert!(got.is_empty(), "{p:?} was answered with {got:?}");
    }
    // Record all that the agent sends to someone who speaks the protocol but guesses wrong.
    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    let (at, port) = (proxy.local_addr().unwrap().port(), a.port);
    let recorder = thread::spawn(move || {
        let (mut client, _) = proxy.accept().unwrap();
        let mut agent = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let (mut c, mut s) = (client.try_clone().unwrap(), agent.try_clone().unwrap());
        thread::spawn(move || {
            let _ = std::io::copy(&mut c, &mut s);
            let _ = s.shutdown(std::net::Shutdown::Both);
        });
        let (mut all, mut buf) = (Vec::new(), [0u8; 4096]);
        while let Ok(n) = agent.read(&mut buf) {
            if n == 0 { break; }
            all.extend_from_slice(&buf[..n]);
            let _ = client.write_all(&buf[..n]);
        }
        all
    });
    assert!(Client::connect("127.0.0.1", at, "a wrong guess, sorry").is_err());
    let seen = recorder.join().unwrap();
    assert!(seen.len() > 100 && seen.len() < 1000, "only the sign-in challenge: {} bytes", seen.len());
    let welcome = a.connect(PASSWORD).unwrap().welcome;
    let text = String::from_utf8_lossy(&seen).to_lowercase();
    for secret in [&welcome.hostname, &welcome.os, &welcome.platform] {
        assert!(!text.contains(&secret.to_lowercase()), "{secret} leaked before sign-in");
    }
}

#[test]
fn password_changes_apply_at_once_and_a_lost_config_is_survived() {
    let a = Agent::start("password");
    a.connect(PASSWORD).unwrap();
    a.write_config("another password");
    assert!(a.connect(PASSWORD).is_err());
    a.connect("another password").unwrap();
    fs::write(a.config(), "garbage").unwrap();
    a.connect("another password").expect("a damaged config must not lock the owner out");
    fs::remove_file(a.config()).unwrap();
    a.connect("another password").expect("a deleted config must not lock the owner out");
}

#[test]
fn machine_facts() {
    let a = Agent::start("facts");
    let c = a.connect(PASSWORD).unwrap();
    assert_eq!(c.welcome.platform, std::env::consts::OS);
    let o: Overview = c.get(&Request::Overview).unwrap();
    assert!(o.memory_total > o.memory_used && o.cores > 0 && o.uptime > 0 && !o.disks.is_empty());
    let p: Vec<Process> = c.get(&Request::Processes).unwrap();
    assert!(p.iter().any(|p| p.name.starts_with("LL_RDP")), "the agent itself is listed");
    let u: Vec<User> = c.get(&Request::Users).unwrap();
    assert!(u.iter().any(|u| u.admin), "{u:?}");
    if cfg!(windows) || std::path::Path::new("/run/systemd/system").exists() {
        let s: Vec<Service> = c.get(&Request::Services).unwrap();
        assert!(s.len() > 5 && s.iter().any(|s| s.state == "running"));
    }
    c.call(&Request::Sessions).unwrap();
    let r: AccessReport = c.get(&Request::AccessCheck).unwrap();
    assert_eq!(r.kind, if cfg!(windows) { "RDP" } else { "SSH" });
    println!("{r:#?}");
    // The agent refuses to be talked into cutting its owner off.
    let me = p.iter().find(|p| p.pid == a.child.id()).expect("own process");
    assert!(c.call(&Request::KillProcess { pid: me.pid }).unwrap_err().contains("LL Receiver"));
    let own = if cfg!(windows) { "ll_rdp" } else { "ll-rdp.service" };
    for action in [ServiceVerb::Stop, ServiceVerb::Disable, ServiceVerb::Restart] {
        assert!(c.call(&Request::ServiceAction { name: own.into(), action }).unwrap_err().contains("LL Receiver"));
    }
}

/// Give a file permissions of its own, which its folder would not pass on.
#[cfg(windows)]
fn restrict(path: &str) {
    assert!(Command::new("icacls").args([path, "/grant", "*S-1-5-32-546:(R)"]).stdout(Stdio::null()).status().unwrap().success());
}

#[cfg(windows)]
fn permissions(path: &str) -> String {
    let text = String::from_utf8_lossy(&Command::new("icacls").arg(path).output().unwrap().stdout).into_owned();
    assert!(text.contains(":(R)"), "{text}");
    text
}

#[cfg(unix)]
fn restrict(path: &str) {
    use std::os::unix::fs::PermissionsExt;
    // Only root can give files away. For anyone else the owner stays the same either way.
    let _ = std::os::unix::fs::chown(path, Some(12345), Some(12345));
    fs::set_permissions(path, fs::Permissions::from_mode(0o640)).unwrap();
}

#[cfg(unix)]
fn permissions(path: &str) -> (u32, u32, u32) {
    use std::os::unix::fs::MetadataExt;
    let m = fs::metadata(path).unwrap();
    (m.mode(), m.uid(), m.gid())
}

#[test]
fn files_survive_the_round_trip() {
    let a = Agent::start("files");
    let c = a.connect(PASSWORD).unwrap();
    let go = AtomicBool::new(false);
    let local = a.dir.join("local");
    fs::create_dir_all(&local).unwrap();
    let data: Vec<u8> = (0..3_000_001u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
    fs::write(local.join("in.bin"), &data).unwrap();
    fs::write(local.join("empty"), b"").unwrap();

    let target = a.path("naïve 文件.bin");
    let mut last = 0;
    c.upload(&local.join("in.bin"), &target, false, &go, &mut |p| last = p.done).unwrap();
    assert_eq!(last, data.len() as u64);
    assert_eq!(fs::read(&target).unwrap(), data);
    assert!(c.upload(&local.join("empty"), &target, false, &go, &mut quiet()).unwrap_err().contains("already exists"));
    assert_eq!(fs::read(&target).unwrap(), data, "a refused upload leaves the old file alone");

    c.call(&Request::MakeDir { path: a.path("folder") }).unwrap();
    c.call(&Request::MakeDir { path: a.path("folder/deep") }).unwrap();
    c.upload(&local.join("empty"), &a.path("folder/deep/empty"), false, &go, &mut quiet()).unwrap();
    c.upload(&local.join("in.bin"), &a.path("folder/one.bin"), false, &go, &mut quiet()).unwrap();
    c.upload(&local.join("empty"), &a.path("folder/one.bin"), true, &go, &mut quiet()).unwrap();
    assert_eq!(fs::metadata(a.path("folder/one.bin")).unwrap().len(), 0, "overwrite when asked to");
    fs::write(a.path("folder/one.bin"), &data[..1000]).unwrap();

    let l: Listing = c.get(&Request::ListDir { path: a.path("") }).unwrap();
    assert_eq!(l.entries.iter().map(|e| (e.name.as_str(), e.dir)).collect::<Vec<_>>(), [("folder", true), ("naïve 文件.bin", false)]);
    assert!(!fs::read_dir(a.path("")).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().contains(".part")));

    let out = a.dir.join("out");
    let s = c.download(&target, false, &out, &go, &mut quiet()).unwrap();
    assert_eq!((s.files, s.bytes), (1, data.len() as u64));
    assert_eq!(fs::read(out.join("naïve 文件.bin")).unwrap(), data);
    c.download(&target, false, &out, &go, &mut quiet()).unwrap();
    assert!(out.join("naïve 文件 (2).bin").exists(), "an earlier download is not overwritten");
    let s = c.download(&a.path("folder"), true, &out, &go, &mut quiet()).unwrap();
    assert_eq!(s.files, 2);
    assert_eq!(fs::read(out.join("folder/one.bin")).unwrap(), &data[..1000]);
    assert_eq!(fs::read(out.join("folder/deep/empty")).unwrap(), b"");

    // What the editor and the zip download are built on: files that never touch this disk, many
    // over one connection, which survives a file that cannot be read.
    let mut f = c.fetcher().unwrap();
    let mut got = Vec::new();
    assert_eq!(f.begin(&target).unwrap(), data.len() as u64);
    f.copy(&mut got, &go, &mut |_| {}).unwrap();
    assert_eq!(got, data);
    assert!(matches!(f.begin(&a.path("missing")), Err(Failure::File(_))));
    assert!(matches!(f.begin(&a.path("folder/../folder/one.bin")), Err(Failure::File(m)) if m.contains("full path")));
    f.begin(&a.path("folder/one.bin")).unwrap();
    got.clear();
    f.copy(&mut got, &go, &mut |_| {}).unwrap();
    assert_eq!(got, &data[..1000]);
    let note = a.path("note.txt");
    c.send(&mut &b"one"[..], 3, &note, true, &go, &mut quiet()).unwrap();
    restrict(&note);
    let before = permissions(&note);
    c.send(&mut &b"edited"[..], 6, &note, true, &go, &mut quiet()).unwrap();
    assert_eq!(fs::read(&note).unwrap(), b"edited");
    assert_eq!(permissions(&note), before, "saving keeps who may read the file");
    c.call(&Request::Delete { path: note }).unwrap();

    let stop = AtomicBool::new(true);
    let empty = a.dir.join("cancelled");
    assert_eq!(c.download(&target, false, &empty, &stop, &mut quiet()).unwrap_err(), "Cancelled");
    assert_eq!(fs::read_dir(&empty).unwrap().count(), 0);

    c.call(&Request::Rename { from: target.clone(), to: a.path("folder") }).unwrap_err();
    c.call(&Request::Rename { from: target, to: a.path("renamed") }).unwrap();
    c.call(&Request::Delete { path: a.path("renamed") }).unwrap();
    c.call(&Request::Delete { path: a.path("folder") }).unwrap();
    assert_eq!(fs::read_dir(a.path("")).unwrap().count(), 0);
    // Protection of system folders is covered by a unit test in files.rs. Never ask a live
    // agent to delete one here: a bug would destroy the machine running the tests.
}

#[test]
fn terminal() {
    let a = Agent::start("shell");
    let c = a.connect(PASSWORD).unwrap();
    let mut s = c.open(&Open::Shell { shell: "cmd".into(), cols: 100, rows: 30 }).unwrap();
    s.rx.get_ref().set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    s.tx.json(&ShellMessage::Resize { cols: 90, rows: 20 }).unwrap();
    s.tx.data(b"echo life$((1))line%OS%\r").unwrap();
    let want = if cfg!(windows) { "life$((1))lineWindows_NT" } else { "life1line%OS%" };
    let mut seen = String::new();
    let mut asked_to_exit = false;
    let code = loop {
        match s.rx.next().unwrap_or_else(|e| panic!("{e}; so far: {seen:?}")) {
            Record::Data(d) => {
                seen += &String::from_utf8_lossy(&d);
                if seen.contains("\x1b[6n") {
                    // Windows asks where the cursor is and waits for the answer.
                    seen = seen.replace("\x1b[6n", "");
                    s.tx.data(b"\x1b[1;1R").unwrap();
                }
                if !asked_to_exit && seen.contains(want) {
                    asked_to_exit = true;
                    s.tx.data(b"exit 3\r").unwrap();
                }
            }
            r => match r.parse().unwrap() {
                ShellMessage::Exit { code } => break code,
                other => panic!("{other:?}"),
            },
        }
    };
    assert!(asked_to_exit);
    assert_eq!(code, 3);
}

#[test]
#[cfg(windows)]
fn screen() {
    let a = Agent::start("screen");
    let c = a.connect(PASSWORD).unwrap();
    let mut s = c.open(&Open::Screen { session: None, quality: Quality::Balanced }).unwrap();
    s.rx.get_ref().set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let (width, height) = screen_size(&mut s);
    let Record::Data(f) = s.rx.next().unwrap() else { panic!("expected a picture") };
    let u16_at = |i: usize| u16::from_le_bytes([f[i], f[i + 1]]) as u32;
    assert_eq!((f[0], u16_at(5)), (1, 1), "the first picture is one full rectangle");
    assert_eq!((u16_at(7), u16_at(9), u16_at(11), u16_at(13)), (0, 0, width, height));
    let len = u32::from_le_bytes(f[15..19].try_into().unwrap()) as usize;
    assert_eq!(f.len(), 19 + len);
    assert!(f[19..].starts_with(&[0xff, 0xd8]) && f.ends_with(&[0xff, 0xd9]), "a complete JPEG");
    println!("{width}x{height}, {len} bytes");

    let helpers = || {
        let p: Vec<Process> = c.get(&Request::Processes).unwrap();
        p.iter().filter(|p| p.path.eq_ignore_ascii_case(&exe().replace('/', "\\"))).count()
    };
    let running = helpers();
    s.closer().unwrap().close();
    let end = Instant::now() + Duration::from_secs(8);
    while helpers() >= running {
        assert!(Instant::now() < end, "the helper outlived its connection");
        thread::sleep(Duration::from_millis(200));
    }
}

#[cfg(windows)]
fn screen_size(s: &mut lifeline_client::Conn) -> (u32, u32) {
    match s.rx.json().unwrap() {
        ScreenEvent::Size { width, height } => (width, height),
        ScreenEvent::Error { message } => panic!("{message}"),
    }
}

/// Moves the real mouse pointer a little, so it only runs when asked for:
/// cargo test -p lifeline-agent --test e2e pointer -- --ignored
#[test]
#[ignore = "moves the mouse pointer of this computer"]
#[cfg(windows)]
fn pointer() {
    let a = Agent::start("pointer");
    let c = a.connect(PASSWORD).unwrap();
    let mut s = c.open(&Open::Screen { session: None, quality: Quality::Fast }).unwrap();
    s.rx.get_ref().set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let (width, height) = screen_size(&mut s);
    // Nudge the pointer by three pixels and put it back.
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetSystemMetrics, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN};
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let pointer = || {
        let mut p = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut p) };
        (p.x, p.y)
    };
    let (left, top) = unsafe { (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN)) };
    let mut go = |x: i32, y: i32| {
        let part = |v: i32, size: u32| (((v as f64 + 0.5) / size as f64) * 65535.0).round() as u16;
        s.tx.json(&ScreenInput::Move { x: part(x - left, width), y: part(y - top, height) }).unwrap();
        thread::sleep(Duration::from_millis(150));
        pointer()
    };
    // Someone may be using the mouse, so one good try out of five is enough.
    let hit = (0..5).any(|_| {
        let (x, y) = pointer();
        let (dx, dy) = (if x > left + 3 { -3 } else { 3 }, if y > top + 3 { -3 } else { 3 });
        let got = go(x + dx, y + dy);
        go(x, y);
        (got.0 - x - dx).abs() <= 1 && (got.1 - y - dy).abs() <= 1
    });
    assert!(hit, "the pointer did not follow");
}
