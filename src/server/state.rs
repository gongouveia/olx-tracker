//! Application state and daemon management

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, oneshot};

use crate::Config;
use crate::secret::Secret;
use crate::server::queue::SendQueue;
use crate::server::sender::MessageSender;

/// Maximum consecutive errors before daemon stops (circuit breaker)
pub const MAX_DAEMON_ERRORS: u32 = 10;

/// Handle to a running daemon thread.
///
/// Note: We use a native thread with its own Tokio runtime because rusqlite's
/// Database is not Send/Sync. This allows async operations while keeping
/// the database connection thread-local.
pub struct DaemonHandle {
    pub stop_tx: oneshot::Sender<()>,
    pub handle: std::thread::JoinHandle<()>,
}

#[derive(Clone)]
pub struct AppState {
    pub db_path: String,
    pub config: Config,
    pub config_path: PathBuf,
    pub api_key: Option<Secret>,
    pub timeout: Duration,
    pub daemon: Arc<Mutex<Option<DaemonHandle>>>,
    /// Sends a draft to a seller when the user presses Send in the UI
    pub sender: Arc<dyn MessageSender>,
    /// Messages the user pressed Send on, sent one at a time under the shared spacing
    pub outbox: Arc<SendQueue>,
}
