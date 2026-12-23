//! Business services: upload, download, sync and thumbnail generation.
//! Mirrors `gitnest/services.py`, including bounded pools and pause/resume/cancel.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use serde::{Deserialize, Serialize};

use crate::database::RepositoryInput;
use crate::image_cache::{cached_remote_image, save_remote_image, CacheEntry};
use crate::images::{
    safe_local_destination, safe_remote_path, scan_images, sha256_bytes, validate_image,
};
use crate::providers::base::{ProviderError, RemoteFile};
use crate::providers::create_provider;

pub type UploadOutcome = (String, String, String); // (path, state, message)
pub type DownloadOutcome = (String, String, String);

pub trait UploadObserver: Send + Sync {
    fn progress(&self, index: usize, total: usize, path: &str, state: &str, message: &str);
}

pub trait DownloadObserver: Send + Sync {
    fn progress(&self, path: &str, state: &str, message: &str, done: usize, total: usize);
}

pub trait ThumbObserver: Send + Sync {
    fn progress(&self, path: &str, entry: &CacheEntry);
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileSignature {
    pub size: u64,
    pub mtime_ns: u128,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CompareRow {
    pub path: String,
    pub status: String,
    pub action: String,
    pub local_size: Option<u64>,
    pub remote_size: Option<u64>,
    pub local_sha256: Option<String>,
    pub remote_sha256: Option<String>,
    pub error: Option<String>,
}

/// Thread-safe pause/resume/cancel checkpoints between individual files.
pub struct UploadControl {
    resume: Mutex<bool>,
    cancel: Mutex<bool>,
    signal: Condvar,
}

impl UploadControl {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            resume: Mutex::new(true),
            cancel: Mutex::new(false),
            signal: Condvar::new(),
        })
    }

    pub fn pause(&self) {
        *self.resume.lock().unwrap() = false;
    }

    pub fn resume(&self) {
        *self.resume.lock().unwrap() = true;
        self.signal.notify_all();
    }

    pub fn cancel(&self) {
        *self.cancel.lock().unwrap() = true;
        *self.resume.lock().unwrap() = true;
        self.signal.notify_all();
    }

    pub fn is_cancelled(&self) -> bool {
        *self.cancel.lock().unwrap()
    }

    pub fn is_paused(&self) -> bool {
        !*self.resume.lock().unwrap()
    }

    /// Block until resumed or cancelled. Returns false when cancelled.
    pub fn checkpoint(&self) -> bool {
        let mut resume = self.resume.lock().unwrap();
        while !*resume {
            if *self.cancel.lock().unwrap() {
                return false;
            }
            resume = self.signal.wait(resume).unwrap();
        }
        !*self.cancel.lock().unwrap()
    }
}

fn expand_user(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\")) {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest.replace('\\', "/"));
        }
    }
    path.to_path_buf()
}

/// Bounded parallel map with results preserved in input order.
fn parallel_map<T, R, F>(items: &[T], workers: usize, f: F) -> Vec<R>
where
    T: Sync,
    R: Send,
    F: Fn(usize, &T) -> R + Sync,
{
    let total = items.len();
    if total == 0 {
        return Vec::new();
    }
    let worker_count = workers.clamp(1, 8).min(total);
    let next = AtomicUsize::new(0);
    let slots: Mutex<Vec<Option<R>>> = Mutex::new((0..total).map(|_| None).collect());
    thread::scope(|scope| {
        for _ in 0..worker_count {
            let slots = &slots;
            let next = &next;
            let f = &f;
            scope.spawn(move || loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                if index >= total {
                    break;
                }
                let result = f(index, &items[index]);
                slots.lock().unwrap()[index] = Some(result);
            });
        }
    });
    slots
        .into_inner()
        .unwrap()
        .into_iter()
        .map(|slot| slot.expect("every slot must be filled"))
        .collect()
}

pub fn test_repository(repository: &RepositoryInput, token: &str) -> Result<(), String> {
    let mut provider = create_provider(repository, token).map_err(|e| e.message)?;
    provider.test_connection().map_err(|e| e.message)
}

pub fn remote_images(repository: &RepositoryInput, token: &str) -> Result<Vec<RemoteFile>, String> {
    let mut provider = create_provider(repository, token).map_err(|e| e.message)?;
    provider
        .list_images(&repository.base_path)
        .map_err(|e| e.message)
}

fn download_destination(
    target_root: &str,
    relative_path: &str,
    conflict: &str,
) -> Result<Option<PathBuf>, String> {
    if !matches!(conflict, "skip" | "rename" | "overwrite") {
        return Err("未知的下载冲突策略".to_string());
    }
    let destination = safe_local_destination(target_root, relative_path).map_err(|e| e.0)?;
    if !destination.exists() {
        return Ok(Some(destination));
    }
    match conflict {
        "skip" => Ok(None),
        "overwrite" => Ok(Some(destination)),
        _ => {
            let stem = destination
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            let suffix = destination
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| format!(".{}", s))
                .unwrap_or_default();
            for index in 1..100000 {
                let candidate = destination.with_file_name(format!("{}_{}{}", stem, index, suffix));
                if !candidate.exists() {
                    return Ok(Some(candidate));
                }
            }
            Err(format!("无法为同名文件生成新名称：{}", destination.display()))
        }
    }
}

pub fn download_one(
    repository: &RepositoryInput,
    token: &str,
    remote_path: &str,
    target_root: &str,
    conflict: &str,
) -> Result<Option<PathBuf>, String> {
    let base = repository.base_path.trim_matches('/');
    let rel = if !base.is_empty() && remote_path.starts_with(&format!("{}/", base)) {
        remote_path[base.len() + 1..].to_string()
    } else {
        remote_path.to_string()
    };
    let destination = match download_destination(target_root, &rel, conflict)? {
        Some(path) => path,
        None => return Ok(None),
    };
    let mut provider = create_provider(repository, token).map_err(|e| e.message)?;
    let (content, _) = provider.get_file(remote_path).map_err(|e| e.message)?;
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    // Write beside the destination and atomically replace it so a failed
    // transfer never leaves a truncated file under the final filename.
    let temporary = destination.with_file_name(format!(".{}.{}.part", destination.file_name().unwrap_or_default().to_string_lossy(), std::process::id()));
    let result = std::fs::write(&temporary, &content)
        .map_err(|e| e.to_string())
        .and_then(|_| std::fs::rename(&temporary, &destination).map_err(|e| e.to_string()));
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result?;
    Ok(Some(destination))
}

pub fn download_all(
    repository: &RepositoryInput,
    token: &str,
    target_root: &str,
    items: &[RemoteFile],
    conflict: &str,
    max_workers: usize,
    observer: Option<&dyn DownloadObserver>,
) -> Vec<DownloadOutcome> {
    if items.is_empty() {
        return Vec::new();
    }
    let total = items.len();
    let mut results: Vec<Option<DownloadOutcome>> = (0..total).map(|_| None).collect();
    let worker_count = max_workers.clamp(1, 8).min(total);
    let next = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel::<(usize, DownloadOutcome)>();

    thread::scope(|scope| {
        for _ in 0..worker_count {
            let tx = tx.clone();
            let next = &next;
            scope.spawn(move || loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                if index >= total {
                    break;
                }
                let item = &items[index];
                let outcome = match download_one(repository, token, &item.path, target_root, conflict) {
                    Ok(None) => (
                        item.path.clone(),
                        "skipped".to_string(),
                        "本地同名文件已存在，按策略跳过".to_string(),
                    ),
                    Ok(Some(destination)) => (
                        item.path.clone(),
                        "downloaded".to_string(),
                        destination.to_string_lossy().to_string(),
                    ),
                    Err(error) => (item.path.clone(), "failed".to_string(), error),
                };
                let _ = tx.send((index, outcome));
            });
        }
        drop(tx);
        let mut done = 0usize;
        for (index, outcome) in rx {
            let path = outcome.0.clone();
            let state = outcome.1.clone();
            let message = outcome.2.clone();
            results[index] = Some(outcome);
            done += 1;
            if let Some(observer) = observer {
                observer.progress(&path, &state, &message, done, total);
            }
        }
    });
    results.into_iter().map(|r| r.expect("every slot must be filled")).collect()
}

/// Git object sha1 (`blob <len>\\0` + content) — the exact value GitHub and
/// Gitee report as a file's blob sha, so remote/local content can be compared
/// without downloading anything.
fn git_blob_sha(content: &[u8]) -> String {
    use sha1::{Digest, Sha1};
    let mut hasher = Sha1::new();
    hasher.update(format!("blob {}\0", content.len()));
    hasher.update(content);
    hex::encode(hasher.finalize())
}

pub fn upload_paths(
    repository: &RepositoryInput,
    token: &str,
    paths: &[PathBuf],
    conflict: &str,
    commit_prefix: &str,
    remote_subpath: &str,
    relative_to: Option<&Path>,
    observer: Option<&dyn UploadObserver>,
    control: Option<&Arc<UploadControl>>,
    max_workers: usize,
    expected_files: Option<&HashMap<String, FileSignature>>,
) -> Result<Vec<UploadOutcome>, String> {
    if !matches!(conflict, "skip" | "overwrite" | "rename") {
        return Err("未知的上传冲突策略".to_string());
    }
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let worker_count = max_workers.clamp(1, 5);
    let base = repository.base_path.trim_matches('/');
    let subpath = remote_subpath.trim().replace('\\', "/");
    let subpath = subpath.trim_matches('/').to_string();
    let subpath = if subpath.is_empty() {
        String::new()
    } else {
        safe_remote_path(&subpath).map_err(|e| e.0)?
    };
    let remote_root = [base, subpath.as_str()]
        .iter()
        .filter(|part| !part.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("/");
    let root = relative_to.map(expand_user);
    let total = paths.len();
    let completed = AtomicUsize::new(0);

    Ok(parallel_map(paths, worker_count, |_, selected| {
        let file_path = expand_user(selected);
        let display_path = selected.to_string_lossy().to_string();
        let mut relative = display_path.clone();
        let notify = |current: usize, relative: &str, state: &str, message: &str| {
            if let Some(observer) = observer {
                observer.progress(current, total, relative, state, message);
            }
        };
        let finish = |state: &str, message: &str, relative: &str| -> UploadOutcome {
            let current = completed.fetch_add(1, Ordering::SeqCst) + 1;
            notify(current, relative, state, message);
            match state {
                "failed" => log::error!("上传失败 {}: {}", relative, message),
                "queued" => log::debug!("上传排队 {}: {}", relative, message),
                _ => log::info!("上传 {} {}: {}", relative, state, message),
            }
            (relative.to_string(), state.to_string(), message.to_string())
        };

        if let Some(control) = control {
            if !control.checkpoint() {
                return (
                    display_path,
                    "queued".to_string(),
                    "任务取消，等待下次继续".to_string(),
                );
            }
        }
        notify(completed.load(Ordering::SeqCst) + 1, &display_path, "uploading", "正在上传");

        let result = (|| -> Result<UploadOutcome, (String, String)> {
            if !file_path.is_file() {
                return Err(("文件不存在或不是普通文件".to_string(), "failed".to_string()));
            }
            relative = match &root {
                Some(root) => file_path
                    .strip_prefix(root)
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|_| file_path.file_name().unwrap_or_default().to_string_lossy().to_string()),
                None => file_path.file_name().unwrap_or_default().to_string_lossy().to_string(),
            };
            if let Some(expected) = expected_files.and_then(|map| map.get(&file_path.to_string_lossy().to_string())) {
                let metadata = std::fs::metadata(&file_path).map_err(|e| (e.to_string(), "failed".to_string()))?;
                let size = metadata.len();
                let mtime = metadata
                    .modified()
                    .map_or(0, |t| t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
                if size != expected.size || mtime != expected.mtime_ns {
                    return Err(("文件自加入上传队列后已发生变化，请重新选择文件再上传".to_string(), "failed".to_string()));
                }
            }
            let before = std::fs::metadata(&file_path).map_err(|e| (e.to_string(), "failed".to_string()))?;
            let content = std::fs::read(&file_path).map_err(|e| (e.to_string(), "failed".to_string()))?;
            let after = std::fs::metadata(&file_path).map_err(|e| (e.to_string(), "failed".to_string()))?;
            let stamp = |m: &std::fs::Metadata| -> (u64, u128) {
                (
                    m.len(),
                    m.modified()
                        .map_or(0, |t| t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())),
                )
            };
            if stamp(&before) != stamp(&after) {
                return Err(("上传期间本地文件发生变化，请重新选择文件再上传".to_string(), "failed".to_string()));
            }
            if let Err(error) = validate_image(&content, &relative) {
                return Err((error.0, "failed".to_string()));
            }
            let remote_path = if remote_root.is_empty() {
                safe_remote_path(&relative).map_err(|e| (e.0, "failed".to_string()))?
            } else {
                safe_remote_path(&format!("{}/{}", remote_root, relative)).map_err(|e| (e.0, "failed".to_string()))?
            };
            let mut provider = create_provider(repository, token).map_err(|e| (e.message, "failed".to_string()))?;

            for attempt in 0..4 {
                if let Some(control) = control {
                    if !control.checkpoint() {
                        return Ok(finish("queued", "任务取消，等待下次继续", &relative));
                    }
                }
                // SHA-only check: avoids downloading the full raw body of
                // large (>1 MB) files just to learn whether they exist.
                let remote_sha = match provider.get_file_sha(&remote_path) {
                    Ok(sha) => Some((true, sha)),
                    Err(ProviderError { status_code: Some(404), .. }) => Some((false, None)),
                    Err(error) => return Err((error.message, "failed".to_string())),
                };
                let (exists, existing_sha) = remote_sha.unwrap();
                if exists && conflict == "skip" {
                    let message = if existing_sha.as_deref() == Some(git_blob_sha(&content).as_str()) {
                        "远程已存在（内容相同），按策略跳过"
                    } else {
                        "远程已存在（内容不同，已保留远程版本）；如需替换请改用覆盖策略"
                    };
                    return Ok(finish("skipped", message, &relative));
                }

                let mut target_path = remote_path.clone();
                let mut target_sha = None;
                if exists && conflict == "overwrite" {
                    target_sha = existing_sha.as_deref();
                }
                if exists && conflict == "rename" {
                    let path = Path::new(&relative);
                    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                    let extension = path.extension().and_then(|s| s.to_str()).unwrap_or("");
                    let candidate = if extension.is_empty() {
                        format!("{}_{}", stem, &sha256_bytes(&content)[..8])
                    } else {
                        format!("{}_{}.{}", stem, &sha256_bytes(&content)[..8], extension)
                    };
                    let renamed = match path.parent() {
                        Some(parent) if !parent.as_os_str().is_empty() => parent.join(&candidate).to_string_lossy().replace('\\', "/"),
                        _ => candidate,
                    };
                    target_path = if remote_root.is_empty() {
                        safe_remote_path(&renamed).map_err(|e| (e.0, "failed".to_string()))?
                    } else {
                        safe_remote_path(&format!("{}/{}", remote_root, renamed)).map_err(|e| (e.0, "failed".to_string()))?
                    };
                    match provider.get_file_sha(&target_path) {
                        Ok(_) => {
                            let message = format!("重命名目标已存在：{}", target_path);
                            return Ok(finish("skipped", &message, &relative));
                        }
                        Err(ProviderError { status_code: Some(404), .. }) => {}
                        Err(error) => return Err((error.message, "failed".to_string())),
                    }
                }

                match provider.put_file(&target_path, &content, &format!("{}: {}", commit_prefix, relative), target_sha) {
                    Ok(_) => {
                        let message = format!("已提交到 {}", target_path);
                        return Ok(finish("uploaded", &message, &relative));
                    }
                    Err(ProviderError { status_code: Some(409), .. }) if attempt < 3 => {
                        thread::sleep(std::time::Duration::from_millis(250 * (attempt as u64 + 1)));
                        continue;
                    }
                    Err(error) => return Err((error.message, "failed".to_string())),
                }
            }
            Err(("远程分支持续发生提交冲突，请稍后重试".to_string(), "failed".to_string()))
        })();

        match result {
            Ok(outcome) => outcome,
            Err((message, state)) => finish(&state, &message, &relative),
        }
    }))
}

/// Upload many files as a single commit via the Git Data API
/// (blob -> tree -> commit -> ref update). Blob creation runs in parallel;
/// conflict handling mirrors `upload_paths`: skip/rename check the remote SHA
/// first, overwrite replaces the path in the tree directly. If the branch ref
/// moved concurrently, the tree/commit/ref chain retries from a fresh head —
/// already-created blobs are reused.
#[allow(clippy::too_many_arguments)]
pub fn upload_paths_batch(
    repository: &RepositoryInput,
    token: &str,
    paths: &[PathBuf],
    conflict: &str,
    commit_prefix: &str,
    remote_subpath: &str,
    relative_to: Option<&Path>,
    observer: Option<&dyn UploadObserver>,
    control: Option<&Arc<UploadControl>>,
    max_workers: usize,
    expected_files: Option<&HashMap<String, FileSignature>>,
) -> Result<Vec<UploadOutcome>, String> {
    if !matches!(conflict, "skip" | "overwrite" | "rename") {
        return Err("未知的上传冲突策略".to_string());
    }
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let worker_count = max_workers.clamp(1, 5);
    let base = repository.base_path.trim_matches('/');
    let subpath = remote_subpath.trim().replace('\\', "/");
    let subpath = subpath.trim_matches('/').to_string();
    let subpath = if subpath.is_empty() {
        String::new()
    } else {
        safe_remote_path(&subpath).map_err(|e| e.0)?
    };
    let remote_root = [base, subpath.as_str()]
        .iter()
        .filter(|part| !part.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("/");
    let root = relative_to.map(expand_user);
    let total = paths.len();

    enum BatchItem {
        /// Blob created; waits for the tree/commit/ref chain.
        Pending {
            relative: String,
            target_path: String,
            blob_sha: String,
        },
        /// Skipped or failed — already reported to the observer.
        Terminal(UploadOutcome),
    }

    // ----- Phase 1: validate files, resolve conflicts, create blobs -----
    let items: Vec<BatchItem> = parallel_map(paths, worker_count, |_, selected| {
        let file_path = expand_user(selected);
        let display_path = selected.to_string_lossy().to_string();
        let mut relative = display_path.clone();
        let notify = |state: &str, message: &str, relative: &str| {
            if let Some(observer) = observer {
                observer.progress(total, total, relative, state, message);
            }
        };
        let finish = |state: &str, message: &str, relative: &str| -> UploadOutcome {
            notify(state, message, relative);
            match state {
                "failed" => log::error!("上传失败 {}: {}", relative, message),
                _ => log::info!("上传 {} {}: {}", relative, state, message),
            }
            (relative.to_string(), state.to_string(), message.to_string())
        };

        let result = (|| -> Result<(String, String, String), (String, String)> {
            relative = match &root {
                Some(root) => file_path
                    .strip_prefix(root)
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|_| {
                        file_path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_string()
                    }),
                None => file_path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string(),
            };
            if let Some(control) = control {
                if !control.checkpoint() {
                    return Err(("任务取消，等待下次继续".to_string(), "queued".to_string()));
                }
            }
            if let Some(expected) = expected_files
                .and_then(|map| map.get(&file_path.to_string_lossy().to_string()))
            {
                let metadata =
                    std::fs::metadata(&file_path).map_err(|e| (e.to_string(), "failed".to_string()))?;
                let mtime = metadata.modified().map_or(0, |t| {
                    t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())
                });
                if metadata.len() != expected.size || mtime != expected.mtime_ns {
                    return Err((
                        "文件自加入上传队列后已发生变化，请重新选择文件再上传".to_string(),
                        "failed".to_string(),
                    ));
                }
            }
            let content = std::fs::read(&file_path).map_err(|e| (e.to_string(), "failed".to_string()))?;
            if let Err(error) = validate_image(&content, &relative) {
                return Err((error.0, "failed".to_string()));
            }
            let remote_path = if remote_root.is_empty() {
                safe_remote_path(&relative).map_err(|e| (e.0, "failed".to_string()))?
            } else {
                safe_remote_path(&format!("{}/{}", remote_root, relative))
                    .map_err(|e| (e.0, "failed".to_string()))?
            };
            let mut provider =
                create_provider(repository, token).map_err(|e| (e.message, "failed".to_string()))?;
            let remote_sha = match provider.get_file_sha(&remote_path) {
                Ok(sha) => sha,
                Err(ProviderError { status_code: Some(404), .. }) => None,
                Err(error) => return Err((error.message, "failed".to_string())),
            };
            if conflict == "skip" && remote_sha.is_some() {
                let message = if remote_sha.as_deref() == Some(git_blob_sha(&content).as_str()) {
                    "远程已存在（内容相同），按策略跳过"
                } else {
                    "远程已存在（内容不同，已保留远程版本）；如需替换请改用覆盖策略"
                };
                return Err((message.to_string(), "skipped".to_string()));
            }
            let mut target_path = remote_path.clone();
            if conflict == "rename" && remote_sha.is_some() {
                let path = Path::new(&relative);
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                let extension = path.extension().and_then(|s| s.to_str()).unwrap_or("");
                let candidate = if extension.is_empty() {
                    format!("{}_{}", stem, &sha256_bytes(&content)[..8])
                } else {
                    format!("{}_{}.{}", stem, &sha256_bytes(&content)[..8], extension)
                };
                let renamed = match path.parent() {
                    Some(parent) if !parent.as_os_str().is_empty() => {
                        parent.join(&candidate).to_string_lossy().replace('\\', "/")
                    }
                    _ => candidate,
                };
                target_path = if remote_root.is_empty() {
                    safe_remote_path(&renamed).map_err(|e| (e.0, "failed".to_string()))?
                } else {
                    safe_remote_path(&format!("{}/{}", remote_root, renamed))
                        .map_err(|e| (e.0, "failed".to_string()))?
                };
                match provider.get_file_sha(&target_path) {
                    Ok(_) => {
                        return Err((
                            format!("重命名目标已存在：{}", target_path),
                            "skipped".to_string(),
                        ))
                    }
                    Err(ProviderError { status_code: Some(404), .. }) => {}
                    Err(error) => return Err((error.message, "failed".to_string())),
                }
            }
            notify("uploading", "正在创建 Blob（合并提交）", &relative);
            let blob_sha = provider
                .create_blob(&content)
                .map_err(|e| (e.message, "failed".to_string()))?;
            Ok((relative.clone(), target_path, blob_sha))
        })();

        match result {
            Ok((relative, target_path, blob_sha)) => {
                BatchItem::Pending { relative, target_path, blob_sha }
            }
            Err((message, state)) => BatchItem::Terminal(finish(&state, &message, &relative)),
        }
    });

    let mut outcomes: Vec<UploadOutcome> = Vec::new();
    let mut pending: Vec<(String, String, String)> = Vec::new(); // (relative, path, blob)
    for item in items {
        match item {
            BatchItem::Pending { relative, target_path, blob_sha } => {
                pending.push((relative, target_path, blob_sha))
            }
            BatchItem::Terminal(outcome) => outcomes.push(outcome),
        }
    }

    // ----- Phase 2: tree -> commit -> ref (retry on concurrent ref moves) -----
    if !pending.is_empty() {
        let checkpoint_ok = control.map_or(true, |control| control.checkpoint());
        if !checkpoint_ok {
            for (relative, _, _) in &pending {
                let outcome = ("任务取消，等待下次继续".to_string(), "queued".to_string());
                let current = total;
                if let Some(observer) = observer {
                    observer.progress(current, total, relative, &outcome.1, &outcome.0);
                }
                log::debug!("上传排队 {}: {}", relative, outcome.0);
                outcomes.push((relative.clone(), outcome.1, outcome.0));
            }
            return Ok(outcomes);
        }
        let mut provider = create_provider(repository, token)
            .map_err(|e| e.message)?;
        let branch = repository.branch.trim().to_string();
        let message = format!("{}: {} 张图片（合并提交）", commit_prefix, pending.len());
        let mut committed = false;
        let mut last_error = String::from("远程分支持续发生提交冲突，请稍后重试");
        for attempt in 0..3 {
            if attempt > 0 {
                std::thread::sleep(std::time::Duration::from_millis(400 * attempt));
            }
            let chain = (|| -> Result<String, ProviderError> {
                let (_, base_tree) = provider.get_branch_head(&branch)?;
                let entries: Vec<(String, String)> = pending
                    .iter()
                    .map(|(_, path, blob)| (path.clone(), blob.clone()))
                    .collect();
                let tree = provider.create_tree(&base_tree, &entries)?;
                let parent = provider
                    .get_branch_head(&branch)
                    .map(|(commit, _)| commit)?; // fresh parent right before commit
                let commit = provider.create_commit(&tree, &parent, &message)?;
                provider.update_ref(&branch, &commit)?;
                Ok(commit)
            })();
            match chain {
                Ok(commit) => {
                    log::info!("合并提交成功：{}（{} 张图片）", commit, pending.len());
                    committed = true;
                    break;
                }
                Err(ProviderError { status_code: Some(status), message: error })
                    if status == 409 || status == 422 =>
                {
                    log::warn!("分支引用并发冲突（HTTP {}），第 {} 次重试", status, attempt + 1);
                    last_error = error;
                }
                Err(error) => {
                    last_error = error.message;
                    break;
                }
            }
        }

        let summary = if committed {
            format!("已合并提交 {} 张图片（1 个 commit）", pending.len())
        } else {
            last_error
        };
        for (relative, _, _) in &pending {
            let state = if committed { "uploaded" } else { "failed" };
            if let Some(observer) = observer {
                observer.progress(total, total, relative, state, &summary);
            }
            if committed {
                log::info!("上传 {} {}: {}", relative, state, summary);
            } else {
                log::error!("上传失败 {}: {}", relative, summary);
            }
            outcomes.push((relative.clone(), state.to_string(), summary.clone()));
        }
    }

    Ok(outcomes)
}

pub fn upload_folder(
    repository: &RepositoryInput,
    token: &str,
    local_root: &str,
    conflict: &str,
    commit_prefix: &str,
    remote_subpath: &str,
    observer: Option<&dyn UploadObserver>,
    max_workers: usize,
) -> Result<Vec<UploadOutcome>, String> {
    let root = expand_user(Path::new(local_root));
    let files = scan_images(&root).map_err(|e| e.0)?;
    if files.is_empty() {
        return Err("所选目录中没有找到支持的图片".to_string());
    }
    upload_paths(
        repository, token, &files, conflict, commit_prefix, remote_subpath, Some(&root),
        observer, None, max_workers, None,
    )
}

pub fn cache_remote_thumbnails(
    repository: &RepositoryInput,
    token: &str,
    items: &[RemoteFile],
    cache_root: &Path,
    observer: Option<&dyn ThumbObserver>,
    max_workers: usize,
) -> HashMap<String, CacheEntry> {
    let results = parallel_map(items, max_workers, |_, item| {
        if let Some((original, thumbnail)) = cached_remote_image(&item.path, cache_root) {
            let entry = CacheEntry {
                original: Some(original.to_string_lossy().to_string()),
                thumbnail: Some(thumbnail.to_string_lossy().to_string()),
                error: None,
            };
            if let Some(observer) = observer {
                observer.progress(&item.path, &entry);
            }
            return (item.path.clone(), entry);
        }
        let entry = (|| -> CacheEntry {
            let mut provider = match create_provider(repository, token) {
                Ok(provider) => provider,
                Err(error) => {
                    return CacheEntry {
                        original: None,
                        thumbnail: None,
                        error: Some(error.message),
                    }
                }
            };
            match provider.get_file(&item.path) {
                Ok((content, _)) => match save_remote_image(&content, &item.path, cache_root) {
                    Ok((original, thumbnail)) => CacheEntry {
                        original: Some(original.to_string_lossy().to_string()),
                        thumbnail: Some(thumbnail.to_string_lossy().to_string()),
                        error: None,
                    },
                    Err(error) => CacheEntry {
                        original: None,
                        thumbnail: None,
                        error: Some(error),
                    },
                },
                Err(error) => CacheEntry {
                    original: None,
                    thumbnail: None,
                    error: Some(error.message),
                },
            }
        })();
        if let Some(observer) = observer {
            observer.progress(&item.path, &entry);
        }
        (item.path.clone(), entry)
    });
    results.into_iter().collect()
}

pub fn compare_folders(
    repository: &RepositoryInput,
    token: &str,
    local_root: &str,
    remote_items: &[RemoteFile],
) -> Result<Vec<CompareRow>, String> {
    let root = expand_user(Path::new(local_root));
    let local_files = scan_images(&root).map_err(|e| e.0)?;
    let base = repository.base_path.trim_matches('/');
    let mut local_map: HashMap<String, PathBuf> = HashMap::new();
    for path in local_files {
        let relative = path
            .strip_prefix(&root)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| path.to_string_lossy().to_string());
        local_map.insert(relative, path);
    }
    let mut remote_map: HashMap<String, &RemoteFile> = HashMap::new();
    for item in remote_items {
        let relative = if !base.is_empty() && item.path.starts_with(&format!("{}/", base)) {
            item.path[base.len() + 1..].to_string()
        } else {
            item.path.clone()
        };
        remote_map.insert(relative, item);
    }

    let mut keys: Vec<String> = local_map.keys().chain(remote_map.keys()).cloned().collect();
    keys.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
    keys.dedup();

    let mut provider = create_provider(repository, token).map_err(|e| e.message)?;
    let mut rows = Vec::new();
    for relative in keys {
        let local_path = local_map.get(&relative);
        let remote_item = remote_map.get(&relative);
        match (local_path, remote_item) {
            (Some(local_path), None) => {
                let content = std::fs::read(local_path).map_err(|e| e.to_string())?;
                rows.push(CompareRow {
                    path: relative,
                    status: "local_only".to_string(),
                    action: "upload".to_string(),
                    local_size: Some(content.len() as u64),
                    remote_size: None,
                    local_sha256: Some(sha256_bytes(&content)),
                    remote_sha256: None,
                    error: None,
                });
            }
            (None, Some(remote_item)) => {
                rows.push(CompareRow {
                    path: relative,
                    status: "remote_only".to_string(),
                    action: "download".to_string(),
                    local_size: None,
                    remote_size: Some(remote_item.size),
                    local_sha256: None,
                    remote_sha256: None,
                    error: None,
                });
            }
            (Some(local_path), Some(remote_item)) => {
                match (std::fs::read(local_path), provider.get_file(&remote_item.path)) {
                    (Ok(local_content), Ok((remote_content, _))) => {
                        let local_hash = sha256_bytes(&local_content);
                        let remote_hash = sha256_bytes(&remote_content);
                        let same = local_hash == remote_hash;
                        rows.push(CompareRow {
                            path: relative,
                            status: if same { "same" } else { "different" }.to_string(),
                            action: if same { "none" } else { "conflict" }.to_string(),
                            local_size: Some(local_content.len() as u64),
                            remote_size: Some(remote_content.len() as u64),
                            local_sha256: Some(local_hash),
                            remote_sha256: Some(remote_hash),
                            error: None,
                        });
                    }
                    (local_result, remote_result) => {
                        let error = remote_result
                            .err()
                            .map(|e| e.message)
                            .or_else(|| local_result.err().map(|e| e.to_string()))
                            .unwrap_or_else(|| "未知错误".to_string());
                        rows.push(CompareRow {
                            path: relative,
                            status: "error".to_string(),
                            action: "retry".to_string(),
                            local_size: std::fs::metadata(local_path).ok().map(|m| m.len()),
                            remote_size: Some(remote_item.size),
                            local_sha256: None,
                            remote_sha256: None,
                            error: Some(error),
                        });
                    }
                }
            }
            (None, None) => {}
        }
    }
    Ok(rows)
}

/// Helper used by the UI to deduplicate selected paths.
pub fn unique_paths(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for path in paths {
        let resolved = expand_user(path);
        if resolved.is_file() && seen.insert(resolved.clone()) {
            result.push(resolved);
        }
    }
    result
}
