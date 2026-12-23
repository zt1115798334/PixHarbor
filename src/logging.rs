//! Minimal file logging for diagnosing user-reported issues.
//!
//! - writes to `<app_data>/logs/pixharbor.log`, rotated at 5 MB to `.old`
//! - level comes from `RUST_LOG` (error|warn|info|debug|trace), default info
//! - token-shaped substrings are redacted before anything reaches disk
//!
//! Only `main` initializes the logger; library and test code calls `log!`
//! macros harmlessly without a subscriber installed.

use log::{LevelFilter, Log, Metadata, Record};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

const ROTATE_BYTES: u64 = 5 * 1024 * 1024;

struct FileLogger {
    path: PathBuf,
    level: LevelFilter,
    file: Mutex<Option<File>>,
}

impl Log for FileLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= self.level
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let mut slot = self.file.lock().unwrap_or_else(|e| e.into_inner());
        // Reopen lazily so the handle survives rotation and external truncation.
        if slot.is_none() {
            match OpenOptions::new().create(true).append(true).open(&self.path) {
                Ok(file) => *slot = Some(file),
                Err(_) => return,
            }
        }
        if let Some(file) = slot.as_mut() {
            let line = format!(
                "{} {:<5} [{}] {}\n",
                timestamp(),
                record.level().as_str(),
                record.module_path().unwrap_or("app"),
                redact(&record.args().to_string())
            );
            let _ = file.write_all(line.as_bytes());
            let _ = file.flush();
        }
    }

    fn flush(&self) {
        if let Ok(mut slot) = self.file.lock() {
            if let Some(file) = slot.as_mut() {
                let _ = file.flush();
            }
        }
    }
}

/// Local wall-clock timestamp; `GetLocalTime` avoids adding a chrono dep.
#[cfg(windows)]
fn timestamp() -> String {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut st) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond, st.wMilliseconds
    )
}

#[cfg(not(windows))]
fn timestamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("epoch+{secs}s")
}

/// Mask credentials that should never reach disk. Our own messages never
/// include tokens, but provider error bubbles embed server responses, so
/// this is belt-and-braces: known GitHub prefixes and 40-char hex strings.
fn redact(text: &str) -> String {
    const PREFIXES: [&str; 7] = [
        "github_pat_", "ghp_", "gho_", "ghu_", "ghs_", "ghr_", "gfo_",
    ];
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        if let Some(prefix) = PREFIXES.iter().find(|p| rest.starts_with(**p)) {
            let start = i + prefix.len();
            let mut end = start;
            while end < bytes.len()
                && end - start < 255
                && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_')
            {
                end += 1;
            }
            out.push_str(prefix);
            out.push_str("***");
            i = end;
            continue;
        }
        if i + 40 <= bytes.len() && bytes[i..i + 40].iter().all(|b| b.is_ascii_hexdigit()) {
            // Word boundaries avoid redacting inside unrelated identifiers.
            let boundary = |b: Option<&u8>| b.map_or(true, |b| !b.is_ascii_alphanumeric());
            if boundary(i.checked_sub(1).and_then(|p| bytes.get(p)))
                && boundary(bytes.get(i + 40))
            {
                out.push_str("****");
                i += 40;
                continue;
            }
        }
        let ch = rest.chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn rotate_if_needed(path: &PathBuf) {
    let Ok(metadata) = std::fs::metadata(path) else {
        return;
    };
    if metadata.len() <= ROTATE_BYTES {
        return;
    }
    let old = path.with_extension("log.old");
    let _ = std::fs::remove_file(&old);
    let _ = std::fs::rename(path, old);
}

/// Install the file logger. Safe to call once at startup from `main`.
pub fn init() {
    let dir = crate::config::app_data_dir().join("logs");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("pixharbor.log");
    rotate_if_needed(&path);

    let level = match std::env::var("RUST_LOG").ok().as_deref().map(str::trim) {
        Some("error") => LevelFilter::Error,
        Some("warn") => LevelFilter::Warn,
        Some("debug") => LevelFilter::Debug,
        Some("trace") => LevelFilter::Trace,
        _ => LevelFilter::Info,
    };
    let logger = Box::new(FileLogger {
        path,
        level,
        file: Mutex::new(None),
    });
    if log::set_boxed_logger(logger).is_ok() {
        log::set_max_level(level);
        log::info!("PixHarbor v{} 启动", env!("CARGO_PKG_VERSION"));
    }
}

#[cfg(test)]
mod tests {
    use super::redact;

    #[test]
    fn redaction_masks_github_tokens() {
        let line = "token ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZabcdef1234 in header";
        assert!(redact(line).contains("ghp_***"));
        assert!(!redact(line).contains("QRSTUVWXYZ"));
    }

    #[test]
    fn redaction_masks_40_char_hex() {
        let hex = "a".repeat(40);
        let line = format!("sha {hex} end");
        assert!(redact(&line).contains("sha **** end"), "{}", redact(&line));
    }

    #[test]
    fn redaction_keeps_normal_text() {
        assert_eq!(redact("上传失败：HTTP 404"), "上传失败：HTTP 404");
    }
}
