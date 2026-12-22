mod access;
mod accounts;
mod firewall;
mod install;
mod ports;
mod screen;
mod services;
mod sessions;
mod ui;

pub use access::{access_check, access_repair};
pub use accounts::{create_admin, enable_user, set_password, unlock_user, users};
pub use firewall::keep_port_open;
pub use install::{elevate, install, status, uninstall};
pub use screen::screen;
pub use services::{service_action, services};
pub use sessions::{sessions, sign_out};
pub use ui::{hide_console, message_box, show_window};

use lifeline_proto::PowerVerb;
use portable_pty::CommandBuilder;
use std::ffi::c_void;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetLogicalDrives, ReplaceFileW};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

pub const SERVICE: &str = "LL_RDP";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// # Safety
/// `p` must be null or point to a NUL-terminated string.
pub unsafe fn from_wide(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let len = (0..).take_while(|&i| *p.add(i) != 0).count();
    String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
}

/// A list returned by Windows, which uses a null pointer for an empty one.
///
/// # Safety
/// Unless null or `count` is 0, `p` must point to `count` valid items that outlive the result.
pub unsafe fn items<'a, T>(p: *const T, count: u32) -> &'a [T] {
    if p.is_null() || count == 0 { &[] } else { std::slice::from_raw_parts(p, count as usize) }
}

pub fn win_error(code: u32) -> String {
    io::Error::from_raw_os_error(code as i32).to_string()
}

fn install_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("ProgramW6432").or_else(|| std::env::var_os("ProgramFiles")).unwrap_or("C:\\Program Files".into()))
        .join("JadaDev LL Receiver")
}

/// Below Program Files rather than ProgramData, where any user could create the folder first.
pub fn data_dir() -> PathBuf {
    install_dir().join("data")
}

/// A handle that closes itself.
pub struct Owned(pub HANDLE);
unsafe impl Send for Owned {}
unsafe impl Sync for Owned {}
impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe { CloseHandle(self.0) };
        }
    }
}

fn own_token(access: TOKEN_ACCESS_MASK) -> io::Result<Owned> {
    let mut t: HANDLE = std::ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), access, &mut t) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Owned(t))
}

pub fn privileged() -> bool {
    let Ok(t) = own_token(TOKEN_QUERY) else { return false };
    let mut e = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut n = 0;
    let size = std::mem::size_of::<TOKEN_ELEVATION>() as u32;
    unsafe { GetTokenInformation(t.0, TokenElevation, &mut e as *mut _ as *mut c_void, size, &mut n) != 0 && e.TokenIsElevated != 0 }
}

/// Switch on the privileges SYSTEM holds but leaves off by default. Without them
/// (in a foreground test) everything still works within the user's own rights.
pub fn prepare() {
    let Ok(t) = own_token(TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY) else { return };
    for name in ["SeBackupPrivilege", "SeTcbPrivilege", "SeAssignPrimaryTokenPrivilege", "SeIncreaseQuotaPrivilege", "SeDebugPrivilege"] {
        unsafe {
            let mut luid = LUID { LowPart: 0, HighPart: 0 };
            if LookupPrivilegeValueW(std::ptr::null(), wide(name).as_ptr(), &mut luid) != 0 {
                let p = TOKEN_PRIVILEGES {
                    PrivilegeCount: 1,
                    Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }],
                };
                AdjustTokenPrivileges(t.0, 0, &p, 0, std::ptr::null_mut(), std::ptr::null_mut());
            }
        }
    }
}

fn system32(exe: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into())).join("System32").join(exe)
}

/// Run a system tool by full path and return its output, or its error text.
fn tool(exe: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(system32(exe))
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("{exe}: {e}"))?;
    let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
    if out.status.success() {
        Ok(text(&out.stdout))
    } else {
        let e = text(&out.stderr);
        Err(if e.is_empty() { text(&out.stdout) } else { e })
    }
}

pub fn power(action: PowerVerb) -> Result<(), String> {
    // Three seconds is enough for the answer to reach the controller.
    let verb = if action == PowerVerb::Restart { "/r" } else { "/s" };
    tool("shutdown.exe", &[verb, "/f", "/t", "3", "/c", "Requested from LL Controller"]).map(|_| ())
}

pub fn roots() -> Vec<String> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26).filter(|i| mask & (1 << i) != 0).map(|i| format!("{}:\\", (b'A' + i as u8) as char)).collect()
}

/// (free, total) bytes of the disk that holds `dir`.
pub fn disk_space(dir: &std::path::Path) -> Option<(u64, u64)> {
    let (mut free, mut total) = (0, 0);
    let ok = unsafe { GetDiskFreeSpaceExW(wide(&dir.to_string_lossy()).as_ptr(), &mut free, &mut total, std::ptr::null_mut()) };
    (ok != 0).then_some((free, total))
}

/// Put `new` in the place of `old`. A file that was there passes on its permissions and creation date.
pub fn replace(new: &std::path::Path, old: &std::path::Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let w = |p: &std::path::Path| p.as_os_str().encode_wide().chain(Some(0)).collect::<Vec<u16>>();
    let regular = std::fs::symlink_metadata(old).is_ok_and(|m| m.is_file());
    if regular && unsafe { ReplaceFileW(w(old).as_ptr(), w(new).as_ptr(), std::ptr::null(), 0, std::ptr::null(), std::ptr::null()) } != 0 {
        return Ok(());
    }
    // Some disks, such as FAT ones, cannot do that.
    std::fs::rename(new, old)
}

pub fn has_pty() -> bool {
    unsafe {
        let k = GetModuleHandleW(wide("kernel32.dll").as_ptr());
        !k.is_null() && GetProcAddress(k, c"CreatePseudoConsole".as_ptr() as *const u8).is_some()
    }
}

pub fn shell_command(shell: &str) -> CommandBuilder {
    let mut c = if shell == "cmd" {
        CommandBuilder::new(system32("cmd.exe"))
    } else {
        let mut c = CommandBuilder::new(system32("WindowsPowerShell\\v1.0\\powershell.exe"));
        c.args(["-NoLogo", "-ExecutionPolicy", "Bypass"]);
        c
    };
    c.cwd("C:\\");
    c
}

/// Ports the receiver must never take: the machine's own ways in and Windows' basic services.
pub fn reserved_port(port: u16) -> bool {
    port == access::rdp_port() || [22, 53, 88, 135, 139, 389, 445, 3389, 5985, 5986].contains(&port)
}

pub fn port_in_use(port: u16) -> bool {
    ports::is_listening(port)
}

/// Services a server cannot start, reach the network or sign anyone in without.
pub const VITAL_SERVICES: &[&str] = &[
    "rpcss", "dcomlaunch", "rpceptmapper", "lsm", "samss", "netlogon", "ntds", "kdc", "profsvc", "usermanager", "eventlog", "nsi", "dhcp", "nlasvc", "netprofm", "bfe",
    "mpssvc", "plugplay", "power", "brokerinfrastructure", "systemeventsbroker", "coremessagingregistrar", "gpsvc", "schedule", "cryptsvc", "lanmanworkstation",
];

/// Ending one of these crashes Windows or takes down a group of services at once.
pub const VITAL_PROCESSES: &[&str] = &["system", "registry", "smss.exe", "csrss.exe", "wininit.exe", "winlogon.exe", "services.exe", "lsass.exe", "lsaiso.exe", "svchost.exe"];

pub fn internal_command(name: &str, args: &[String]) -> Option<io::Result<()>> {
    match name {
        "service" => Some(install::service_main()),
        "watchdog" => Some(install::watchdog()),
        "screen-helper" => Some(screen::helper(args)),
        // The window, reopened as administrator by elevate("gui").
        "gui" => Some(ui::show_window()),
        _ => None,
    }
}
