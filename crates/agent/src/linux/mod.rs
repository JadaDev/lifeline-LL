mod access;
mod install;

pub use access::{access_check, access_repair, keep_port_open};
pub use install::{elevate, install, status, uninstall};

use lifeline_proto::*;
use portable_pty::CommandBuilder;
use std::collections::HashSet;
use std::io::{self, Write};
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const SERVICE: &str = "ll-rdp";
/// systemd starts services with a short PATH, and a tampered one should not matter.
const PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

pub fn data_dir() -> PathBuf {
    "/etc/ll-rdp".into()
}

pub fn privileged() -> bool {
    unsafe { libc::geteuid() == 0 }
}

pub fn prepare() {}

pub fn internal_command(_: &str, _: &[String]) -> Option<io::Result<()>> {
    None
}

fn command(exe: &str, args: &[&str]) -> Command {
    let mut c = Command::new(exe);
    c.args(args).env("PATH", PATH).env("LC_ALL", "C").stdin(Stdio::null());
    c
}

/// Output of a tool, or its error text.
fn tool(exe: &str, args: &[&str]) -> Result<String, String> {
    let out = command(exe, args).output().map_err(|e| format!("{exe}: {e}"))?;
    finish(exe, out)
}

/// Like `tool`, with secrets passed on stdin, where other users cannot see them.
fn tool_with_input(exe: &str, args: &[&str], input: &str) -> Result<String, String> {
    let mut child = command(exe, args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{exe}: {e}"))?;
    if let Some(mut i) = child.stdin.take() {
        i.write_all(input.as_bytes()).map_err(|e| e.to_string())?;
    }
    finish(exe, child.wait_with_output().map_err(|e| e.to_string())?)
}

fn finish(exe: &str, out: std::process::Output) -> Result<String, String> {
    let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
    if out.status.success() {
        return Ok(text(&out.stdout));
    }
    let e = text(&out.stderr);
    let e = if e.is_empty() { text(&out.stdout) } else { e };
    Err(if e.is_empty() { format!("{exe} failed") } else { e })
}

fn has(exe: &str) -> bool {
    PATH.split(':').any(|d| Path::new(d).join(exe).exists())
}

pub fn power(action: PowerVerb) -> Result<(), String> {
    let verb = if action == PowerVerb::Restart { "reboot" } else { "poweroff" };
    // Leave a moment for the answer to reach the controller.
    let run = if has("systemctl") { format!("sleep 2; systemctl {verb}") } else { format!("sleep 2; {verb}") };
    command("sh", &["-c", &run]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map(|_| ()).map_err(|e| e.to_string())
}

pub fn roots() -> Vec<String> {
    ["/", "/root", "/home", "/etc", "/var/log"].iter().filter(|p| Path::new(p).is_dir()).map(|p| p.to_string()).collect()
}

/// Ports the receiver must never take.
pub fn reserved_port(port: u16) -> bool {
    [22, 53].contains(&port) || port == access::ssh_port()
}

pub fn port_in_use(port: u16) -> bool {
    std::net::TcpListener::bind(("0.0.0.0", port)).is_err()
}

/// Services a server cannot start, reach the network or sign anyone in without.
pub const VITAL_SERVICES: &[&str] = &[
    "dbus", "dbus-broker", "systemd-logind", "systemd-udevd", "systemd-journald", "systemd-networkd", "systemd-resolved", "networkmanager", "networking", "wicked", "dhcpcd",
];

pub const VITAL_PROCESSES: &[&str] = &["systemd", "init", "systemd-journald", "systemd-logind", "systemd-udevd", "systemd-networkd", "dbus-daemon", "networkmanager"];

/// (free, total) bytes of the disk that holds `dir`.
pub fn disk_space(dir: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let dir = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    unsafe {
        let mut s: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(dir.as_ptr(), &mut s) == 0).then(|| (s.f_bavail as u64 * s.f_frsize as u64, s.f_blocks as u64 * s.f_frsize as u64))
    }
}

/// Put `new` in the place of `old`.
pub fn replace(new: &Path, old: &Path) -> std::io::Result<()> {
    std::fs::rename(new, old)
}

pub fn has_pty() -> bool {
    true
}

pub fn shell_command(_: &str) -> CommandBuilder {
    let shell = ["/bin/bash", "/usr/bin/bash", "/bin/sh"].into_iter().find(|s| Path::new(s).exists()).unwrap_or("/bin/sh");
    // The receiver is shielded from the kernel's out-of-memory killer. Programs started from
    // the terminal must not inherit that, or the kernel would end databases or SSH instead.
    let mut c = CommandBuilder::new("/bin/sh");
    c.args(["-c", "echo 0 > /proc/self/oom_score_adj 2>/dev/null; exec \"$0\" -l", shell]);
    let home = accounts().into_iter().find(|a| a.uid == unsafe { libc::geteuid() }).map(|a| a.home).filter(|h| Path::new(h).is_dir()).unwrap_or("/".into());
    c.env("TERM", "xterm-256color");
    c.env("HOME", &home);
    c.env("PATH", PATH);
    c.cwd(home);
    c
}

pub fn screen(_: SecureReader<TcpStream>, mut tx: SecureWriter<TcpStream>, _: Option<u32>, _: Quality) -> io::Result<()> {
    tx.json(&ScreenEvent::Error { message: "Remote control is available on Windows machines only. Use the terminal here.".into() })?;
    tx.get_ref().shutdown(Shutdown::Write)
}

// ---- accounts ----

struct Account {
    name: String,
    uid: u32,
    gid: u32,
    full_name: String,
    home: String,
    shell: String,
}

fn accounts() -> Vec<Account> {
    let text = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            let [name, _, uid, gid, gecos, home, shell] = f.as_slice() else { return None };
            Some(Account {
                name: name.to_string(),
                uid: uid.parse().ok()?,
                gid: gid.parse().ok()?,
                full_name: gecos.split(',').next().unwrap_or("").into(),
                home: home.to_string(),
                shell: shell.to_string(),
            })
        })
        .collect()
}

/// Names that contain ":" or a newline would change the meaning of chpasswd's input.
fn known_user(user: &str) -> Result<(), String> {
    if accounts().iter().any(|a| a.name == user) { Ok(()) } else { Err("There is no account with that name.".into()) }
}

fn single_line(password: &str) -> Result<(), String> {
    if password.is_empty() || password.contains(['\n', '\r', '\0']) { Err("That password cannot be used.".into()) } else { Ok(()) }
}

pub fn users() -> Result<Vec<User>, String> {
    let shadow = std::fs::read_to_string("/etc/shadow").unwrap_or_default();
    let locked: HashSet<&str> = shadow
        .lines()
        .filter_map(|l| {
            let mut f = l.split(':');
            let (name, hash) = (f.next()?, f.next()?);
            hash.starts_with(['!', '*']).then_some(name)
        })
        .collect();
    let expired: HashSet<&str> = shadow
        .lines()
        .filter(|l| l.split(':').nth(7).and_then(|d| d.parse::<u64>().ok()).is_some_and(|d| d * 86400 < crate::audit::now()))
        .filter_map(|l| l.split(':').next())
        .collect();
    let groups = std::fs::read_to_string("/etc/group").unwrap_or_default();
    let (mut admin_ids, mut admin_names) = (HashSet::new(), HashSet::new());
    for l in groups.lines() {
        let f: Vec<&str> = l.split(':').collect();
        if let [name, _, gid, members] = f.as_slice() {
            if ["sudo", "wheel", "admin"].contains(name) {
                admin_ids.extend(gid.parse::<u32>());
                admin_names.extend(members.split(',').map(str::to_string));
            }
        }
    }
    Ok(accounts()
        .into_iter()
        .filter(|a| a.uid == 0 || (a.uid >= 1000 && a.uid != 65534))
        .map(|a| {
            let shell = !a.shell.ends_with("nologin") && !a.shell.ends_with("/false");
            User {
                enabled: !expired.contains(a.name.as_str()),
                // "Locked" on Linux: no password sign-in. SSH keys can still work.
                locked: locked.contains(a.name.as_str()),
                admin: a.uid == 0 || admin_ids.contains(&a.gid) || admin_names.contains(&a.name),
                remote: shell,
                last_logon: 0,
                full_name: a.full_name,
                name: a.name,
            }
        })
        .collect())
}

pub fn set_password(user: &str, password: &str) -> Result<(), String> {
    known_user(user)?;
    single_line(password)?;
    tool_with_input("chpasswd", &[], &format!("{user}:{password}\n")).map(|_| ())
}

pub fn enable_user(user: &str, enabled: bool) -> Result<(), String> {
    known_user(user)?;
    tool("usermod", &["--expiredate", if enabled { "" } else { "1" }, "--", user]).map(|_| ())
}

pub fn unlock_user(user: &str) -> Result<(), String> {
    known_user(user)?;
    tool("usermod", &["--unlock", "--", user]).map(|_| ())
}

pub fn create_admin(user: &str, password: &str) -> Result<(), String> {
    let ok = user.len() <= 32
        && user.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
        && user.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    if !ok {
        return Err("Use lowercase letters, digits, - and _ for the name.".into());
    }
    single_line(password)?;
    let groups = std::fs::read_to_string("/etc/group").unwrap_or_default();
    let group = ["sudo", "wheel"].into_iter().find(|g| groups.lines().any(|l| l.starts_with(&format!("{g}:")))).ok_or("This machine has no sudo or wheel group.")?;
    let shell = if Path::new("/bin/bash").exists() { "/bin/bash" } else { "/bin/sh" };
    tool("useradd", &["-m", "-s", shell, "-G", group, "--", user])?;
    set_password(user, password)
}

// ---- services ----

fn unit(name: &str) -> Result<&str, String> {
    if name.is_empty() || name.starts_with('-') || name.contains(char::is_whitespace) { Err("That is not a service name.".into()) } else { Ok(name) }
}

pub fn services() -> Result<Vec<Service>, String> {
    if !has("systemctl") {
        return Err("This machine does not use systemd, so its services cannot be listed.".into());
    }
    let mut list: Vec<Service> = Vec::new();
    for l in tool("systemctl", &["list-unit-files", "--type=service", "--no-legend", "--no-pager", "--plain"])?.lines() {
        let mut f = l.split_whitespace();
        let (Some(name), Some(state)) = (f.next(), f.next()) else { continue };
        if name.contains("@.") || state == "alias" {
            continue;
        }
        let start = match state {
            "enabled" | "enabled-runtime" => "auto",
            "disabled" | "static" | "indirect" => "manual",
            "masked" | "masked-runtime" => "disabled",
            _ => "other",
        };
        let name = name.trim_end_matches(".service").to_string();
        list.push(Service { title: name.clone(), name, state: "stopped".into(), start: start.into() });
    }
    for l in tool("systemctl", &["list-units", "--type=service", "--all", "--no-legend", "--no-pager", "--plain"])?.lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        let [name, load, active, _, title @ ..] = f.as_slice() else { continue };
        if *load == "not-found" {
            continue;
        }
        let name = name.trim_end_matches(".service");
        let state = match *active {
            "active" => "running",
            "activating" | "deactivating" | "reloading" => "pending",
            _ => "stopped",
        };
        let title = title.join(" ");
        match list.iter_mut().find(|s| s.name == name) {
            Some(s) => (s.state, s.title) = (state.into(), title),
            None => list.push(Service { name: name.into(), title, state: state.into(), start: "other".into() }),
        }
    }
    list.sort_by_cached_key(|s| s.title.to_lowercase());
    Ok(list)
}

pub fn service_action(name: &str, action: ServiceVerb) -> Result<(), String> {
    let name = unit(name)?;
    let run = |verb: &str| tool("systemctl", &[verb, "--", name]).map(|_| ());
    match action {
        ServiceVerb::Start => run("start"),
        ServiceVerb::Stop => run("stop"),
        ServiceVerb::Restart => run("restart"),
        ServiceVerb::Enable => {
            let _ = run("unmask");
            run("enable")
        }
        ServiceVerb::Disable => run("disable"),
    }
}

// ---- sessions ----

pub fn sessions() -> Result<Vec<Session>, String> {
    if !has("loginctl") {
        return Ok(vec![]);
    }
    let out = tool("loginctl", &["list-sessions", "--no-legend", "--no-pager"])?;
    Ok(out
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            Some(Session { id: f.first()?.parse().ok()?, user: f.get(2)?.to_string(), state: "active".into(), console: false })
        })
        .collect())
}

pub fn sign_out(id: u32) -> Result<(), String> {
    tool("loginctl", &["terminate-session", &id.to_string()]).map(|_| ())
}
