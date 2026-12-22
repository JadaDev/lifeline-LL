//! The list of machines. Remembered passwords are encrypted by Windows for this
//! user account, so the file is useless on another computer or to another user.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use std::{fs, io};
use zeroize::Zeroizing;

#[derive(Serialize, Deserialize, Clone)]
pub struct Machine {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub os: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    secret: Option<String>,
    /// Windows/Linux account passwords the owner set through the panel, DPAPI-encrypted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    logins: Vec<Login>,
    /// Named texts the owner saves to type on the remote screen (e.g. a password), DPAPI-encrypted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    snippets: Vec<Snippet>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Login {
    user: String,
    secret: String,
    set: u64,
}

/// A saved account password, as the interface sees it (decrypted for display).
#[derive(Serialize)]
pub struct LoginView {
    user: String,
    password: String,
    set: u64,
}

#[derive(Serialize, Deserialize, Clone)]
struct Snippet {
    label: String,
    secret: String,
    set: u64,
}

/// A saved text to type on the screen, decrypted for the interface.
#[derive(Serialize)]
pub struct SnippetView {
    label: String,
    text: String,
}

/// What the interface gets to see.
#[derive(Serialize)]
pub struct MachineView {
    id: String,
    name: String,
    host: String,
    port: u16,
    platform: String,
    os: String,
    remembered: bool,
}

impl From<&Machine> for MachineView {
    fn from(m: &Machine) -> Self {
        MachineView {
            id: m.id.clone(),
            name: m.name.clone(),
            host: m.host.clone(),
            port: m.port,
            platform: m.platform.clone(),
            os: m.os.clone(),
            remembered: m.secret.is_some(),
        }
    }
}

pub struct Store {
    path: PathBuf,
    machines: Mutex<Vec<Machine>>,
}

impl Store {
    pub fn open(path: PathBuf) -> io::Result<Self> {
        let machines = match fs::read(&path) {
            Ok(b) => match serde_json::from_slice(&b) {
                Ok(m) => m,
                Err(_) => {
                    // Keep the damaged file: it may still hold addresses worth saving.
                    let _ = fs::rename(&path, path.with_extension("damaged.json"));
                    vec![]
                }
            },
            Err(_) => vec![],
        };
        if let Some(d) = path.parent() {
            fs::create_dir_all(d)?;
        }
        Ok(Store { path, machines: Mutex::new(machines) })
    }

    pub fn views(&self) -> Vec<MachineView> {
        self.machines.lock().unwrap().iter().map(MachineView::from).collect()
    }

    pub fn password(&self, id: &str) -> Option<Zeroizing<String>> {
        let list = self.machines.lock().unwrap();
        let secret = list.iter().find(|m| m.id == id)?.secret.clone()?;
        let bytes = Zeroizing::new(crypt(&unhex(&secret)?, false)?);
        String::from_utf8(bytes.to_vec()).ok().map(Zeroizing::new)
    }

    /// Add or update the machine at this address after a successful sign-in.
    pub fn remember(&self, host: &str, port: u16, name: &str, platform: &str, os: &str, password: Option<&str>) -> Result<String, String> {
        let secret = match password {
            Some(p) => Some(hex(&crypt(p.as_bytes(), true).ok_or("Windows could not encrypt the password.")?)),
            None => None,
        };
        let mut list = self.machines.lock().unwrap();
        let id = match list.iter_mut().find(|m| m.host.eq_ignore_ascii_case(host) && m.port == port) {
            Some(m) => {
                (m.platform, m.os, m.secret) = (platform.into(), os.into(), secret);
                m.id.clone()
            }
            None => {
                let next = list.iter().filter_map(|m| m.id.parse::<u64>().ok()).max().unwrap_or(0) + 1;
                let id = next.to_string();
                let name = if name.is_empty() { host } else { name };
                list.push(Machine { id: id.clone(), name: name.into(), host: host.into(), port, platform: platform.into(), os: os.into(), secret, logins: vec![], snippets: vec![] });
                id
            }
        };
        self.save(&list)?;
        Ok(id)
    }

    /// Remember an account password for this machine, so the owner can read it later.
    pub fn save_login(&self, id: &str, user: &str, password: &str) -> Result<(), String> {
        let secret = hex(&crypt(password.as_bytes(), true).ok_or("Windows could not encrypt the password to save it.")?);
        let mut list = self.machines.lock().unwrap();
        let m = list.iter_mut().find(|m| m.id == id).ok_or("That machine is no longer in the list.")?;
        match m.logins.iter_mut().find(|l| l.user.eq_ignore_ascii_case(user)) {
            Some(l) => (l.secret, l.set) = (secret, now()),
            None => m.logins.push(Login { user: user.into(), secret, set: now() }),
        }
        self.save(&list)
    }

    pub fn logins(&self, id: &str) -> Vec<LoginView> {
        let list = self.machines.lock().unwrap();
        let Some(m) = list.iter().find(|m| m.id == id) else { return vec![] };
        m.logins
            .iter()
            .filter_map(|l| {
                let bytes = crypt(&unhex(&l.secret)?, false)?;
                Some(LoginView { user: l.user.clone(), password: String::from_utf8(bytes).ok()?, set: l.set })
            })
            .collect()
    }

    pub fn forget_login(&self, id: &str, user: &str) -> Result<(), String> {
        let mut list = self.machines.lock().unwrap();
        if let Some(m) = list.iter_mut().find(|m| m.id == id) {
            m.logins.retain(|l| !l.user.eq_ignore_ascii_case(user));
        }
        self.save(&list)
    }

    /// Save (or replace) a named text to type on the remote screen.
    pub fn save_snippet(&self, id: &str, label: &str, text: &str) -> Result<(), String> {
        let label = label.trim();
        if label.is_empty() {
            return Err("Give the text a name.".into());
        }
        let secret = hex(&crypt(text.as_bytes(), true).ok_or("Windows could not encrypt the text to save it.")?);
        let mut list = self.machines.lock().unwrap();
        let m = list.iter_mut().find(|m| m.id == id).ok_or("That machine is no longer in the list.")?;
        match m.snippets.iter_mut().find(|s| s.label.eq_ignore_ascii_case(label)) {
            Some(s) => (s.secret, s.set) = (secret, now()),
            None => m.snippets.push(Snippet { label: label.into(), secret, set: now() }),
        }
        self.save(&list)
    }

    pub fn snippets(&self, id: &str) -> Vec<SnippetView> {
        let list = self.machines.lock().unwrap();
        let Some(m) = list.iter().find(|m| m.id == id) else { return vec![] };
        m.snippets
            .iter()
            .filter_map(|s| {
                let bytes = crypt(&unhex(&s.secret)?, false)?;
                Some(SnippetView { label: s.label.clone(), text: String::from_utf8(bytes).ok()? })
            })
            .collect()
    }

    pub fn forget_snippet(&self, id: &str, label: &str) -> Result<(), String> {
        let mut list = self.machines.lock().unwrap();
        if let Some(m) = list.iter_mut().find(|m| m.id == id) {
            m.snippets.retain(|s| !s.label.eq_ignore_ascii_case(label));
        }
        self.save(&list)
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Enter a name.".into());
        }
        let mut list = self.machines.lock().unwrap();
        list.iter_mut().find(|m| m.id == id).ok_or("That machine is no longer in the list.")?.name = name.into();
        self.save(&list)
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        let mut list = self.machines.lock().unwrap();
        list.retain(|m| m.id != id);
        self.save(&list)
    }

    fn save(&self, list: &[Machine]) -> Result<(), String> {
        let tmp = self.path.with_extension("tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(list).map_err(|e| e.to_string())?)
            .and_then(|_| fs::rename(&tmp, &self.path))
            .map_err(|e| format!("The machine list could not be saved: {e}"))
    }
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.is_ascii() || s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

#[cfg(windows)]
fn crypt(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::*;
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    unsafe {
        let ok = if protect {
            CryptProtectData(&input, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        if ok == 0 {
            return None;
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        std::ptr::write_bytes(out.pbData, 0, out.cbData as usize);
        LocalFree(out.pbData as _);
        Some(v)
    }
}

/// No system encryption is wired up elsewhere, so passwords are not remembered there.
#[cfg(not(windows))]
fn crypt(_: &[u8], _: bool) -> Option<Vec<u8>> {
    None
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn passwords_are_encrypted_and_come_back() {
        let dir = std::env::temp_dir().join(format!("lifeline-store-{}", std::process::id()));
        let path = dir.join("machines.json");
        let s = Store::open(path.clone()).unwrap();
        let a = s.remember("10.0.0.5", 47600, "web", "windows", "", Some("a secret pässword")).unwrap();
        let b = s.remember("10.0.0.6", 47600, "", "linux", "", None).unwrap();
        assert_ne!(a, b);
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("secret p"));
        let s = Store::open(path.clone()).unwrap();
        assert_eq!(s.password(&a).unwrap().as_str(), "a secret pässword");
        assert!(s.password(&b).is_none());
        // Signing in again without "remember" forgets the old password but keeps the name.
        s.rename(&a, "My server").unwrap();
        assert_eq!(s.remember("10.0.0.5", 47600, "web", "windows", "", None).unwrap(), a);
        assert!(s.password(&a).is_none());
        assert_eq!(s.views()[0].name, "My server");
        // Saved account passwords are encrypted on disk and come back for display.
        s.save_login(&b, "Administrator", "win-secret-7788").unwrap();
        s.save_login(&b, "Administrator", "win-secret-9900").unwrap();
        assert!(!fs::read_to_string(&path).unwrap().contains("win-secret"));
        let s = Store::open(path.clone()).unwrap();
        let saved = s.logins(&b);
        assert_eq!(saved.len(), 1, "the same account is updated, not duplicated");
        assert_eq!(saved[0].password, "win-secret-9900");
        s.forget_login(&b, "administrator").unwrap();
        assert!(s.logins(&b).is_empty());
        s.remove(&a).unwrap();
        assert_eq!(s.views().len(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
