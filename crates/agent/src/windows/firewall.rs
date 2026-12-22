//! Reads Windows Firewall rules straight from the registry, which is fast, works while
//! the firewall service is down, and does not depend on the display language.

use super::tool;
use winreg::enums::*;
use winreg::RegKey;

const POLICY: &str = r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy";
const GROUP_POLICY: &str = r"SOFTWARE\Policies\Microsoft\WindowsFirewall";
pub const PROFILES: [(&str, &str); 3] = [("DomainProfile", "Domain"), ("StandardProfile", "Private"), ("PublicProfile", "Public")];

#[derive(Debug, Default, Clone)]
pub struct Rule {
    pub id: String,
    pub name: String,
    pub allow: bool,
    active: bool,
    inbound: bool,
    protocol: Option<u32>,
    ports: Vec<(u16, u16)>,
    /// A port condition this parser does not know, such as "RPC". It never matches a number.
    odd_port: bool,
    app: String,
    service: String,
    /// Limited to certain remote addresses.
    pub remote: bool,
    profiles: Vec<String>,
}

pub fn parse(id: &str, text: &str) -> Rule {
    let mut r = Rule { id: id.into(), ..Default::default() };
    for part in text.split('|') {
        let Some((k, v)) = part.split_once('=') else { continue };
        match k {
            "Action" => r.allow = v == "Allow",
            "Active" => r.active = v == "TRUE",
            "Dir" => r.inbound = v == "In",
            "Protocol" => r.protocol = v.parse().ok(),
            "LPort" => match v.parse() {
                Ok(p) => r.ports.push((p, p)),
                Err(_) => r.odd_port = true,
            },
            "LPort2_10" => match v.split_once('-').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))) {
                Some(range) => r.ports.push(range),
                None => r.odd_port = true,
            },
            "App" => r.app = v.to_lowercase(),
            "Svc" => r.service = v.to_lowercase(),
            "Name" => r.name = v.into(),
            "Profile" => r.profiles.push(v.into()),
            _ if k.starts_with("RA4") || k.starts_with("RA6") => r.remote = true,
            _ => {}
        }
    }
    r
}

/// The program that owns the port being checked.
pub struct Owner<'a> {
    pub app: &'a str,
    pub service: &'a str,
}

pub const RDP: Owner = Owner { app: "svchost.exe", service: "termservice" };
pub const AGENT: Owner = Owner { app: "ll_rdp.exe", service: "ll_rdp" };

impl Rule {
    pub fn matches(&self, port: u16, owner: &Owner) -> bool {
        self.active
            && self.inbound
            && self.protocol.is_none_or(|p| p == 6 || p == 256)
            && (self.ports.iter().any(|(a, b)| (*a..=*b).contains(&port)) || (self.ports.is_empty() && !self.odd_port))
            && (self.app.is_empty() || self.app.rsplit('\\').next() == Some(owner.app))
            && (self.service.is_empty() || self.service == "*" || self.service == owner.service)
    }

    fn public(&self) -> bool {
        self.profiles.is_empty() || self.profiles.iter().any(|p| p == "Public")
    }
}

fn read_rules(path: &str) -> Vec<Rule> {
    let Ok(k) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(path) else { return vec![] };
    k.enum_values().flatten().map(|(id, v)| parse(&id, &v.to_string())).collect()
}

pub struct State {
    pub local: Vec<Rule>,
    pub policy: Vec<Rule>,
    /// Profiles that are on, and those of them that drop every incoming connection.
    pub on: Vec<&'static str>,
    pub shields_up: Vec<&'static str>,
}

pub fn read() -> State {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let value = |profile: &str, name: &str| -> Option<u32> {
        // Group policy wins over the local setting, and calls "StandardProfile" the same.
        [GROUP_POLICY, POLICY].iter().find_map(|base| hklm.open_subkey(format!("{base}\\{profile}")).ok()?.get_value(name).ok())
    };
    let on: Vec<_> = PROFILES.iter().filter(|(k, _)| value(k, "EnableFirewall") != Some(0)).collect();
    State {
        local: read_rules(&format!("{POLICY}\\FirewallRules")),
        policy: read_rules(&format!("{GROUP_POLICY}\\FirewallRules")),
        shields_up: on.iter().filter(|(k, _)| value(k, "DoNotAllowExceptions") == Some(1)).map(|(_, n)| *n).collect(),
        on: on.iter().map(|(_, n)| *n).collect(),
    }
}

impl State {
    pub fn blocking(&self, port: u16, owner: &Owner) -> Vec<&Rule> {
        // Rules limited to certain addresses are ban lists, which should stay.
        self.local.iter().filter(|r| !r.allow && !r.remote && r.matches(port, owner)).collect()
    }

    pub fn policy_blocking(&self, port: u16, owner: &Owner) -> Vec<&Rule> {
        self.policy.iter().filter(|r| !r.allow && !r.remote && r.matches(port, owner)).collect()
    }

    fn allowing<'a>(&'a self, port: u16, owner: &'a Owner) -> impl Iterator<Item = &'a Rule> {
        self.local.iter().chain(&self.policy).filter(move |r| r.allow && r.matches(port, owner))
    }

    /// Open to every address on every kind of network.
    pub fn open_to_all(&self, port: u16, owner: &Owner) -> bool {
        self.allowing(port, owner).any(|r| !r.remote && r.public())
    }

    pub fn open_to_some(&self, port: u16, owner: &Owner) -> bool {
        self.allowing(port, owner).next().is_some()
    }
}

pub fn allow_port(name: &str, port: u16) -> Result<(), String> {
    // A rule left over from another port would otherwise pile up.
    let _ = remove_rule(name);
    let (n, p) = (format!("name={name}"), format!("localport={port}"));
    tool("netsh.exe", &["advfirewall", "firewall", "add", "rule", &n, "dir=in", "action=allow", "protocol=TCP", &p, "profile=any"]).map(|_| ())
}

pub fn remove_rule(name: &str) -> Result<(), String> {
    tool("netsh.exe", &["advfirewall", "firewall", "delete", "rule", &format!("name={name}")]).map(|_| ())
}

pub fn disable_rule(id: &str) -> Result<(), String> {
    let script = format!("$ErrorActionPreference='Stop'; Disable-NetFirewallRule -Name '{}'", id.replace('\'', "''"));
    tool("WindowsPowerShell\\v1.0\\powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", &script]).map(|_| ())
}

/// Leave the firewall on, but let its allow rules work again.
pub fn lower_shields() -> Result<(), String> {
    let script = "$ErrorActionPreference='Stop'; Get-NetFirewallProfile | Where-Object { $_.AllowInboundRules -eq 'False' } | Set-NetFirewallProfile -AllowInboundRules True";
    tool("WindowsPowerShell\\v1.0\\powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", script]).map(|_| ())
}

pub const AGENT_RULE: &str = "JadaDev LL Receiver";

/// Called every minute. Restores the receiver's own rule, and with `force` (chosen at
/// install) also undoes whatever else blocks the receiver's port. Returns what it changed.
pub fn keep_port_open(port: u16, force: bool) -> Vec<String> {
    let s = read();
    let mut notes = Vec::new();
    let mut note = |r: Result<(), String>, text: String| {
        if r.is_ok() {
            notes.push(text)
        }
    };
    if !s.open_to_all(port, &AGENT) {
        note(allow_port(AGENT_RULE, port), "Restored the firewall rule for the receiver".into());
    }
    if force {
        if !s.shields_up.is_empty() {
            note(lower_shields(), "Turned off \"block all incoming connections\"".into());
        }
        for r in s.blocking(port, &AGENT) {
            note(disable_rule(&r.id), format!("Disabled firewall rule \"{}\", which blocked the receiver", r.name));
        }
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_are_matched_like_windows_does() {
        let rule = |s: &str| parse("x", &format!("v2.31|Active=TRUE|Dir=In|{s}|"));
        let builtin = rule(r"Action=Allow|Protocol=6|LPort=3389|App=%SystemRoot%\system32\svchost.exe|Svc=termservice|Name=RDP");
        assert!(builtin.allow && builtin.matches(3389, &RDP));
        assert!(!builtin.matches(3390, &RDP));
        assert!(rule("Action=Block|Protocol=6|LPort2_10=3000-4000").matches(3389, &RDP));
        assert!(rule("Action=Block|Protocol=6|LPort=80|LPort=3389").matches(3389, &RDP));
        assert!(rule("Action=Block").matches(3389, &RDP), "a rule without conditions blocks everything");
        assert!(!rule("Action=Block|Protocol=17|LPort=3389").matches(3389, &RDP), "UDP");
        assert!(!rule("Action=Block|Protocol=6|LPort=RPC").matches(3389, &RDP));
        assert!(!rule(r"Action=Block|App=C:\game\game.exe").matches(3389, &RDP));
        assert!(!parse("x", "v2.31|Action=Block|Active=FALSE|Dir=In|Protocol=6|LPort=3389|").matches(3389, &RDP));
        assert!(!parse("x", "v2.31|Action=Block|Active=TRUE|Dir=Out|Protocol=6|LPort=3389|").matches(3389, &RDP));
    }

    #[test]
    fn ban_lists_are_not_treated_as_blocks() {
        let ban = parse("ban", "v2.31|Action=Block|Active=TRUE|Dir=In|Protocol=6|LPort=3389|RA4=203.0.113.7|Name=Ban|");
        let block = parse("block", "v2.31|Action=Block|Active=TRUE|Dir=In|Protocol=6|LPort=3389|Name=Block|");
        let s = State { local: vec![ban, block], policy: vec![], on: vec![], shields_up: vec![] };
        assert_eq!(s.blocking(3389, &RDP).iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["block"]);
    }
}
