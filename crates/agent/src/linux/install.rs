use super::{access, data_dir, has, tool, SERVICE};
use crate::config::{self, Config};
use std::fs;
use std::io;
use std::net::{SocketAddr, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::thread;
use std::time::Duration;

const EXE: &str = "/usr/local/bin/ll-rdp";
const UNIT: &str = "/etc/systemd/system/ll-rdp.service";
const UNIT_TEXT: &str = "[Unit]
Description=JadaDev LL Receiver - emergency access for the owner of this machine
After=network.target
StartLimitIntervalSec=0

[Service]
ExecStart=/usr/local/bin/ll-rdp run
Environment=LL_MANAGED=1
Restart=always
RestartSec=2
OOMScoreAdjust=-900
KillMode=process

[Install]
WantedBy=multi-user.target
";

pub fn elevate(_: &str) -> io::Result<()> {
    Err(io::Error::other("Run this with sudo."))
}

fn systemctl(args: &[&str]) -> io::Result<()> {
    tool("systemctl", args).map(|_| ()).map_err(io::Error::other)
}

pub fn install(config: &Config, path: &Path) -> io::Result<()> {
    if !has("systemctl") || !Path::new("/run/systemd/system").exists() {
        return Err(io::Error::other("The installer needs a Linux system that runs systemd."));
    }
    fs::create_dir_all(data_dir())?;
    fs::set_permissions(data_dir(), fs::Permissions::from_mode(0o700))?;
    let me = std::env::current_exe()?;
    if me != Path::new(EXE) {
        // Copy, then swap in one step: a running program's file cannot be overwritten.
        let tmp = format!("{EXE}.new");
        fs::copy(&me, &tmp)?;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755))?;
        fs::rename(&tmp, EXE)?;
    }
    config.save(path)?;
    fs::write(UNIT, UNIT_TEXT)?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", SERVICE])?;
    systemctl(&["restart", SERVICE])?;
    if let Err(e) = access::open_at_install(config.port) {
        println!("  The firewall could not be opened ({e}). Allow TCP port {} yourself.", config.port);
    }
    let up = (0..20).any(|_| {
        TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], config.port)), Duration::from_millis(500)).is_ok() || {
            thread::sleep(Duration::from_millis(500));
            false
        }
    });
    if up { Ok(()) } else { Err(io::Error::other(format!("The service is installed, but port {} does not answer. See: journalctl -u {SERVICE}", config.port))) }
}

pub fn uninstall() -> io::Result<()> {
    if !super::privileged() {
        return Err(io::Error::other("Run this with sudo."));
    }
    let _ = systemctl(&["disable", "--now", SERVICE]);
    for f in [UNIT, EXE] {
        let _ = fs::remove_file(f);
    }
    let _ = fs::remove_dir_all(data_dir());
    let _ = systemctl(&["daemon-reload"]);
    println!("\n  LL Receiver is removed. If you opened its port in a firewall, you can close it now.");
    Ok(())
}

pub fn status() -> io::Result<()> {
    let is = |what: &str| tool("systemctl", &[what, SERVICE]).unwrap_or_else(|e| e);
    println!("\n  Service:    {}", is("is-active"));
    println!("  At startup: {}", is("is-enabled"));
    if let Ok(c) = Config::load(&config::default_path()) {
        println!("  Port:       {}", c.port);
    }
    Ok(())
}
