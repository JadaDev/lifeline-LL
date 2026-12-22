use super::{from_wide, items, wide, win_error};
use lifeline_proto::User;
use std::collections::HashSet;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::NetworkManagement::NetManagement::*;
use windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW;
use windows_sys::Win32::Security::{LookupAccountSidW, PSID};
use zeroize::Zeroizing;

const ADMINISTRATORS: &str = "S-1-5-32-544";
const REMOTE_DESKTOP_USERS: &str = "S-1-5-32-555";

fn check(code: u32) -> Result<(), String> {
    match code {
        0 => Ok(()),
        5 => Err("Access denied.".into()),
        2221 => Err("There is no account with that name.".into()),
        2224 => Err("An account with that name already exists.".into()),
        2245 => Err("Windows rejected the password. It must meet this machine's rules for length and complexity.".into()),
        2202 => Err("That is not a valid account name.".into()),
        c if (2100..3000).contains(&c) => Err(format!("Windows refused (network error {c}).")),
        c => Err(win_error(c)),
    }
}

/// Built-in groups have translated names, so they are looked up by their fixed id.
fn group_name(sid: &str) -> Option<String> {
    unsafe {
        let mut p: PSID = null_mut();
        if ConvertStringSidToSidW(wide(sid).as_ptr(), &mut p) == 0 {
            return None;
        }
        let (mut name, mut domain) = ([0u16; 256], [0u16; 256]);
        let (mut n, mut d, mut kind) = (256, 256, 0);
        let ok = LookupAccountSidW(null(), p, name.as_mut_ptr(), &mut n, domain.as_mut_ptr(), &mut d, &mut kind);
        LocalFree(p);
        (ok != 0).then(|| from_wide(name.as_ptr()))
    }
}

fn members(sid: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let Some(group) = group_name(sid) else { return out };
    unsafe {
        let mut buf = null_mut();
        let (mut read, mut total) = (0, 0);
        if NetLocalGroupGetMembers(null(), wide(&group).as_ptr(), 1, &mut buf, MAX_PREFERRED_LENGTH, &mut read, &mut total, null_mut()) == 0 {
            for m in items(buf as *const LOCALGROUP_MEMBERS_INFO_1, read) {
                out.insert(from_wide(m.lgrmi1_name).to_lowercase());
            }
        }
        NetApiBufferFree(buf as *const _);
    }
    out
}

pub fn users() -> Result<Vec<User>, String> {
    let admins = members(ADMINISTRATORS);
    let remote = members(REMOTE_DESKTOP_USERS);
    let mut list = Vec::new();
    let mut resume = 0;
    loop {
        let mut buf = null_mut();
        let (mut read, mut total) = (0, 0);
        let code = unsafe { NetUserEnum(null(), 2, FILTER_NORMAL_ACCOUNT, &mut buf, MAX_PREFERRED_LENGTH, &mut read, &mut total, &mut resume) };
        if code != 0 && code != 234 {
            return Err(check(code).unwrap_err());
        }
        unsafe {
            for u in items(buf as *const USER_INFO_2, read) {
                let name = from_wide(u.usri2_name);
                let key = name.to_lowercase();
                let admin = admins.contains(&key);
                list.push(User {
                    full_name: from_wide(u.usri2_full_name),
                    enabled: u.usri2_flags & UF_ACCOUNTDISABLE == 0,
                    locked: u.usri2_flags & UF_LOCKOUT != 0,
                    admin,
                    remote: admin || remote.contains(&key),
                    last_logon: u.usri2_last_logon as u64,
                    name,
                });
            }
            NetApiBufferFree(buf as *const _);
        }
        if code == 0 {
            break;
        }
    }
    list.sort_by_cached_key(|u| (!u.enabled, !u.admin, u.name.to_lowercase()));
    Ok(list)
}

/// Sets the password as an administrator does: the old one is not needed.
pub fn set_password(user: &str, password: &str) -> Result<(), String> {
    let mut pw = Zeroizing::new(wide(password));
    let info = USER_INFO_1003 { usri1003_password: pw.as_mut_ptr() };
    check(unsafe { NetUserSetInfo(null(), wide(user).as_ptr(), 1003, &info as *const _ as *const u8, null_mut()) })
}

fn change_flags(user: &str, f: impl Fn(u32) -> u32) -> Result<(), String> {
    let name = wide(user);
    unsafe {
        let mut buf = null_mut();
        check(NetUserGetInfo(null(), name.as_ptr(), 1, &mut buf))?;
        let flags = (*(buf as *const USER_INFO_1)).usri1_flags;
        NetApiBufferFree(buf as *const _);
        let info = USER_INFO_1008 { usri1008_flags: f(flags) };
        check(NetUserSetInfo(null(), name.as_ptr(), 1008, &info as *const _ as *const u8, null_mut()))
    }
}

pub fn enable_user(user: &str, enabled: bool) -> Result<(), String> {
    change_flags(user, |f| if enabled { f & !UF_ACCOUNTDISABLE } else { f | UF_ACCOUNTDISABLE })
}

pub fn unlock_user(user: &str) -> Result<(), String> {
    change_flags(user, |f| f & !UF_LOCKOUT)
}

pub fn create_admin(user: &str, password: &str) -> Result<(), String> {
    let mut name = wide(user);
    let mut pw = Zeroizing::new(wide(password));
    let info = USER_INFO_1 {
        usri1_name: name.as_mut_ptr(),
        usri1_password: pw.as_mut_ptr(),
        usri1_password_age: 0,
        usri1_priv: USER_PRIV_USER,
        usri1_home_dir: null_mut(),
        usri1_comment: null_mut(),
        usri1_flags: UF_SCRIPT | UF_DONT_EXPIRE_PASSWD,
        usri1_script_path: null_mut(),
    };
    check(unsafe { NetUserAdd(null(), 1, &info as *const _ as *const u8, null_mut()) })?;
    let group = group_name(ADMINISTRATORS).ok_or("The Administrators group was not found.")?;
    let member = LOCALGROUP_MEMBERS_INFO_3 { lgrmi3_domainandname: name.as_mut_ptr() };
    check(unsafe { NetLocalGroupAddMembers(null(), wide(&group).as_ptr(), 3, &member as *const _ as *const u8, 1) })
        .map_err(|e| format!("The account was created, but could not be made an administrator: {e}"))
}
