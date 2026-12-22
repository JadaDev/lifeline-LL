use super::{from_wide, items, wide, win_error};
use lifeline_proto::{Service, ServiceVerb};
use std::ptr::{null, null_mut};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Services::*;

pub struct Sc(SC_HANDLE);
impl Drop for Sc {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.0) };
    }
}

fn last() -> String {
    win_error(unsafe { GetLastError() })
}

fn manager(access: u32) -> Result<Sc, String> {
    let h = unsafe { OpenSCManagerW(null(), null(), access) };
    if h.is_null() { Err(last()) } else { Ok(Sc(h)) }
}

fn open(name: &str, access: u32) -> Result<Sc, String> {
    let m = manager(SC_MANAGER_CONNECT)?;
    let h = unsafe { OpenServiceW(m.0, wide(name).as_ptr(), access) };
    if h.is_null() { Err(format!("{name}: {}", last())) } else { Ok(Sc(h)) }
}

/// Service APIs return structs followed by their strings, so the buffer must be aligned.
fn buffer(bytes: u32) -> Vec<u64> {
    vec![0u64; (bytes as usize).div_ceil(8) + 1]
}

fn start_type(s: &Sc) -> Option<u32> {
    unsafe {
        let mut need = 0;
        QueryServiceConfigW(s.0, null_mut(), 0, &mut need);
        let mut buf = buffer(need);
        let cfg = buf.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW;
        (QueryServiceConfigW(s.0, cfg, (buf.len() * 8) as u32, &mut need) != 0).then(|| (*cfg).dwStartType)
    }
}

fn state(s: &Sc) -> Result<u32, String> {
    unsafe {
        let mut st: SERVICE_STATUS_PROCESS = std::mem::zeroed();
        let mut need = 0;
        let size = std::mem::size_of::<SERVICE_STATUS_PROCESS>() as u32;
        if QueryServiceStatusEx(s.0, SC_STATUS_PROCESS_INFO, &mut st as *mut _ as *mut u8, size, &mut need) == 0 {
            return Err(last());
        }
        Ok(st.dwCurrentState)
    }
}

/// (running, start type) of one service.
pub fn query(name: &str) -> Result<(bool, u32), String> {
    let s = open(name, SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG)?;
    Ok((state(&s)? == SERVICE_RUNNING, start_type(&s).ok_or_else(last)?))
}

pub fn services() -> Result<Vec<Service>, String> {
    let m = manager(SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE)?;
    let (mut need, mut count) = (0, 0);
    let mut buf = buffer(0);
    loop {
        let mut resume = 0;
        let ok = unsafe {
            EnumServicesStatusExW(m.0, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_STATE_ALL, buf.as_mut_ptr() as *mut u8, (buf.len() * 8) as u32, &mut need, &mut count, &mut resume, null())
        };
        if ok != 0 {
            break;
        }
        if unsafe { GetLastError() } != ERROR_MORE_DATA {
            return Err(last());
        }
        buf = buffer((buf.len() * 8) as u32 + need + 4096);
    }
    let items = unsafe { items(buf.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW, count) };
    let mut list: Vec<Service> = items
        .iter()
        .map(|i| {
            let name = unsafe { from_wide(i.lpServiceName) };
            let h = unsafe { OpenServiceW(m.0, i.lpServiceName, SERVICE_QUERY_CONFIG) };
            let start = if h.is_null() { None } else { start_type(&Sc(h)) };
            Service {
                title: unsafe { from_wide(i.lpDisplayName) },
                name,
                state: match i.ServiceStatusProcess.dwCurrentState {
                    SERVICE_RUNNING => "running",
                    SERVICE_STOPPED => "stopped",
                    _ => "pending",
                }
                .into(),
                start: match start {
                    Some(SERVICE_AUTO_START) => "auto",
                    Some(SERVICE_DEMAND_START) => "manual",
                    Some(SERVICE_DISABLED) => "disabled",
                    _ => "other",
                }
                .into(),
            }
        })
        .collect();
    list.sort_by_cached_key(|s| s.title.to_lowercase());
    Ok(list)
}

fn wait_for(s: &Sc, want: u32, name: &str) -> Result<(), String> {
    let end = Instant::now() + Duration::from_secs(40);
    let begun = Instant::now();
    loop {
        let now = state(s)?;
        if now == want {
            return Ok(());
        }
        // A service that fails while starting falls straight back to stopped.
        if want == SERVICE_RUNNING && now == SERVICE_STOPPED && begun.elapsed() > Duration::from_secs(2) {
            return Err(format!("{name} stopped again right after it was started."));
        }
        if Instant::now() > end {
            return Err(format!("{name} did not respond within 40 seconds."));
        }
        thread::sleep(Duration::from_millis(150));
    }
}

pub fn start(name: &str) -> Result<(), String> {
    let s = open(name, SERVICE_START | SERVICE_QUERY_STATUS)?;
    if unsafe { StartServiceW(s.0, 0, null()) } == 0 {
        let e = unsafe { GetLastError() };
        if e != ERROR_SERVICE_ALREADY_RUNNING {
            return Err(format!("{name}: {}", win_error(e)));
        }
    }
    wait_for(&s, SERVICE_RUNNING, name)
}

/// Stop a service together with everything that depends on it. If that fails halfway,
/// whatever was already stopped is started again.
pub fn stop(name: &str) -> Result<(), String> {
    let mut stopped = Vec::new();
    stop_all(name, &mut stopped, false).inspect_err(|_| stopped.iter().rev().for_each(|d| drop(start_again(d))))
}

fn stop_all(name: &str, stopped: &mut Vec<String>, comes_back: bool) -> Result<(), String> {
    let s = open(name, SERVICE_STOP | SERVICE_QUERY_STATUS | SERVICE_ENUMERATE_DEPENDENTS)?;
    unsafe {
        let (mut need, mut count) = (0, 0);
        EnumDependentServicesW(s.0, SERVICE_ACTIVE, null_mut(), 0, &mut need, &mut count);
        let mut buf = buffer(need);
        let p = buf.as_mut_ptr() as *mut ENUM_SERVICE_STATUSW;
        if need > 0 && EnumDependentServicesW(s.0, SERVICE_ACTIVE, p, (buf.len() * 8) as u32, &mut need, &mut count) != 0 {
            // Windows returns them in the order they have to be stopped.
            let deps: Vec<String> = items(p, count).iter().map(|d| from_wide(d.lpServiceName)).collect();
            for dep in &deps {
                if dep.eq_ignore_ascii_case(super::SERVICE) {
                    return Err("The LL Receiver depends on that service.".into());
                }
                if !comes_back && super::VITAL_SERVICES.contains(&dep.to_lowercase().as_str()) {
                    return Err(format!("{dep} depends on that service, and the machine needs it."));
                }
            }
            for dep in deps {
                stop_one(&open(&dep, SERVICE_STOP | SERVICE_QUERY_STATUS)?, &dep)?;
                stopped.push(dep);
            }
        }
    }
    stop_one(&s, name)
}

/// A service that is slow to stop cannot be started until it has, so keep trying.
fn start_again(name: &str) -> Result<(), String> {
    let mut result = start(name);
    for _ in 0..10 {
        if result.is_ok() {
            break;
        }
        thread::sleep(Duration::from_secs(1));
        result = start(name);
    }
    result
}

fn stop_one(s: &Sc, name: &str) -> Result<(), String> {
    let mut st: SERVICE_STATUS = unsafe { std::mem::zeroed() };
    if unsafe { ControlService(s.0, SERVICE_CONTROL_STOP, &mut st) } == 0 {
        let e = unsafe { GetLastError() };
        if e != ERROR_SERVICE_NOT_ACTIVE && e != ERROR_SERVICE_CANNOT_ACCEPT_CTRL {
            return Err(format!("{name}: {}", win_error(e)));
        }
    }
    wait_for(s, SERVICE_STOPPED, name)
}

pub fn restart(name: &str) -> Result<(), String> {
    let mut dependents = Vec::new();
    let stopped = stop_all(name, &mut dependents, true);
    // Whatever went wrong above, nothing may be left stopped.
    let mut result = start_again(name);
    for d in dependents.iter().rev() {
        result = result.and(start_again(d));
    }
    result.and(stopped)
}

pub fn set_start(name: &str, kind: u32) -> Result<(), String> {
    let s = open(name, SERVICE_CHANGE_CONFIG)?;
    let ok = unsafe {
        ChangeServiceConfigW(s.0, SERVICE_NO_CHANGE, kind, SERVICE_NO_CHANGE, null(), null(), null_mut(), null(), null(), null(), null())
    };
    if ok != 0 {
        return Ok(());
    }

    Err(format!("{name}: {}", last()))
}

pub fn service_action(name: &str, action: ServiceVerb) -> Result<(), String> {
    match action {
        ServiceVerb::Start => start(name),
        ServiceVerb::Stop => stop(name),
        ServiceVerb::Restart => restart(name),
        ServiceVerb::Enable => set_start(name, SERVICE_AUTO_START),
        ServiceVerb::Disable => set_start(name, SERVICE_DISABLED),
    }
}
