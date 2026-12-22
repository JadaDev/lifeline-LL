use super::{data_dir, firewall, install_dir, services, tool, wide, SERVICE};
use crate::config::{self, Config};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{atomic::{AtomicBool, Ordering}, Arc};
use std::thread;
use std::time::Duration;
use windows_service::service::*;
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
use windows_service::{define_windows_service, service_dispatcher};
use windows_sys::Win32::System::Services::SERVICE_AUTO_START;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use winreg::enums::*;
use winreg::RegKey;

const TASK: &str = "JadaDev LL Receiver Watchdog";
const UNINSTALL_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\JadaDev LL Receiver";

fn other<E: std::fmt::Display>(e: E) -> io::Error {
    io::Error::other(e.to_string())
}

fn installed_exe() -> PathBuf {
    install_dir().join("LL_RDP.exe")
}

/// Reopen this program, with `args`, through the Windows elevation prompt.
pub fn elevate(args: &str) -> io::Result<()> {
    let exe = wide(&std::env::current_exe()?.to_string_lossy());
    let r = unsafe { ShellExecuteW(std::ptr::null_mut(), wide("runas").as_ptr(), exe.as_ptr(), wide(args).as_ptr(), std::ptr::null(), 1) };
    if r as usize > 32 {
        std::process::exit(0);
    }
    Err(other("Administrator rights are needed to continue."))
}

/// Only SYSTEM and administrators may read the settings and the log.
fn lock_down(dir: &Path) -> io::Result<()> {
    let d = dir.to_string_lossy();
    tool("icacls.exe", &[&d, "/inheritance:r", "/grant:r", "*S-1-5-18:(OI)(CI)F", "*S-1-5-32-544:(OI)(CI)F"]).map(|_| ()).map_err(other)
}

pub fn install(config: &Config, path: &Path) -> io::Result<()> {
    let exe = installed_exe();
    fs::create_dir_all(data_dir())?;
    lock_down(&data_dir())?;

    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE).map_err(other)?;
    // An upgrade may be running in the receiver's own terminal, which closes when the service
    // stops. So everything is put in place first and the restart comes last: if it is cut
    // short, the watchdog starts the new version within a minute.
    let me = std::env::current_exe()?;
    let old = exe.with_extension("old");
    if fs::canonicalize(&me)? != fs::canonicalize(&exe).unwrap_or_default() {
        let _ = fs::remove_file(&old);
        // A running program cannot be overwritten, but it can be renamed.
        let had_old = exe.exists();
        if had_old {
            fs::rename(&exe, &old)?;
        }
        if let Err(e) = fs::copy(&me, &exe) {
            let _ = fs::remove_file(&exe);
            if had_old {
                let _ = fs::rename(&old, &exe);
            }
            return Err(e);
        }
    }
    config.save(path)?;

    let info = ServiceInfo {
        name: SERVICE.into(),
        display_name: "JadaDev LL Receiver".into(),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: exe.clone(),
        launch_arguments: vec!["service".into()],
        dependencies: vec![],
        account_name: None,
        account_password: None,
    };
    let access = ServiceAccess::CHANGE_CONFIG | ServiceAccess::START | ServiceAccess::QUERY_STATUS;
    let service = match manager.open_service(SERVICE, access) {
        Ok(s) => {
            s.change_config(&info).map_err(other)?;
            s
        }
        Err(_) => manager.create_service(&info, access).map_err(other)?,
    };
    service.set_description("Emergency access for the owner of this machine, independent of Remote Desktop and Windows passwords. Made by JadaDev (JADOVEX).").map_err(other)?;
    let again = |secs| ServiceAction { action_type: ServiceActionType::Restart, delay: Duration::from_secs(secs) };
    service
        .update_failure_actions(ServiceFailureActions {
            reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(3600)),
            reboot_msg: None,
            command: None,
            actions: Some(vec![again(2), again(5), again(30)]),
        })
        .map_err(other)?;
    service.set_failure_actions_on_non_crash_failures(true).map_err(other)?;

    if let Err(e) = firewall::allow_port(firewall::AGENT_RULE, config.port) {
        println!("  The firewall rule could not be added yet ({e}). The receiver keeps trying.");
    }
    let run = format!("\"{}\" watchdog", exe.display());
    if let Err(e) = tool("schtasks.exe", &["/Create", "/TN", TASK, "/SC", "MINUTE", "/MO", "1", "/RU", "SYSTEM", "/RL", "HIGHEST", "/TR", &run, "/F"]) {
        println!("  The watchdog task could not be created ({e}). The receiver works, but will not come back by itself if someone stops it.");
    }
    let (key, _) = RegKey::predef(HKEY_LOCAL_MACHINE).create_subkey(UNINSTALL_KEY)?;
    for (name, value) in [
        ("DisplayName", "JadaDev LL Receiver".to_string()),
        ("Publisher", "JadaDev (JADOVEX)".into()),
        ("DisplayVersion", env!("CARGO_PKG_VERSION").into()),
        ("DisplayIcon", exe.display().to_string()),
        ("InstallLocation", install_dir().display().to_string()),
        ("UninstallString", format!("\"{}\" uninstall", exe.display())),
    ] {
        key.set_value(name, &value)?;
    }

    if services::query(SERVICE).is_ok_and(|(running, _)| running) {
        services::stop(SERVICE).map_err(other)?;
    }
    services::start(SERVICE).map_err(other)?;
    let _ = fs::remove_file(&old);

    let up = (0..20).any(|_| {
        TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], config.port)), Duration::from_millis(500)).is_ok() || {
            thread::sleep(Duration::from_millis(500));
            false
        }
    });
    if up { Ok(()) } else { Err(other(format!("The service is installed, but port {} does not answer. Another program may be using that port.", config.port))) }
}

pub fn uninstall() -> io::Result<()> {
    if !super::privileged() {
        // Windows Settings starts this without administrator rights.
        return elevate("uninstall");
    }
    let _ = tool("schtasks.exe", &["/Delete", "/TN", TASK, "/F"]);
    if services::query(SERVICE).is_ok() {
        let _ = services::stop(SERVICE);
        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).map_err(other)?;
        manager.open_service(SERVICE, ServiceAccess::DELETE).and_then(|s| s.delete()).map_err(other)?;
    }
    let _ = firewall::remove_rule(firewall::AGENT_RULE);
    let _ = RegKey::predef(HKEY_LOCAL_MACHINE).delete_subkey_all(UNINSTALL_KEY);
    let _ = fs::remove_dir_all(data_dir());
    if fs::remove_file(installed_exe()).is_err() && installed_exe().exists() {
        // A running program cannot delete itself, so Windows does it at the next restart.
        use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT};
        for p in [installed_exe(), install_dir()] {
            unsafe { MoveFileExW(wide(&p.to_string_lossy()).as_ptr(), std::ptr::null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
        }
        println!("\n  LL Receiver is removed. Its program file goes away at the next restart.");
    } else {
        let _ = fs::remove_dir(install_dir());
        println!("\n  LL Receiver is removed.");
    }
    Ok(())
}

pub fn status() -> io::Result<()> {
    match services::query(SERVICE) {
        Err(_) => println!("\n  LL Receiver is not installed."),
        Ok((running, start)) => {
            println!("\n  Service:    {}", if running { "running" } else { "stopped" });
            println!("  At startup: {}", if start == SERVICE_AUTO_START { "yes" } else { "NO" });
            if let Ok(c) = Config::load(&config::default_path()) {
                println!("  Port:       {}", c.port);
            }
        }
    }
    Ok(())
}

/// Run once a minute by Task Scheduler: brings the service back if something stopped or disabled it.
pub fn watchdog() -> io::Result<()> {
    let (running, start) = services::query(SERVICE).map_err(other)?;
    if start != SERVICE_AUTO_START {
        services::set_start(SERVICE, SERVICE_AUTO_START).map_err(other)?;
    }
    if !running {
        services::start(SERVICE).map_err(other)?;
    }
    Ok(())
}

define_windows_service!(ffi_service, service_entry);

pub fn service_main() -> io::Result<()> {
    service_dispatcher::start(SERVICE, ffi_service).map_err(|_| other("This command is only used by Windows itself."))
}

fn service_entry(_: Vec<OsString>) {
    let stop = Arc::new(AtomicBool::new(false));
    let signal = stop.clone();
    let Ok(handle) = service_control_handler::register(SERVICE, move |c| match c {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            signal.store(true, Ordering::Relaxed);
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    }) else {
        return;
    };
    let report = |state, accept, code| {
        let _ = handle.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: accept,
            exit_code: ServiceExitCode::Win32(code),
            checkpoint: 0,
            wait_hint: Duration::ZERO,
            process_id: None,
        });
    };
    report(ServiceState::Running, ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN, 0);
    let result = crate::server::run(config::default_path(), true, false, stop);
    report(ServiceState::Stopped, ServiceControlAccept::empty(), if result.is_ok() { 0 } else { 1 });
}
