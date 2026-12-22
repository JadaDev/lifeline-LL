//! Append-only record of sign-ins and every change made through the receiver.

use lifeline_proto::AuditEntry;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const ROTATE_AT: u64 = 2 * 1024 * 1024;

pub struct Audit {
    path: PathBuf,
    lock: Mutex<()>,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Audit {
    pub fn new(path: PathBuf) -> Self {
        Self { path, lock: Mutex::new(()) }
    }

    pub fn log(&self, peer: &str, event: impl Into<String>, ok: bool) {
        let entry = AuditEntry { time: now(), peer: peer.into(), event: event.into(), ok };
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        if fs::metadata(&self.path).is_ok_and(|m| m.len() > ROTATE_AT) {
            let _ = fs::rename(&self.path, self.path.with_extension("old.log"));
        }
        // A full disk must never stop a rescue, so logging failures are ignored.
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&self.path) {
            let _ = writeln!(f, "{}", serde_json::to_string(&entry).unwrap_or_default());
        }
    }

    /// Newest first.
    pub fn recent(&self, limit: usize) -> Vec<AuditEntry> {
        let text = fs::read_to_string(&self.path).unwrap_or_default();
        text.lines().rev().filter_map(|l| serde_json::from_str(l).ok()).take(limit.min(2000)).collect()
    }
}
