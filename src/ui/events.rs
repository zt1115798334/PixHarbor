//! Application-wide events and the background-thread sink that delivers them
//! to the UI event pump. Split out of `ui/app.rs` for clarity.

use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use serde_json::Value;

use crate::image_cache::CacheEntry;
use crate::providers::base::RemoteFile;
use crate::services::{DownloadObserver, UploadObserver, UploadOutcome};

#[derive(Debug)]
pub enum AppEvent {
    Status(String),
    RepoRefresh,
    UploadProgress {
        index: usize,
        total: usize,
        path: String,
        state: String,
        message: String,
    },
    UploadFinished {
        task_id: i64,
        payload: Value,
        results: Vec<UploadOutcome>,
        summary: String,
        status: String,
    },
    SingleRetry {
        path: String,
        state: String,
        message: String,
    },
    RemoteList {
        items: Vec<RemoteFile>,
    },
    Thumb {
        path: String,
        entry: CacheEntry,
    },
    RemoteDone {
        count: usize,
        failed: usize,
    },
    Download {
        path: String,
        state: String,
        message: String,
        done: usize,
        total: usize,
    },
    DownloadDone {
        summary: String,
    },
    PreviewReady {
        name: String,
        path: PathBuf,
    },
    PreviewFailed {
        message: String,
    },
    SyncPreview {
        rows: Vec<crate::services::CompareRow>,
        text: String,
        status: String,
    },
    /// Progress text while an account-login flow runs (device code shown, etc.)
    AccountLoginStep(String),
    /// GitHub device flow: show this one-time code and verification URL.
    AccountDeviceCode {
        user_code: String,
        verification_uri: String,
    },
    AccountLoginSuccess {
        platform: String,
        login: String,
    },
    AccountLoginFailed(String),
    LocalThumb {
        generation: u64,
        path: PathBuf,
        thumbnail: Option<PathBuf>,
        error: Option<String>,
    },
    LocalBatchDone {
        generation: u64,
        shown: usize,
    },
    /// A newer GitHub Release exists; `None` means the check failed silently.
    UpdateAvailable(Option<String>),
    Busy(bool),
    RefreshTasks,
}

/// Shared event sink used by background service threads.
#[derive(Clone)]
pub struct EventSink(pub Arc<Mutex<Sender<AppEvent>>>);

impl EventSink {
    pub fn new(sender: Sender<AppEvent>) -> Self {
        Self(Arc::new(Mutex::new(sender)))
    }

    pub fn send(&self, event: AppEvent) {
        let _ = self.0.lock().unwrap().send(event);
    }
}

impl UploadObserver for EventSink {
    fn progress(&self, index: usize, total: usize, path: &str, state: &str, message: &str) {
        self.send(AppEvent::UploadProgress {
            index,
            total,
            path: path.to_string(),
            state: state.to_string(),
            message: message.to_string(),
        });
    }
}

impl DownloadObserver for EventSink {
    fn progress(&self, path: &str, state: &str, message: &str, done: usize, total: usize) {
        self.send(AppEvent::Download {
            path: path.to_string(),
            state: state.to_string(),
            message: message.to_string(),
            done,
            total,
        });
    }
}

impl crate::services::ThumbObserver for EventSink {
    fn progress(&self, path: &str, entry: &CacheEntry) {
        self.send(AppEvent::Thumb {
            path: path.to_string(),
            entry: entry.clone(),
        });
    }
}

