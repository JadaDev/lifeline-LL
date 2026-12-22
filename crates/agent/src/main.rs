#![allow(non_snake_case)] // the program is called LL_RDP

mod audit;
mod config;
mod files;
mod guard;
mod server;
mod shell;
mod system;

#[cfg_attr(windows, path = "windows/mod.rs")]
#[cfg_attr(unix, path = "linux/mod.rs")]
mod platform;

use config::Config;
use lifeline_proto::{DEFAULT_PORT, MIN_PASSWORD_LEN};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::{atomic::AtomicBool, Arc};
use zeroize::Zeroizing;

const USAGE: &str = "JadaDev LL Receiver - emergency access to this machine

  LL_RDP install                Install and start, or upgrade an existing install
      --port N                  Port to listen on (default 47600)
      --keep-reachable yes|no   Undo firewall changes that block the receiver itself
      --password-stdin          Read the password from standard input, ask nothing
  LL_RDP set-password           Change the LL password
  LL_RDP status                 Show whether the receiver is running
  LL_RDP uninstall              Remove the receiver completely
  LL_RDP run --config F [--local]  Run in the foreground, for testing

Made by JadaDev (JADOVEX)";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // On Windows, double-clicking opens the window; its own buttons report results, so there is
    // no console prompt to keep open afterwards.
    let interactive = args.is_empty() && !cfg!(windows);
    let result = match args.first().map(String::as_str) {
        #[cfg(windows)]
        None => gui(),
        #[cfg(not(windows))]
        None => menu(),
        Some("install") => install(&args[1..]),
        Some("set-password") => set_password(&args[1..]),
        Some("status") => platform::status(),
        Some("uninstall") => platform::uninstall(),
        Some("run") => run(&args[1..]),
        Some("hash-config") => write_config(&args[1..]),
        Some("--version") => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some(other) => match platform::internal_command(other, &args[1..]) {
            Some(r) => r,
            None => {
                println!("{USAGE}");
                std::process::exit(if matches!(other, "help" | "--help" | "-h") { 0 } else { 2 });
            }
        },
    };
    if let Err(e) = &result {
        eprintln!("\n  {e}");
    }
    if interactive {
        let _ = ask("\n  Press Enter to close. ");
    }
    if result.is_err() {
        std::process::exit(1);
    }
}

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn ask(prompt: &str) -> io::Result<String> {
    print!("{prompt}");
    io::stdout().flush()?;
    let mut line = String::new();
    if io::stdin().lock().read_line(&mut line)? == 0 {
        return Err(io::Error::other("No answer"));
    }
    Ok(line.trim().to_string())
}

fn stdin_password() -> io::Result<Zeroizing<String>> {
    let mut line = Zeroizing::new(String::new());
    io::stdin().lock().read_line(&mut line)?;
    let p = Zeroizing::new(line.trim_end_matches(['\r', '\n']).trim_start_matches('\u{feff}').to_string());
    check_password(&p).map_err(io::Error::other)?;
    Ok(p)
}

fn check_password(p: &str) -> Result<(), String> {
    if p.chars().count() < MIN_PASSWORD_LEN {
        return Err(format!("Use at least {MIN_PASSWORD_LEN} characters. This password gives full control of the machine."));
    }
    // Long is not enough: guessing programs try these with digits and symbols around them first.
    let lower = p.to_lowercase();
    let letters: String = lower
        .trim_matches(|c: char| !c.is_alphabetic())
        .chars()
        .map(|c| match c { '0' => 'o', '1' | '!' => 'i', '3' => 'e', '4' | '@' => 'a', '5' | '$' => 's', c => c })
        .filter(|c| c.is_alphabetic())
        .collect();
    let common = ["password", "passwort", "administrator", "admin", "qwerty", "azerty", "letmein", "welcome", "lifeline", "server", "windows", "root", "login", "iloveyou", "changeme"];
    let rest = common.iter().fold(letters, |s, w| s.replace(w, ""));
    let distinct = lower.chars().collect::<std::collections::HashSet<_>>().len();
    if distinct < 7 || (rest.chars().count() < 4 && lower.chars().any(char::is_alphabetic)) || lower.chars().all(|c| c.is_ascii_digit()) {
        return Err("That password is too easy to guess. Use several unrelated words, or leave it empty to have one made.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easy_passwords_are_refused() {
        for p in ["short", "password1234", "P@ssw0rd2026!!", "Administrator1!", "aaaaaaaaaaaaaaaa", "123456789012345", "qwerty123456789", "Admin@Server2026"] {
            assert!(check_password(p).is_err(), "{p}");
        }
        for p in ["correct horse battery", "ui test password", "k7#Vq9!mZ2$x", generate().as_str()] {
            assert!(check_password(p).is_ok(), "{p}");
        }
    }
}

fn choose_password() -> io::Result<Zeroizing<String>> {
    println!("\n  Choose the LL password. It works even if every Windows or Linux password is lost.");
    println!("  Leave it empty to have a strong one made for you.\n");
    loop {
        let p = Zeroizing::new(rpassword::prompt_password("  Password: ")?);
        if p.is_empty() {
            let p = generate();
            println!("\n  Your password:  {}\n\n  Save it in your password manager now. It is not shown again.", *p);
            return Ok(p);
        }
        if let Err(e) = check_password(&p) {
            println!("  {e}");
            continue;
        }
        if *p == rpassword::prompt_password("  Repeat it: ")? {
            return Ok(p);
        }
        println!("  The two did not match. Try again.");
    }
}

/// 25 characters from an alphabet without look-alikes: about 120 bits.
fn generate() -> Zeroizing<String> {
    use rand::{rngs::OsRng, Rng};
    const SET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut s = Zeroizing::new(String::new());
    for i in 0..25 {
        if i > 0 && i % 5 == 0 {
            s.push('-');
        }
        s.push(SET[OsRng.gen_range(0..SET.len())] as char);
    }
    s
}

/// Windows: open the window, elevating first so its buttons can act.
#[cfg(windows)]
fn gui() -> io::Result<()> {
    platform::hide_console();
    if platform::privileged() {
        platform::show_window()
    } else {
        // Relaunches as administrator and shows the window there; on refusal, says so.
        platform::elevate("gui").inspect_err(|e| platform::message_box("JadaDev LL Receiver", &e.to_string(), true))
    }
}

/// Install or upgrade with a password already in hand, for the window. Empty keeps the existing
/// password on an upgrade, or makes a strong one on a fresh install. Returns what to show.
#[cfg(windows)]
pub(crate) fn gui_install(port: u16, keep: bool, password: &str) -> io::Result<String> {
    need_admin()?;
    let path = config::default_path();
    let old = Config::load(&path).ok();
    check_port(port, old.as_ref().map(|c| c.port)).map_err(io::Error::other)?;
    let mut generated = None;
    let config = if password.is_empty() {
        match old.clone() {
            Some(mut c) => {
                (c.port, c.keep_reachable) = (port, keep);
                c
            }
            None => {
                let p = generate();
                let c = Config::new(port, keep, &p)?;
                generated = Some(p);
                c
            }
        }
    } else {
        check_password(password).map_err(io::Error::other)?;
        Config::new(port, keep, password)?
    };
    platform::install(&config, &path)?;

    let mut out = String::from("LL Receiver is installed and starts with the machine, before anyone signs in.\r\n\r\nConnect to:\r\n");
    for a in system::overview().addresses {
        let a = if a.contains(':') { format!("[{a}]") } else { a };
        out.push_str(&format!("    {a}{}\r\n", if config.port == DEFAULT_PORT { String::new() } else { format!(":{}", config.port) }));
    }
    if let Some(p) = generated {
        out.push_str(&format!("\r\nYour LL password — save it now, it is not shown again:\r\n    {}\r\n", *p));
    }
    let after = platform::access_check();
    let broken: Vec<_> = after.checks.iter().filter(|c| c.health == lifeline_proto::Health::Broken).map(|c| c.detail.clone()).collect();
    out.push_str(&format!("\r\n{} on port {}: {}", after.kind, after.port, if broken.is_empty() { "working, not changed by this install.".to_string() } else { broken.join("  ") }));
    Ok(out)
}

/// Change the LL password from the window. Empty makes a strong one. Returns what to show.
#[cfg(windows)]
pub(crate) fn gui_set_password(password: &str) -> io::Result<String> {
    need_admin()?;
    let path = config::default_path();
    let mut c = Config::load(&path).map_err(|_| io::Error::other("LL Receiver is not installed on this machine."))?;
    if password.is_empty() {
        let p = generate();
        c.set_password(&p)?;
        c.save(&path)?;
        Ok(format!("New LL password — save it now, it is not shown again:\r\n    {}", *p))
    } else {
        check_password(password).map_err(io::Error::other)?;
        c.set_password(password)?;
        c.save(&path)?;
        Ok("Password changed. It applies to the next connection.".to_string())
    }
}

#[cfg(not(windows))]
fn menu() -> io::Result<()> {
    if !platform::privileged() {
        return platform::elevate("");
    }
    println!("\n  JadaDev LL Receiver {}\n  Made by JadaDev (JADOVEX)\n", env!("CARGO_PKG_VERSION"));
    println!("  1  Install or upgrade\n  2  Change the LL password\n  3  Status\n  4  Uninstall\n");
    match ask("  Choose 1-4: ")?.as_str() {
        "1" => install(&[]),
        "2" => set_password(&[]),
        "3" => platform::status(),
        "4" => {
            if ask("  Remove LL Receiver from this machine? Type yes: ")?.eq_ignore_ascii_case("yes") {
                platform::uninstall()
            } else {
                Ok(())
            }
        }
        _ => Ok(()),
    }
}

fn need_admin() -> io::Result<()> {
    if platform::privileged() {
        Ok(())
    } else {
        Err(io::Error::other(if cfg!(windows) { "Run this from an administrator prompt." } else { "Run this with sudo." }))
    }
}

/// Refuse a port that would get in the way of the machine's own services.
fn check_port(port: u16, old: Option<u16>) -> Result<(), String> {
    if platform::reserved_port(port) {
        return Err(format!("Port {port} belongs to the machine itself. Choose another, for example {DEFAULT_PORT}."));
    }
    // During an upgrade the port is in use by the receiver that is being replaced.
    if old != Some(port) && platform::port_in_use(port) {
        return Err(format!("Another program already uses port {port}. Choose another."));
    }
    Ok(())
}

fn install(args: &[String]) -> io::Result<()> {
    need_admin()?;
    let before = platform::access_check();
    let quiet = args.iter().any(|a| a == "--password-stdin");
    let port = match flag(args, "--port") {
        Some(p) => Some(p.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| io::Error::other("Invalid port"))?),
        None => None,
    };
    let keep = flag(args, "--keep-reachable").map(|v| v == "yes");
    let path = config::default_path();
    let old = Config::load(&path).ok();

    let config = if let (Some(mut c), false) = (old.clone(), quiet) {
        println!("\n  LL Receiver is already set up here. Keeping its password and settings.");
        c.port = port.unwrap_or(c.port);
        c.keep_reachable = keep.unwrap_or(c.keep_reachable);
        c
    } else if quiet {
        let old = old.as_ref();
        let port = port.or(old.map(|c| c.port)).unwrap_or(DEFAULT_PORT);
        Config::new(port, keep.or(old.map(|c| c.keep_reachable)).unwrap_or(false), &stdin_password()?)?
    } else {
        let port = match port {
            Some(p) => p,
            None => loop {
                let a = ask(&format!("\n  Port [{DEFAULT_PORT}]: "))?;
                match if a.is_empty() { Some(DEFAULT_PORT) } else { a.parse().ok().filter(|p| *p > 0) } {
                    Some(p) => match check_port(p, None) {
                        Ok(()) => break p,
                        Err(e) => println!("  {e}"),
                    },
                    None => println!("  Enter a number from 1 to 65535."),
                }
            },
        };
        let keep = match keep {
            Some(k) => k,
            None => {
                println!("\n  If something blocks all incoming connections, or blocks this port, LL Receiver");
                println!("  can undo that by itself within a minute so you are not locked out.");
                !ask("  Allow this? [Y/n]: ")?.to_lowercase().starts_with('n')
            }
        };
        let password = choose_password()?;
        Config::new(port, keep, &password)?
    };
    check_port(config.port, old.map(|c| c.port)).map_err(io::Error::other)?;
    platform::install(&config, &path)?;
    println!("\n  LL Receiver is running and starts with the machine, before anyone signs in.\n");
    println!("  Connect to:");
    for a in system::overview().addresses {
        let a = if a.contains(':') { format!("[{a}]") } else { a };
        println!("    {a}{}", if config.port == DEFAULT_PORT { String::new() } else { format!(":{}", config.port) });
    }
    report_access(&before);
    println!("\n  If your provider has its own firewall, allow TCP port {} there too.", config.port);
    Ok(())
}

/// Show that installing left the normal way in as it was.
fn report_access(before: &lifeline_proto::AccessReport) {
    use lifeline_proto::Health::Broken;
    let after = platform::access_check();
    let broken = |r: &lifeline_proto::AccessReport| r.checks.iter().filter(|c| c.health == Broken).map(|c| c.detail.clone()).collect::<Vec<_>>();
    let (was, now) = (broken(before), broken(&after));
    println!("\n  {} on port {}:", after.kind, after.port);
    if now.is_empty() {
        println!("    Working, and not changed by this install.");
    } else {
        println!("    {}", if was.is_empty() { "Something changed during the install:" } else { "It already had a problem before this install:" });
        now.iter().for_each(|d| println!("    - {d}"));
        println!("    You can repair it from LL Controller.");
    }
}

fn set_password(args: &[String]) -> io::Result<()> {
    need_admin()?;
    let path = config::default_path();
    let mut c = Config::load(&path).map_err(|_| io::Error::other("LL Receiver is not installed here."))?;
    let p = if args.iter().any(|a| a == "--password-stdin") { stdin_password()? } else { choose_password()? };
    c.set_password(&p)?;
    c.save(&path)?;
    println!("\n  Password changed. It applies to the next connection.");
    Ok(())
}

fn run(args: &[String]) -> io::Result<()> {
    let path = flag(args, "--config").map(PathBuf::from).unwrap_or_else(config::default_path);
    // Set by the Linux service. On Windows the service has its own entry point.
    let managed = std::env::var_os("LL_MANAGED").is_some();
    let local = args.iter().any(|a| a == "--local");
    server::run(path, managed, local, Arc::new(AtomicBool::new(false)))
}

/// Write a config for `run`, used by the tests. The password comes from stdin.
fn write_config(args: &[String]) -> io::Result<()> {
    let path = flag(args, "--config").ok_or_else(|| io::Error::other("--config is required"))?;
    let port = flag(args, "--port").and_then(|p| p.parse().ok()).unwrap_or(DEFAULT_PORT);
    Config::new(port, false, &stdin_password()?)?.save(&PathBuf::from(path))
}
