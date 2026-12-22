//! Wire protocol shared by the receiver and controller.
//!
//! Each TCP connection carries exactly one channel (control, shell, screen or
//! transfer). It starts with an OPAQUE login, which proves knowledge of the
//! password in both directions without revealing it, and continues as a stream
//! of ChaCha20-Poly1305 records keyed from that login.

pub mod auth;
pub mod messages;
pub mod secure;

pub use messages::*;
pub use secure::{Record, SecureReader, SecureWriter};

pub const DEFAULT_PORT: u16 = 47600;
/// Shortest password the installer accepts: the receiver can be internet-facing.
pub const MIN_PASSWORD_LEN: usize = 12;
/// Payload size used for bulk file data.
pub const CHUNK: usize = 256 * 1024;
