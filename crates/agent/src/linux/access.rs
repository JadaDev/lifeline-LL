//! The Linux counterpart of the Remote Desktop check: everything SSH needs.

use super::{has, tool, users};
use lifeline_proto::*;
use std::collections::HashMap;
use std::net::{SocketAddr, TcpStream};
use std::thread;
use std::time::Duration;

fn sshd() -> Option<&'static str> {
    ["/usr/sbin/sshd", "/usr/local/sbin/sshd", "/usr/bin/sshd"].into_iter().find(|p| std::path::Path::new(p).exists())
}

/// Debian calls the service "ssh", most others "sshd".
fn unit() -> &'static str {
    ["ssh.service", "sshd.service"].into_iter().find(|u| tool("systemctl", &["cat", u]).is_ok()).unwrap_or("sshd.service")
}

/// The settings sshd really uses, with includes and defaults applied.
fn settings(sshd: &str) -> Result<HashMap<String, String>, String> {
    // sshd refuses even to test its settings without this folder, which only exists while it runs.
    let _ = std::fs::create_dir_all("/run/sshd");
    let out = tool(sshd, &["-T"])?;
    let mut map = HashMap::new();
    for (k, v) in out.lines().filter_map(|l| l.split_once(' ')) {
        map.entry(k.to_lowercase()).or_insert_with(|| v.to_string());
    }
    Ok(map)
}

pub fn ssh_port() -> u16 {
    sshd().and_then(|s| settings(s).ok()).and_then(|c| c.get("port")?.parse().ok()).unwrap_or(22)
}

fn listening(port: u16) -> bool {
    TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_millis(1500)).is_ok()
}

enum Wall {
    Off,
    Open(&'static str),
    Closed(&'static str),
}

fn wall(port: u16) -> Wall {
    let p = port.to_string();
    if has("ufw") {
        if let Ok(s) = tool("ufw", &["status", "verbose"]) {
            if s.contains("Status: active") {
                return if ufw_allows(&s, port) { Wall::Open("ufw") } else { Wall::Closed("ufw") };
            }
        }
    }
    if has("firewall-cmd") && tool("firewall-cmd", &["--state"]).is_ok() {
        let by_port = tool("firewall-cmd", &[&format!("--query-port={p}/tcp")]).is_ok();
        let by_name = port == 22 && tool("firewall-cmd", &["--query-service=ssh"]).is_ok();
        return if by_port || by_name { Wall::Open("firewalld") } else { Wall::Closed("firewalld") };
    }
    if has("iptables") {
        if let Ok(s) = tool("iptables", &["-S", "INPUT"]) {
            return match iptables_verdict(&s, port) {
                None => Wall::Off,
                Some(true) => Wall::Open("iptables"),
                Some(false) => Wall::Closed("iptables"),
            };
        }
    }
    Wall::Off
}

fn ufw_allows(status: &str, port: u16) -> bool {
    let port = port.to_string();
    let mut default_allow = false;
    for l in status.lines() {
        if let Some(d) = l.strip_prefix("Default:") {
            default_allow = d.trim_start().starts_with("allow (incoming)");
        }
        let Some((to, action)) = l.split_once("  ") else { continue };
        let to = to.trim().trim_end_matches(" (v6)");
        let hit = to == "Anywhere"
            || to.strip_suffix("/tcp").unwrap_or(to).split(',').any(|p| p == port)
            || (port == "22" && to.contains("OpenSSH"));
        // ufw stops at the first rule that fits. Rules for one address do not settle it.
        if hit && action.contains("Anywhere") {
            let a = action.trim_start();
            return a.starts_with("ALLOW") || a.starts_with("LIMIT");
        }
    }
    default_allow
}

/// None when the chain filters nothing. Looks only at rules that name no source or interface.
fn iptables_verdict(rules: &str, port: u16) -> Option<bool> {
    let mut policy = true;
    let mut filters = false;
    for l in rules.lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.first() == Some(&"-P") {
            policy = f.get(2) == Some(&"ACCEPT");
            filters |= !policy;
            continue;
        }
        let after = |k: &str| f.iter().position(|x| *x == k).and_then(|i| f.get(i + 1)).copied();
        let Some(target) = after("-j") else { continue };
        if !["ACCEPT", "DROP", "REJECT"].contains(&target) {
            continue;
        }
        filters = true;
        let tcp = after("-p").is_none_or(|p| p == "tcp" || p == "all");
        let state = after("--ctstate").or(after("--state"));
        let narrow = f.contains(&"-s") || f.contains(&"-i") || f.contains(&"!") || state.is_some_and(|s| !s.contains("NEW"));
        let ports = after("--dport").or(after("--dports"));
        let hit = ports.is_none_or(|v| {
            v.split(',').any(|r| match r.split_once(':') {
                Some((a, b)) => a.parse().is_ok_and(|a: u16| a <= port) && b.parse().is_ok_and(|b: u16| b >= port),
                None => r.parse() == Ok(port),
            })
        });
        if tcp && !narrow && hit {
            return Some(target == "ACCEPT");
        }
    }
    filters.then_some(policy)
}

fn open_port(port: u16) -> Result<(), String> {
    let p = format!("{port}/tcp");
    match wall(port) {
        // Placed first, because ufw stops at the first rule that fits. An empty list has no first place.
        Wall::Closed("ufw") => tool("ufw", &["insert", "1", "allow", &p]).or_else(|_| tool("ufw", &["allow", &p])).map(|_| ()),
        Wall::Closed("firewalld") => {
            tool("firewall-cmd", &["--permanent", &format!("--add-port={p}")])?;
            tool("firewall-cmd", &[&format!("--add-port={p}")]).map(|_| ())
        }
        Wall::Closed(_) => {
            let port = port.to_string();
            let rule = ["-I", "INPUT", "1", "-p", "tcp", "--dport", &port, "-j", "ACCEPT"];
            if has("ip6tables") {
                let _ = tool("ip6tables", &rule);
            }
            tool("iptables", &rule).map(|_| ())
        }
        _ => Ok(()),
    }
}

/// Unlike Windows, one rule covers both cases, so it is only added when the owner agreed to it.
pub fn keep_port_open(port: u16, force: bool) -> Vec<String> {
    if force && matches!(wall(port), Wall::Closed(_)) && open_port(port).is_ok() {
        return vec!["Opened the receiver's port in the firewall".into()];
    }
    vec![]
}

pub fn open_at_install(port: u16) -> Result<(), String> {
    open_port(port)
}

fn check(id: &str, title: &str, health: Health, detail: String) -> Check {
    Check { id: id.into(), title: title.into(), health, detail }
}

pub fn access_check() -> AccessReport {
    use Health::*;
    let Some(sshd) = sshd() else {
        return AccessReport {
            kind: "SSH".into(),
            port: 22,
            checks: vec![check("setting", "SSH server", Broken, "No SSH server is installed. The LL Controller terminal works without one.".into())],
        };
    };
    let config = settings(sshd);
    let get = |k: &str| config.as_ref().ok().and_then(|c| c.get(k)).cloned().unwrap_or_default();
    let port = get("port").parse().unwrap_or(22);

    let (h, d) = match wall(port) {
        Wall::Off => (Ok, "No firewall is filtering connections.".into()),
        Wall::Open(n) => (Ok, format!("Port {port} is open in {n}.")),
        Wall::Closed(n) => (Broken, format!("Port {port} is blocked by {n}.")),
    };
    let firewall = check("firewall", "Firewall", h, d);

    let setting = match &config {
        Err(e) => check("setting", "SSH settings", Broken, format!("sshd rejects its settings file: {e}")),
        Result::Ok(_) => check("setting", "SSH settings", Ok, "The settings file is valid.".into()),
    };

    let unit = unit();
    let active = |u: &str| tool("systemctl", &["is-active", u]).is_ok();
    let enabled = tool("systemctl", &["is-enabled", unit]).unwrap_or_else(|e| e);
    let socket = active("ssh.socket");
    let (h, d) = if enabled.contains("masked") {
        (Broken, "The SSH service is masked, so it cannot start.".into())
    } else if !active(unit) && !socket {
        (Broken, "The SSH service is stopped.".into())
    } else if !enabled.contains("enabled") && !socket {
        (Warn, "The SSH service is running, but will not start after a reboot.".into())
    } else {
        (Ok, "The SSH service is running.".to_string())
    };
    let service = check("service", "Service", h, d);

    let answers = if listening(port) {
        check("port", "Port", Ok, format!("Port {port} answers."))
    } else {
        check("port", "Port", Broken, format!("Nothing answers on port {port}."))
    };

    let passwords = get("passwordauthentication") != "no";
    let root = get("permitrootlogin");
    let usable: Vec<String> = users()
        .unwrap_or_default()
        .into_iter()
        .filter(|u| u.remote && u.enabled && !u.locked && passwords && (u.name != "root" || root == "yes"))
        .map(|u| u.name)
        .collect();
    let account = if !usable.is_empty() {
        check("account", "Account", Ok, format!("Can sign in with a password: {}.", usable.join(", ")))
    } else if !passwords {
        check("account", "Account", Warn, "Password sign-in is off, so only SSH keys work.".into())
    } else {
        check("account", "Account", Warn, "No account can sign in with a password. SSH keys may still work.".into())
    };
    AccessReport { kind: "SSH".into(), port, checks: vec![firewall, setting, service, answers, account] }
}

pub fn access_repair() -> RepairReport {
    let mut steps: Vec<RepairStep> = Vec::new();
    let mut step = |title: String, r: Result<String, String>| {
        steps.push(RepairStep { title, ok: r.is_ok(), detail: r.err().unwrap_or_default() });
    };
    let before = access_check();
    let broken = |id: &str| before.checks.iter().any(|c| c.id == id && c.health != Health::Ok);
    if sshd().is_none() {
        step("Find an SSH server".into(), Err("Install one from the terminal, for example: apt install openssh-server".into()));
        return RepairReport { steps, after: before };
    }
    if broken("firewall") {
        step(format!("Open port {} in the firewall", before.port), open_port(before.port).map(|_| String::new()));
    }
    if broken("setting") {
        step("Check the SSH settings".into(), Err("The settings file has an error. Fix /etc/ssh/sshd_config in the terminal, then repair again.".into()));
    } else if broken("service") || broken("port") {
        let unit = unit();
        step("Allow the SSH service to start".into(), tool("systemctl", &["unmask", unit]));
        step("Start SSH with the machine".into(), tool("systemctl", &["enable", unit]));
        // Restarting sshd keeps open sessions alive.
        step("Start the SSH service".into(), tool("systemctl", &["restart", unit]));
        let up = (0..10).any(|_| listening(before.port) || { thread::sleep(Duration::from_millis(300)); false });
        if !up {
            step(format!("Wait for port {} to answer", before.port), Err("The port is still silent. Look at: journalctl -u ssh".into()));
        }
    }
    RepairReport { steps, after: access_check() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ufw_rules() {
        let s = |rules: &str| format!("Status: active\nLogging: on (low)\nDefault: deny (incoming), allow (outgoing), disabled (routed)\n\nTo                         Action      From\n--                         ------      ----\n{rules}");
        assert!(ufw_allows(&s("22/tcp                     ALLOW IN    Anywhere\n"), 22));
        assert!(ufw_allows(&s("22/tcp (OpenSSH)           ALLOW IN    Anywhere\n"), 22));
        assert!(!ufw_allows(&s("80,443/tcp                 ALLOW IN    Anywhere\n"), 22));
        assert!(!ufw_allows(&s("22/tcp                     DENY IN     Anywhere\n22/tcp                     ALLOW IN    Anywhere\n"), 22));
        assert!(!ufw_allows(&s("22/tcp                     ALLOW IN    10.0.0.1\n"), 22));
    }

    #[test]
    fn iptables_rules() {
        assert_eq!(iptables_verdict("-P INPUT ACCEPT\n", 22), None);
        assert_eq!(iptables_verdict("-P INPUT DROP\n", 22), Some(false));
        assert_eq!(iptables_verdict("-P INPUT DROP\n-A INPUT -p tcp -m tcp --dport 22 -j ACCEPT\n", 22), Some(true));
        assert_eq!(iptables_verdict("-P INPUT ACCEPT\n-A INPUT -p tcp -m tcp --dport 22 -j DROP\n", 22), Some(false));
        assert_eq!(iptables_verdict("-P INPUT DROP\n-A INPUT -i lo -j ACCEPT\n-A INPUT -m conntrack --ctstate RELATED,ESTABLISHED -j ACCEPT\n", 22), Some(false));
        assert_eq!(iptables_verdict("-P INPUT DROP\n-A INPUT -p tcp -m multiport --dports 20:25,80 -j ACCEPT\n", 22), Some(true));
    }
}
