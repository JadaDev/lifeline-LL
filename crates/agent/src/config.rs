//! The receiver's settings. The password itself is never stored, only an OPAQUE verifier.

use crate::platform;
use lifeline_proto::auth::Verifier;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::{fs, io};

#[derive(Serialize, Deserialize, Clone)]
pub struct Config {
    pub port: u16,
    /// Also undo "block all incoming connections" and block rules on the receiver's own port.
    #[serde(default)]
    pub keep_reachable: bool,
    setup: String,
    record: String,
}

impl Config {
    pub fn new(port: u16, keep_reachable: bool, password: &str) -> io::Result<Self> {
        let mut c = Config { port, keep_reachable, setup: String::new(), record: String::new() };
        c.set_password(password)?;
        Ok(c)
    }

    pub fn set_password(&mut self, password: &str) -> io::Result<()> {
        let v = lifeline_proto::auth::register(password)?;
        self.setup = hex(&v.setup);
        self.record = hex(&v.record);
        Ok(())
    }

    pub fn verifier(&self) -> io::Result<Verifier> {
        Ok(Verifier { setup: unhex(&self.setup)?, record: unhex(&self.record)? })
    }

    pub fn load(path: &Path) -> io::Result<Self> {
        let c: Config = serde_json::from_slice(&fs::read(path)?)?;
        c.verifier()?;
        Ok(c)
    }

    /// Replace the file in one step, so a crash cannot leave half a config behind.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
        }
        fs::rename(&tmp, path)
    }
}

pub fn default_path() -> PathBuf {
    platform::data_dir().join("agent.json")
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> io::Result<Vec<u8>> {
    let bad = || io::Error::new(io::ErrorKind::InvalidData, "damaged config");
    if s.is_empty() || s.len() % 2 != 0 || !s.is_ascii() {
        return Err(bad());
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| bad())).collect()
}
