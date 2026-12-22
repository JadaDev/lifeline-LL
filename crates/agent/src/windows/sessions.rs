use super::{from_wide, items, win_error};
use lifeline_proto::Session;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::System::RemoteDesktop::*;

pub fn console_session() -> Option<u32> {
    let id = unsafe { WTSGetActiveConsoleSessionId() };
    (id != u32::MAX).then_some(id)
}

fn user_of(id: u32) -> String {
    unsafe {
        let mut p = null_mut();
        let mut n = 0;
        if WTSQuerySessionInformationW(WTS_CURRENT_SERVER_HANDLE, id, WTSUserName, &mut p, &mut n) == 0 {
            return String::new();
        }
        let s = from_wide(p);
        WTSFreeMemory(p as *mut _);
        s
    }
}

#[allow(non_upper_case_globals)] // names from the Windows headers
pub fn sessions() -> Result<Vec<Session>, String> {
    let console = console_session();
    unsafe {
        let mut p = null_mut();
        let mut n = 0;
        if WTSEnumerateSessionsW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &mut p, &mut n) == 0 {
            return Err(win_error(GetLastError()));
        }
        let list = items(p, n)
            .iter()
            // Session 0 holds services, and listeners are not sessions.
            .filter(|s| s.SessionId != 0 && s.State != WTSListen)
            .map(|s| Session {
                id: s.SessionId,
                user: user_of(s.SessionId),
                state: match s.State {
                    WTSActive => "active",
                    WTSConnected => "connected",
                    WTSDisconnected => "disconnected",
                    _ => "other",
                }
                .into(),
                console: Some(s.SessionId) == console,
            })
            .collect();
        WTSFreeMemory(p as *mut _);
        Ok(list)
    }
}

pub fn sign_out(id: u32) -> Result<(), String> {
    if unsafe { WTSLogoffSession(WTS_CURRENT_SERVER_HANDLE, id, 0) } == 0 {
        return Err(win_error(unsafe { GetLastError() }));
    }
    Ok(())
}
