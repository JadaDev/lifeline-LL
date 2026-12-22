//! Finds out why Remote Desktop cannot be reached, and puts it back.

use super::{accounts, firewall, ports, services, sessions};
use lifeline_proto::*;
use std::thread;
use std::time::Duration;
use windows_sys::Win32::System::Services::{SERVICE_AUTO_START, SERVICE_DEMAND_START, SERVICE_DISABLED};
use winreg::enums::*;
use winreg::RegKey;

const TS: &str = r"SYSTEM\CurrentControlSet\Control\Terminal Server";
const LISTENER: &str = r"SYSTEM\CurrentControlSet\Control\Terminal Server\WinStations\RDP-Tcp";
const TS_POLICY: &str = r"SOFTWARE\Policies\Microsoft\Windows NT\Terminal Services";
const RULE: &str = "JadaDev LL - Remote Desktop";

fn read(key: &str, name: &str) -> Option<u32> {
    RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(key).ok()?.get_value(name).ok()
}

fn write(key: &str, name: &str, value: u32) -> Result<(), String> {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(key, KEY_SET_VALUE)
        .and_then(|k| k.set_value(name, &value))
        .map_err(|e| e.to_string())
}

pub fn rdp_port() -> u16 {
    read(LISTENER, "PortNumber").map(|p| p as u16).filter(|p| *p != 0).unwrap_or(3389)
}

fn check(id: &str, title: &str, (health, detail): (Health, String)) -> Check {
    Check { id: id.into(), title: title.into(), health, detail }
}

fn names(rules: &[&firewall::Rule]) -> String {
    rules.iter().map(|r| format!("\"{}\"", r.name)).collect::<Vec<_>>().join(", ")
}

pub fn access_check() -> AccessReport {
    use Health::*;
    let port = rdp_port();
    let fw = firewall::read();
    let (blocks, policy) = (fw.blocking(port, &firewall::RDP), fw.policy_blocking(port, &firewall::RDP));

    let wall = if fw.on.is_empty() {
        (Warn, "Windows Firewall is off. Nothing is blocked, and nothing is protected.".into())
    } else if !fw.shields_up.is_empty() {
        (Broken, format!("All incoming connections are blocked on: {}.", fw.shields_up.join(", ")))
    } else if !policy.is_empty() {
        (Broken, format!("Group policy blocks port {port} with {}.", names(&policy)))
    } else if !blocks.is_empty() {
        (Broken, format!("Port {port} is blocked by {}.", names(&blocks)))
    } else if fw.open_to_all(port, &firewall::RDP) {
        (Ok, format!("Port {port} is open."))
    } else if fw.open_to_some(port, &firewall::RDP) {
        (Warn, format!("Port {port} is open only to certain addresses or networks."))
    } else {
        (Broken, format!("No rule lets port {port} in."))
    };

    let setting = match (read(TS_POLICY, "fDenyTSConnections"), read(TS, "fDenyTSConnections"), read(LISTENER, "fEnableWinStation")) {
        (Some(1), _, _) => (Broken, "Group policy has turned Remote Desktop off.".into()),
        (None, Some(1) | None, _) => (Broken, "Remote Desktop is turned off in Windows settings.".into()),
        (_, _, Some(0)) => (Broken, "The Remote Desktop listener is disabled.".into()),
        _ => (Ok, "Remote Desktop is turned on.".into()),
    };

    let service = match services::query("TermService") {
        Err(e) => (Broken, format!("The Remote Desktop service cannot be read. {e}")),
        Result::Ok((_, SERVICE_DISABLED)) => (Broken, "Remote Desktop Services is disabled.".into()),
        Result::Ok((false, _)) => (Broken, "Remote Desktop Services is stopped.".into()),
        Result::Ok((true, _)) => (Ok, "Remote Desktop Services is running.".into()),
    };

    let answers = if ports::is_listening(port) {
        (Ok, format!("Port {port} answers."))
    } else {
        (Broken, format!("Nothing answers on port {port}."))
    };

    let account = match accounts::users() {
        Err(e) => (Warn, format!("Accounts could not be read. {e}")),
        Result::Ok(list) => {
            let usable: Vec<_> = list.iter().filter(|u| u.remote && u.enabled && !u.locked).map(|u| u.name.as_str()).collect();
            if !usable.is_empty() {
                (Ok, format!("Can sign in: {}.", usable.join(", ")))
            } else if list.iter().any(|u| u.remote && u.locked) {
                (Broken, "Every account that may sign in is locked. Unlock one under Accounts.".into())
            } else {
                (Broken, "No enabled local account may sign in. Enable or create one under Accounts.".into())
            }
        }
    };

    AccessReport {
        kind: "RDP".into(),
        port,
        checks: vec![
            check("firewall", "Firewall", wall),
            check("setting", "Remote Desktop setting", setting),
            check("service", "Service", service),
            check("port", "Port", answers),
            check("account", "Account", account),
        ],
    }
}

pub fn access_repair() -> RepairReport {
    let mut steps: Vec<RepairStep> = Vec::new();
    let mut step = |title: &str, r: Result<(), String>| {
        steps.push(RepairStep { title: title.into(), ok: r.is_ok(), detail: r.err().unwrap_or_default() });
    };
    let port = rdp_port();

    if read(TS_POLICY, "fDenyTSConnections") == Some(1) {
        step("Allow Remote Desktop in group policy", write(TS_POLICY, "fDenyTSConnections", 0));
    }
    if read(TS, "fDenyTSConnections") != Some(0) {
        step("Turn on Remote Desktop", write(TS, "fDenyTSConnections", 0));
    }
    if read(LISTENER, "fEnableWinStation") == Some(0) {
        step("Enable the Remote Desktop listener", write(LISTENER, "fEnableWinStation", 1));
    }

    // TermService needs the other two for full sessions; they are normally started on demand.
    for name in ["SessionEnv", "UmRdpService"] {
        if services::query(name).is_ok_and(|(_, start)| start == SERVICE_DISABLED) {
            step(&format!("Enable service {name}"), services::set_start(name, SERVICE_DEMAND_START));
        }
    }
    let state = services::query("TermService");
    if state.as_ref().is_ok_and(|(_, start)| *start == SERVICE_DISABLED) {
        step("Enable Remote Desktop Services", services::set_start("TermService", SERVICE_AUTO_START));
    }
    if !state.is_ok_and(|(running, _)| running) {
        step("Start Remote Desktop Services", services::start("TermService"));
    }

    let fw = firewall::read();
    if !fw.on.is_empty() {
        if !fw.shields_up.is_empty() {
            step("Stop blocking all incoming connections", firewall::lower_shields());
        }
        for r in fw.blocking(port, &firewall::RDP) {
            step(&format!("Disable firewall rule \"{}\"", r.name), firewall::disable_rule(&r.id));
        }
        if !fw.open_to_some(port, &firewall::RDP) {
            step(&format!("Open port {port} in the firewall"), firewall::allow_port(RULE, port));
        }
        if !fw.policy_blocking(port, &firewall::RDP).is_empty() {
            step("Remove the group policy block", Err("Only the policy's owner can change this rule.".into()));
        }
    }

    // The listener appears a moment after the setting changes.
    let answers = || (0..10).any(|i| ports::is_listening(port) || { thread::sleep(Duration::from_millis(if i < 9 { 500 } else { 0 })); false });
    if !answers() {
        // Never cut off someone who is working, whatever the port looks like.
        let busy = sessions::sessions().is_ok_and(|l| l.iter().any(|s| !s.console && s.state == "active"));
        if busy {
            step("Restart Remote Desktop Services", Err("Skipped, because someone is connected over Remote Desktop right now.".into()));
            return RepairReport { steps, after: access_check() };
        }
        step("Restart Remote Desktop Services", services::restart("TermService"));
        step(&format!("Wait for port {port} to answer"), if answers() { Ok(()) } else { Err(format!("Port {port} is still silent. Restarting the machine may help.")) });
    }
    RepairReport { steps, after: access_check() }
}
