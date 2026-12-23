//! Global configuration constants and platform directories.
//!
//! Mirrors `gitnest/config.py` from the original project.

use std::path::PathBuf;

use dirs::{cache_dir, data_dir};

pub const APP_NAME: &str = "PixHarbor";
pub const KEYRING_SERVICE: &str = "PixHarbor";

/// GitHub / Gitee Contents APIs accept blobs up to 100 MB.
pub const MAX_IMAGE_BYTES: usize = 100 * 1024 * 1024;

pub const IMAGE_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "webp", "bmp", "tif", "tiff", "avif",
];

pub fn app_data_dir() -> PathBuf {
    let path = data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(APP_NAME);
    let _ = std::fs::create_dir_all(&path);
    path
}

pub fn app_cache_dir() -> PathBuf {
    let path = cache_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(APP_NAME);
    let _ = std::fs::create_dir_all(&path);
    path
}

pub fn db_path() -> PathBuf {
    app_data_dir().join("pixharbor.sqlite3")
}
