//! Machine facts that `sysinfo` provides on every platform.

use crate::platform;
use lifeline_proto::*;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};
use sysinfo::{CpuRefreshKind, Disks, MemoryRefreshKind, Networks, Pid, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System, UpdateKind, Users, MINIMUM_CPU_UPDATE_INTERVAL};

struct Sampler {
    sys: System,
    cpu_at: Option<Instant>,
    procs_at: Option<Instant>,
}

static SAMPLER: Mutex<Option<Sampler>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut Sampler) -> T) -> T {
    let mut guard = SAMPLER.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(|| Sampler {
        sys: System::new_with_specifics(
            RefreshKind::nothing().with_cpu(CpuRefreshKind::nothing().with_cpu_usage()).with_memory(MemoryRefreshKind::everything()),
        ),
        cpu_at: None,
        procs_at: None,
    }))
}

/// CPU load is measured between two samples; an old first sample would average over hours.
fn stale(t: Option<Instant>) -> bool {
    t.is_none_or(|t| t.elapsed() > Duration::from_secs(10))
}

pub fn overview() -> Overview {
    let mut o = with(|s| {
        if stale(s.cpu_at) {
            s.sys.refresh_cpu_usage();
            thread::sleep(MINIMUM_CPU_UPDATE_INTERVAL);
        }
        s.sys.refresh_cpu_usage();
        s.cpu_at = Some(Instant::now());
        s.sys.refresh_memory();
        Overview {
            cpu: s.sys.global_cpu_usage(),
            cores: s.sys.cpus().len(),
            cpu_name: s.sys.cpus().first().map(|c| c.brand().trim().to_string()).unwrap_or_default(),
            memory_total: s.sys.total_memory(),
            memory_used: s.sys.used_memory(),
            uptime: System::uptime(),
            disks: vec![],
            addresses: vec![],
        }
    });
    let mut seen = Vec::new();
    for d in Disks::new_with_refreshed_list().list() {
        let mount = d.mount_point().to_string_lossy().into_owned();
        let device = d.name().to_string_lossy().into_owned();
        // Bind mounts and container layers repeat the same device on Linux.
        if d.total_space() == 0 || (cfg!(unix) && (!device.starts_with("/dev/") || device.starts_with("/dev/loop") || seen.contains(&device))) {
            continue;
        }
        seen.push(device.clone());
        o.disks.push(Disk { name: device, mount, total: d.total_space(), free: d.available_space() });
    }
    o.disks.sort_by(|a, b| a.mount.cmp(&b.mount));
    for (_, n) in Networks::new_with_refreshed_list().iter() {
        for ip in n.ip_networks() {
            let link_local = matches!(ip.addr, std::net::IpAddr::V6(v) if v.segments()[0] & 0xffc0 == 0xfe80)
                || matches!(ip.addr, std::net::IpAddr::V4(v) if v.is_link_local());
            if !ip.addr.is_loopback() && !link_local {
                o.addresses.push(ip.addr.to_string());
            }
        }
    }
    o.addresses.sort_by_key(|a| (a.contains(':'), a.clone()));
    o.addresses.dedup();
    o
}

pub fn processes() -> Vec<Process> {
    let users = Users::new_with_refreshed_list();
    with(|s| {
        let kind = ProcessRefreshKind::nothing().with_cpu().with_memory().with_user(UpdateKind::OnlyIfNotSet).with_exe(UpdateKind::OnlyIfNotSet);
        if stale(s.procs_at) {
            s.sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
            thread::sleep(MINIMUM_CPU_UPDATE_INTERVAL);
        }
        s.sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
        s.procs_at = Some(Instant::now());
        let cores = thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f32;
        let mut list: Vec<Process> = s
            .sys
            .processes()
            .values()
            // Linux lists threads as processes too.
            .filter(|p| p.thread_kind().is_none())
            .map(|p| Process {
                pid: p.pid().as_u32(),
                name: p.name().to_string_lossy().into_owned(),
                path: p.exe().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default(),
                user: p
                    .user_id()
                    .map(|id| match id.to_string().as_str() {
                        "S-1-5-18" => "SYSTEM".to_string(),
                        "S-1-5-19" => "LOCAL SERVICE".to_string(),
                        "S-1-5-20" => "NETWORK SERVICE".to_string(),
                        _ => users.get_user_by_id(id).map(|u| u.name().to_string()).unwrap_or_default(),
                    })
                    .unwrap_or_default(),
                cpu: p.cpu_usage() / cores,
                memory: p.memory(),
                started: p.start_time(),
            })
            .collect();
        list.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.memory.cmp(&a.memory)));
        list
    })
}

pub fn kill(pid: u32) -> Result<String, String> {
    if pid == std::process::id() {
        return Err("That is the LL Receiver. Ending it would cut you off.".into());
    }
    if pid <= 4 && cfg!(windows) || pid <= 1 {
        return Err("That process is part of the operating system.".into());
    }
    let mut sys = System::new();
    let pid = Pid::from_u32(pid);
    sys.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    let p = sys.process(pid).ok_or("That process has already ended.")?;
    let name = p.name().to_string_lossy().into_owned();
    if platform::VITAL_PROCESSES.contains(&name.to_lowercase().as_str()) {
        return Err(format!("{name} is a vital part of the system. Ending it could crash the machine."));
    }
    if p.kill() { Ok(name) } else { Err(format!("The system refused to end {name}.")) }
}
