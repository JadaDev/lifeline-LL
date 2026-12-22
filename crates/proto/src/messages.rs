use serde::{Deserialize, Serialize};
use serde_json::Value;

/// First record from the receiver on every connection.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Welcome {
    pub hostname: String,
    pub os: String,
    /// "windows" or "linux".
    pub platform: String,
    pub version: String,
    /// Running as SYSTEM or root. False only for a foreground test run.
    pub privileged: bool,
}

/// First record from the client: what this connection is for.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "channel", rename_all = "snake_case")]
pub enum Open {
    Control,
    Shell { shell: String, cols: u16, rows: u16 },
    /// `session` is a Windows session id. None follows the physical console.
    Screen { session: Option<u32>, quality: Quality },
    Transfer,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    Fast,
    Balanced,
    Sharp,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    Ping,
    Overview,
    /// Check every link between the network and a sign-in (RDP or SSH).
    AccessCheck,
    /// Fix whatever AccessCheck finds broken.
    AccessRepair,
    Users,
    SetPassword { user: String, password: String },
    EnableUser { user: String, enabled: bool },
    UnlockUser { user: String },
    CreateAdmin { user: String, password: String },
    Services,
    ServiceAction { name: String, action: ServiceVerb },
    Processes,
    KillProcess { pid: u32 },
    Sessions,
    SignOutSession { id: u32 },
    Power { action: PowerVerb },
    Audit { limit: usize },
    Roots,
    ListDir { path: String },
    /// Every file below `path`, for downloading a folder.
    Walk { path: String },
    MakeDir { path: String },
    Rename { from: String, to: String },
    Delete { path: String },
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ServiceVerb {
    Start,
    Stop,
    Restart,
    Enable,
    Disable,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PowerVerb {
    Restart,
    Shutdown,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Reply {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub data: Value,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    Ok,
    Warn,
    Broken,
}

/// One link in the chain between the network and a sign-in.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Check {
    pub id: String,
    pub title: String,
    pub health: Health,
    pub detail: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AccessReport {
    /// "RDP" or "SSH".
    pub kind: String,
    pub port: u16,
    pub checks: Vec<Check>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RepairStep {
    pub title: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RepairReport {
    pub steps: Vec<RepairStep>,
    pub after: AccessReport,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct User {
    pub name: String,
    pub full_name: String,
    pub enabled: bool,
    pub locked: bool,
    pub admin: bool,
    /// May sign in over RDP or SSH.
    pub remote: bool,
    /// Unix seconds; 0 when unknown.
    pub last_logon: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Service {
    pub name: String,
    pub title: String,
    /// "running", "stopped" or "pending".
    pub state: String,
    /// "auto", "manual", "disabled" or "other".
    pub start: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Process {
    pub pid: u32,
    pub name: String,
    pub path: String,
    pub user: String,
    pub cpu: f32,
    pub memory: u64,
    pub started: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Session {
    pub id: u32,
    pub user: String,
    /// "active", "connected", "disconnected" or "other".
    pub state: String,
    pub console: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Disk {
    pub name: String,
    pub mount: String,
    pub total: u64,
    pub free: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Overview {
    pub cpu: f32,
    pub cores: usize,
    pub cpu_name: String,
    pub memory_total: u64,
    pub memory_used: u64,
    pub uptime: u64,
    pub disks: Vec<Disk>,
    pub addresses: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub dir: bool,
    pub link: bool,
    pub hidden: bool,
    pub size: u64,
    /// Unix seconds; 0 when unknown.
    pub modified: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Listing {
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<Entry>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct WalkFile {
    pub path: String,
    /// Path components below the folder that was walked.
    pub relative: Vec<String>,
    pub size: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct WalkReport {
    pub files: Vec<WalkFile>,
    /// Folders that could not be read.
    pub skipped: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AuditEntry {
    pub time: u64,
    pub peer: String,
    pub event: String,
    pub ok: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum TransferRequest {
    Get { path: String },
    Put { path: String, size: u64, overwrite: bool },
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum TransferReply {
    /// Get: `size` bytes of data records follow. Put: send the data now.
    Ready { size: u64 },
    Done,
    Error { message: String },
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ShellMessage {
    Resize { cols: u16, rows: u16 },
    Exit { code: u32 },
    Error { message: String },
}

/// Controller to agent, on a screen channel.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ScreenInput {
    Ack { seq: u32 },
    Quality { quality: Quality },
    /// Position as a 0..=65535 fraction of the remote desktop.
    Move { x: u16, y: u16 },
    /// 0 left, 1 middle, 2 right.
    Button { button: u8, down: bool },
    Wheel { dx: i32, dy: i32 },
    /// Set 1 scan code.
    Key { scan: u16, ext: bool, down: bool },
    Text { text: String },
    ReleaseKeys,
    /// Ctrl+Alt+Del, which Windows does not accept as ordinary input.
    SecureAttention,
}

/// Agent to controller, on a screen channel. Frames travel as data records.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ScreenEvent {
    Size { width: u32, height: u32 },
    Error { message: String },
}
