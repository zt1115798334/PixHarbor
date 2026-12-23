//! Main application state, navigation, event pump and shared helpers.
//! Mirrors the `GitNestApp` class in `gitnest/app.py`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

use egui::Context;
use serde_json::Value;

use crate::database::{
    self, LogRow, Repository, RepositoryInput, UploadTaskRow,
};
use crate::image_cache::CacheEntry;
use crate::providers::base::RemoteFile;
use crate::security;
use crate::services::{
    DownloadObserver, UploadControl, UploadOutcome, UploadObserver,
};
use crate::theme as T;
use crate::theme::Icon;

pub struct QueueRow {
    pub path: String,
    pub state: String,
    pub message: String,
}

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

#[derive(Clone, Debug, Default)]
pub struct RepoForm {
    pub platform: String,
    pub owner: String,
    pub repo: String,
    pub branch: String,
    pub base_path: String,
    pub name: String,
    pub token: String,
    pub token_revealed: bool,
    pub message: String,
    pub editing_id: Option<i64>,
}

pub struct ImageNestApp {
    pub nav_index: usize,
    pub workspace_section: String,
    pub repos: Vec<Repository>,
    pub repo_value: String,
    pub form: RepoForm,
    pub confirm_delete_repo: Option<Repository>,
    // 账号登录 state
    pub account_platform: String,
    pub gh_client_id: String,
    pub gh_device_user_code: String,
    pub gh_device_verification_uri: String,
    pub gh_polling: bool,
    pub gitee_username: String,
    pub gitee_password: String,
    pub gitee_password_revealed: bool,
    pub gitee_client_id: String,
    pub gitee_client_secret: String,
    pub account_status: String,
    pub account_status_failed: bool,

    pub local_files: Vec<PathBuf>,
    pub local_mode: String,
    pub local_root: Option<PathBuf>,
    pub local_folder: String,
    pub local_summary: String,
    pub local_thumbnails: HashMap<String, PathBuf>,
    pub local_textures: HashMap<String, egui::TextureHandle>,
    pub local_states: HashMap<String, (String, String)>,
    pub local_generation: u64,
    pub local_preview_next: usize,
    pub local_page_size: usize,

    pub conflict: String,
    pub commit_message: String,
    pub upload_workers: String,
    pub remote_subpath: String,
    pub proxy_url: String,
    pub confirm_overwrite: bool,
    pub upload_progress: f32,
    pub upload_progress_visible: bool,
    pub upload_details: String,
    pub upload_queue_rows: Vec<QueueRow>,
    pub queue_expanded: bool,
    pub active_task_id: Option<i64>,
    pub active_task_payload: Option<Value>,
    pub active_control: Option<Arc<UploadControl>>,
    pub selected_saved_task_id: Option<i64>,
    pub tasks: Vec<UploadTaskRow>,

    pub remote_items: Vec<RemoteFile>,
    pub remote_cache: HashMap<String, CacheEntry>,
    pub remote_textures: HashMap<String, egui::TextureHandle>,
    pub remote_card_states: HashMap<String, String>,
    pub remote_search: String,
    pub remote_type: String,
    pub remote_sort: String,
    pub remote_count: String,
    pub remote_loading: bool,
    pub remote_loading_text: String,
    pub remote_shown: usize,
    pub remote_gallery_loaded: bool,
    pub download_folder: String,
    pub download_conflict: String,
    pub download_workers: String,
    pub confirm_download_overwrite: bool,
    pub download_progress_visible: bool,
    pub download_text: String,
    pub download_bar: f32,

    pub sync_rows: Vec<crate::services::CompareRow>,
    pub sync_selected: HashSet<String>,
    pub sync_summary: String,
    pub sync_preview_text: String,

    pub status: String,
    pub logs: Vec<LogRow>,
    pub preview_dialog: Option<(String, egui::TextureHandle)>,
    pub busy: bool,

    pub event_tx: EventSink,
    event_rx: Receiver<AppEvent>,
}

impl ImageNestApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        T::install_fonts(&cc.egui_ctx);
        T::configure(&cc.egui_ctx);
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = Self {
            nav_index: 0,
            workspace_section: "local".to_string(),
            repos: Vec::new(),
            repo_value: String::new(),
            form: RepoForm {
                platform: "github".to_string(),
                base_path: "images".to_string(),
                token_revealed: false,
                ..Default::default()
            },
            confirm_delete_repo: None,
            account_platform: "github".to_string(),
            gh_client_id: String::new(),
            gh_device_user_code: String::new(),
            gh_device_verification_uri: String::new(),
            gh_polling: false,
            gitee_username: String::new(),
            gitee_password: String::new(),
            gitee_password_revealed: false,
            gitee_client_id: String::new(),
            gitee_client_secret: String::new(),
            account_status: String::new(),
            account_status_failed: false,
            local_files: Vec::new(),
            local_mode: "files".to_string(),
            local_root: None,
            local_folder: String::new(),
            local_summary: "尚未选择图片".to_string(),
            local_thumbnails: HashMap::new(),
            local_textures: HashMap::new(),
            local_states: HashMap::new(),
            local_generation: 0,
            local_preview_next: 0,
            local_page_size: 100,
            conflict: "skip".to_string(),
            commit_message: "GitNest image upload".to_string(),
            upload_workers: "3".to_string(),
            remote_subpath: String::new(),
            proxy_url: String::new(),
            confirm_overwrite: false,
            upload_progress: 0.0,
            upload_progress_visible: false,
            upload_details: String::new(),
            upload_queue_rows: Vec::new(),
            queue_expanded: true,
            active_task_id: None,
            active_task_payload: None,
            active_control: None,
            selected_saved_task_id: None,
            tasks: Vec::new(),
            remote_items: Vec::new(),
            remote_cache: HashMap::new(),
            remote_textures: HashMap::new(),
            remote_card_states: HashMap::new(),
            remote_search: String::new(),
            remote_type: "all".to_string(),
            remote_sort: "name_asc".to_string(),
            remote_count: String::new(),
            remote_loading: false,
            remote_loading_text: "正在读取远程图片列表……".to_string(),
            remote_shown: 0,
            remote_gallery_loaded: false,
            download_folder: String::new(),
            download_conflict: "skip".to_string(),
            download_workers: "4".to_string(),
            confirm_download_overwrite: false,
            download_progress_visible: false,
            download_text: String::new(),
            download_bar: 0.0,
            sync_rows: Vec::new(),
            sync_selected: HashSet::new(),
            sync_summary: "尚未选择同步项目".to_string(),
            sync_preview_text: String::new(),
            status: "选择仓库和本地图片，即可开始管理".to_string(),
            logs: Vec::new(),
            preview_dialog: None,
            busy: false,
            event_tx: EventSink::new(tx),
            event_rx: rx,
        };
        app.restore_preferences();
        app.refresh_repositories();
        app.refresh_tasks();
        if let Ok(path) = std::env::var("PIXHARBOR_TEST_IMAGE") {
            let path = PathBuf::from(path);
            if path.is_dir() {
                if let Ok(files) = crate::images::scan_images(&path) {
                    let files_copy = files.clone();
                    app.set_local_files(files);
                    // Simulate a batch mid-upload so the overlay layout can be
                    // inspected in the screenshot harness.
                    for file in &files_copy {
                        app.apply_local_state(
                            &ImageNestApp::local_card_key(file),
                            "uploading",
                            "正在上传",
                        );
                    }
                    app.upload_progress_visible = true;
                    app.upload_progress = 0.4;
                    app.upload_queue_rows = files_copy
                        .iter()
                        .map(|file| QueueRow {
                            path: ImageNestApp::local_card_key(file),
                            state: "uploading".to_string(),
                            message: "正在上传".to_string(),
                        })
                        .collect();
                }
            }
        }
        app
    }

    // ---------- shared helpers ----------

    pub fn set_status(&mut self, text: impl Into<String>) {
        self.status = text.into();
    }

    pub fn current_repo(&self) -> Result<Repository, String> {
        if self.repo_value.is_empty() {
            return Err("请先配置并选择仓库".to_string());
        }
        self.repos
            .iter()
            .find(|repo| repo.id.to_string() == self.repo_value)
            .cloned()
            .ok_or_else(|| "仓库配置不存在".to_string())
    }

    pub fn token_for(&self, repo: &Repository) -> Result<String, String> {
        let input = RepositoryInput::from(repo);
        security::get_token(&input)
            .filter(|token| !token.trim().is_empty())
            .ok_or_else(|| {
                format!(
                    "系统凭据库中没有该仓库的 Token（查找键：{}）。请在“仓库配置”中重新填写并保存 Token；\
                     凭据按「平台:用户名/仓库:分支」保存，修改分支后需要重新保存。",
                    input.credential_key()
                )
            })
    }

    pub fn refresh_repositories(&mut self) {
        self.repos = database::repositories().unwrap_or_default();
        if !self.repos.is_empty()
            && !self.repos.iter().any(|r| r.id.to_string() == self.repo_value)
        {
            self.repo_value = self.repos[0].id.to_string();
        }
    }

    pub fn refresh_tasks(&mut self) {
        self.tasks = database::upload_task_rows(30).unwrap_or_default();
    }

    pub fn refresh_history(&mut self) {
        self.logs = database::logs(300).unwrap_or_default();
    }

    pub fn restore_preferences(&mut self) {
        if let Ok(values) = database::get_settings() {
            if let Some(value) = values.get("download_folder") {
                self.download_folder = value.clone();
            }
            if let Some(value) = values.get("download_conflict") {
                self.download_conflict = value.clone();
            }
            if let Some(value) = values.get("download_workers") {
                self.download_workers = value.clone();
            }
            if let Some(value) = values.get("upload_conflict") {
                self.conflict = value.clone();
            }
            if let Some(value) = values.get("upload_workers") {
                self.upload_workers = value.clone();
            }
            if let Some(value) = values.get("commit_message") {
                self.commit_message = value.clone();
            }
            if let Some(value) = values.get("remote_subpath") {
                self.remote_subpath = value.clone();
            }
            if let Some(value) = values.get("proxy_url") {
                self.proxy_url = value.clone();
            }
            // Apply the saved proxy before any provider client is created.
            crate::providers::base::set_app_proxy(Some(self.proxy_url.clone()));
            if let Some(value) = values.get("gh_oauth_client_id") {
                self.gh_client_id = value.clone();
            }
            if let Some(value) = values.get("gitee_oauth_client_id") {
                self.gitee_client_id = value.clone();
            }
            if let Some(value) = values.get("gitee_oauth_client_secret") {
                self.gitee_client_secret = value.clone();
            }
            if let Some(value) = values.get("gitee_username") {
                self.gitee_username = value.clone();
            }
            self.confirm_download_overwrite = self.download_conflict == "overwrite";
            self.confirm_overwrite = self.conflict == "overwrite";
        }
    }

    pub fn save_preferences(&mut self) {
        let pairs = [
            ("download_folder", self.download_folder.clone()),
            ("download_conflict", self.download_conflict.clone()),
            ("download_workers", self.download_workers.clone()),
            ("upload_conflict", self.conflict.clone()),
            ("upload_workers", self.upload_workers.clone()),
            ("commit_message", self.commit_message.clone()),
            ("remote_subpath", self.remote_subpath.clone()),
            ("proxy_url", self.proxy_url.clone()),
            ("gh_oauth_client_id", self.gh_client_id.clone()),
            ("gitee_oauth_client_id", self.gitee_client_id.clone()),
            ("gitee_oauth_client_secret", self.gitee_client_secret.clone()),
            ("gitee_username", self.gitee_username.clone()),
        ];
        for (key, value) in pairs {
            if !value.is_empty() {
                let _ = database::set_setting(key, &value);
            }
        }
    }

    pub fn on_repo_change(&mut self) {
        self.remote_items.clear();
        self.remote_cache.clear();
        self.remote_textures.clear();
        self.remote_card_states.clear();
        self.remote_shown = 0;
        self.remote_gallery_loaded = false;
        self.remote_count.clear();
        self.sync_rows.clear();
        self.sync_selected.clear();
        self.sync_preview_text.clear();
        self.set_status("已切换仓库，请重新读取远程图片");
    }

    pub fn form_data(&self) -> Result<RepositoryInput, String> {
        let owner = self.form.owner.trim();
        let repo = self.form.repo.trim();
        if owner.is_empty() || repo.is_empty() {
            return Err("Owner 和仓库名称不能为空".to_string());
        }
        let base = self.form.base_path.trim_matches('/');
        if base.split('/').any(|part| part == "." || part == "..") {
            return Err("图片目录包含非法路径".to_string());
        }
        Ok(RepositoryInput {
            name: if self.form.name.trim().is_empty() {
                format!("{}/{}", owner, repo)
            } else {
                self.form.name.trim().to_string()
            },
            platform: self.form.platform.clone(),
            owner: owner.to_string(),
            repo: repo.to_string(),
            branch: self.form.branch.trim().to_string(),
            base_path: base.to_string(),
        })
    }

    pub fn clear_remote_cache(&mut self) {
        self.remote_items.clear();
        self.remote_cache.clear();
        self.remote_textures.clear();
        self.remote_card_states.clear();
        self.remote_shown = 0;
        self.remote_gallery_loaded = false;
    }

    pub fn local_card_key(path: &Path) -> String {
        path.to_string_lossy().to_string()
    }

    pub fn apply_local_state(&mut self, key: &str, state: &str, message: &str) {
        self.local_states
            .insert(key.to_string(), (state.to_string(), message.to_string()));
    }

    // ---------- event pump ----------

    pub fn drain_events(&mut self, ctx: &Context) {
        let mut events = Vec::new();
        while let Ok(event) = self.event_rx.try_recv() {
            events.push(event);
        }
        for event in events {
            match event {
                AppEvent::Status(text) => self.set_status(text),
                AppEvent::RepoRefresh => self.refresh_repositories(),
                AppEvent::RefreshTasks => self.refresh_tasks(),
                AppEvent::Busy(value) => self.busy = value,
                AppEvent::UploadProgress {
                    index,
                    total,
                    path,
                    state,
                    message,
                } => self.on_upload_progress(index, total, &path, &state, &message),
                AppEvent::UploadFinished {
                    task_id,
                    payload,
                    results,
                    summary,
                    status,
                } => self.on_upload_finished(task_id, payload, results, summary, status),
                AppEvent::SingleRetry {
                    path,
                    state,
                    message,
                } => self.on_single_retry(&path, &state, &message),
                AppEvent::RemoteList { items } => self.on_remote_list(ctx, items),
                AppEvent::Thumb { path, entry } => self.on_thumb(ctx, &path, entry),
                AppEvent::RemoteDone { count, failed } => {
                    self.remote_loading = false;
                    self.busy = false;
                    self.set_status(format!(
                        "远程读取完成：{} 张图片；缩略图失败 {} 张",
                        count, failed
                    ));
                }
                AppEvent::Download {
                    path,
                    state,
                    message,
                    done,
                    total,
                } => self.on_download_progress(&path, &state, &message, done, total),
                AppEvent::DownloadDone { summary } => {
                    self.download_text = summary.clone();
                    self.download_bar = 1.0;
                    self.set_status(summary);
                    self.busy = false;
                }
                AppEvent::LocalThumb {
                    generation,
                    path,
                    thumbnail,
                    error,
                } => {
                    if generation == self.local_generation {
                        self.on_local_thumb(ctx, path, thumbnail, error);
                    }
                }
                AppEvent::AccountLoginStep(text) => {
                    self.account_status = text;
                    self.account_status_failed = false;
                }
                AppEvent::AccountDeviceCode {
                    user_code,
                    verification_uri,
                } => {
                    self.gh_device_user_code = user_code;
                    self.gh_device_verification_uri = verification_uri;
                    // 一键登录：自动打开浏览器并预填一次性代码，剪贴板兜底。
                    let complete = format!(
                        "{}?user_code={}",
                        self.gh_device_verification_uri, self.gh_device_user_code
                    );
                    ctx.copy_text(self.gh_device_user_code.clone());
                    if let Err(error) = crate::accounts::open_in_browser(&complete) {
                        self.account_status = format!(
                            "已复制一次性代码到剪贴板，但未能自动打开浏览器（{}）。请手动访问 {}",
                            error, complete
                        );
                        self.account_status_failed = true;
                    }
                }
                AppEvent::AccountLoginSuccess { platform, login } => {
                    log::info!("账号登录成功：{} @ {}", login, platform);
                    self.gh_polling = false;
                    self.gitee_password.clear();
                    self.gitee_password_revealed = false;
                    self.account_status = format!("{} 账号登录成功：{}（该平台仓库现已可用账户令牌）", platform, login);
                    self.account_status_failed = false;
                }
                AppEvent::AccountLoginFailed(message) => {
                    log::error!("账号登录失败：{}", message);
                    self.gh_polling = false;
                    self.account_status = message;
                    self.account_status_failed = true;
                }
                AppEvent::SyncPreview {
                    rows,
                    text,
                    status,
                } => {
                    self.sync_rows = rows;
                    self.sync_selected.clear();
                    self.sync_preview_text = text;
                    self.sync_summary =
                        "请勾选需要上传或下载的项目；内容不同的文件需先人工确认。".to_string();
                    self.set_status(status);
                    self.busy = false;
                }
                AppEvent::PreviewReady { name, path } => {
                    if let Some(texture) = load_texture(ctx, &path) {
                        self.preview_dialog = Some((name, texture));
                    } else {
                        self.set_status("预览失败：图片缓存失败");
                    }
                }
                AppEvent::PreviewFailed { message } => {
                    self.set_status(format!("预览失败：{}", message));
                }
                AppEvent::LocalBatchDone { generation, shown } => {
                    if generation == self.local_generation {
                        self.local_preview_next = shown;
                        self.local_summary = format!("已选择 {} 张图片", self.local_files.len());
                        self.set_status(format!(
                            "本地图片已加入队列：{} 张；已显示预览 {} 张",
                            self.local_files.len(),
                            shown
                        ));
                    }
                }
            }
        }
    }

    /// Map the observer's relative path (file name in files mode, path relative
    /// to the local root in folder mode) back to the full path used as the
    /// queue-row / card key, mirroring Python's `remaining_lookup`.
    fn resolve_upload_path(&self, path: &str) -> String {
        if self.upload_queue_rows.iter().any(|row| row.path == path) {
            return path.to_string();
        }
        for path_buf in &self.local_files {
            let full = ImageNestApp::local_card_key(path_buf);
            let relative = match &self.local_root {
                Some(root) => path_buf
                    .strip_prefix(root)
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|_| {
                        path_buf
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_string()
                    }),
                None => path_buf
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string(),
            };
            if relative == path || full == path {
                return full;
            }
        }
        path.to_string()
    }

    fn on_upload_progress(
        &mut self,
        _index: usize,
        total: usize,
        path: &str,
        state: &str,
        message: &str,
    ) {
        let full = self.resolve_upload_path(path);
        let path = full.as_str();
        if let Some(row) = self
            .upload_queue_rows
            .iter_mut()
            .find(|row| row.path == path)
        {
            row.state = state.to_string();
            row.message = message.to_string();
        }
        self.apply_local_state(path, state, message);
        let done = self
            .upload_queue_rows
            .iter()
            .filter(|row| matches!(row.state.as_str(), "uploaded" | "skipped" | "failed"))
            .count();
        self.upload_progress = if total == 0 { 1.0 } else { done as f32 / total as f32 };
        self.set_status(format!(
            "上传进度 {}/{} · {}：{}",
            done,
            total,
            T::state_label(state),
            Path::new(path).file_name().unwrap_or_default().to_string_lossy()
        ));
    }

    fn on_upload_finished(
        &mut self,
        _task_id: i64,
        payload: Value,
        results: Vec<UploadOutcome>,
        summary: String,
        status: String,
    ) {
        self.active_task_id = None;
        self.active_task_payload = None;
        self.active_control = None;
        self.upload_progress_visible = false;
        self.upload_details = summary.clone();
        self.upload_progress = if status == "completed" { 1.0 } else { 0.0 };
        self.confirm_overwrite = false;
        self.set_status(summary.clone());
        self.refresh_tasks();
        self.busy = false;

        let repo_id = payload.get("repository_id").and_then(Value::as_i64);
        for (path, state, message) in results {
            if let Some(id) = repo_id {
                let log_status = if state == "uploaded" { "success" } else { &state };
                let _ = database::add_log(Some(id), "upload", &path, log_status, &message);
            }
        }
        let uploaded = self
            .upload_queue_rows
            .iter()
            .any(|row| row.state == "uploaded");
        if uploaded {
            self.clear_remote_cache();
        }
    }

    fn on_single_retry(&mut self, path: &str, state: &str, message: &str) {
        self.apply_local_state(path, state, message);
        if let Some(row) = self
            .upload_queue_rows
            .iter_mut()
            .find(|row| Path::new(&row.path) == Path::new(path))
        {
            row.state = state.to_string();
            row.message = message.to_string();
        }
        if state == "uploaded" {
            self.clear_remote_cache();
        }
        self.set_status(format!(
            "重试{}：{}",
            T::state_label(state),
            Path::new(path).file_name().unwrap_or_default().to_string_lossy()
        ));
        self.busy = false;
    }

    fn on_remote_list(&mut self, ctx: &Context, items: Vec<RemoteFile>) {
        let count = items.len();
        self.remote_items = items;
        self.remote_gallery_loaded = true;
        self.remote_cache.clear();
        self.remote_textures.clear();
        self.remote_shown = self.remote_page_size().min(count);
        self.remote_loading = true;
        self.remote_loading_text = if count == 0 {
            "该仓库目录中没有图片。".to_string()
        } else {
            format!("正在生成缩略图（共 {} 张）……", count)
        };
        self.set_status(format!("已读取 {} 张图片，正在后台生成缩略图……", count));
        let _ = ctx;
    }

    fn on_thumb(&mut self, ctx: &Context, path: &str, entry: CacheEntry) {
        self.remote_cache.insert(path.to_string(), entry.clone());
        if let Some(thumbnail) = entry.thumbnail {
            if let Some(texture) = load_texture(ctx, Path::new(&thumbnail)) {
                self.remote_textures.insert(path.to_string(), texture);
            }
        }
        let done = self.remote_cache.len();
        if done % 10 == 0 || done == self.remote_items.len() {
            let failed = self
                .remote_cache
                .values()
                .filter(|entry| entry.error.is_some())
                .count();
            let detail = if failed > 0 {
                format!("（失败 {}）", failed)
            } else {
                String::new()
            };
            self.remote_loading_text = format!(
                "正在生成缩略图 {}/{}{}……",
                done,
                self.remote_items.len(),
                detail
            );
            self.set_status(format!(
                "缩略图 {}/{}{}……",
                done,
                self.remote_items.len(),
                detail
            ));
        }
    }

    fn on_download_progress(
        &mut self,
        path: &str,
        state: &str,
        _message: &str,
        done: usize,
        total: usize,
    ) {
        self.remote_card_states.insert(path.to_string(), state.to_string());
        self.download_text = format!(
            "正在下载 {}/{}：{}",
            done,
            total,
            Path::new(path).file_name().unwrap_or_default().to_string_lossy()
        );
        self.download_bar = if total == 0 { 1.0 } else { done as f32 / total as f32 };
        self.download_progress_visible = true;
    }

    fn on_local_thumb(
        &mut self,
        ctx: &Context,
        path: PathBuf,
        thumbnail: Option<PathBuf>,
        error: Option<String>,
    ) {
        let key = Self::local_card_key(&path);
        if let Some(thumbnail) = thumbnail {
            self.local_thumbnails.insert(key.clone(), thumbnail.clone());
            if let Some(texture) = load_texture(ctx, &thumbnail) {
                self.local_textures.insert(key.clone(), texture);
            }
        } else if let Some(error) = error {
            self.apply_local_state(&key, "failed", &format!("预览失败：{}", error));
        }
    }

    // ---------- frame ----------

    pub fn sidebar_ui(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            // 38x38 orange rounded logo badge, radius 13.
            ui.allocate_ui(egui::vec2(38.0, 38.0), |ui| {
                egui::Frame {
                    inner_margin: egui::Margin::same(0.0),
                    rounding: egui::Rounding::same(13.0),
                    fill: T::ORANGE,
                    stroke: egui::Stroke::new(0.0_f32, egui::Color32::TRANSPARENT),
                    ..Default::default()
                }
                .show(ui, |ui| {
                    ui.centered_and_justified(|ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(Icon::PHOTO)
                                    .size(21.0)
                                    .color(T::TEXT_ON_ORANGE),
                            ),
                        );
                    });
                });
            });
            ui.vertical(|ui| {
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new("PixHarbor")
                            .size(19.0)
                            .strong()
                            .color(T::TEXT_PRIMARY),
                    ),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new("IMAGE WORKSPACE")
                            .size(9.0)
                            .strong()
                            .color(T::TEXT_MUTED),
                    ),
                );
            });
        });
        ui.add_space(22.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new("工作空间")
                    .size(10.0)
                    .strong()
                    .color(T::TEXT_MUTED),
            ),
        );
        ui.add_space(8.0);
        if nav_item(ui, self.nav_index == 0, Icon::GRID, "图片工作台") {
            self.nav_index = 0;
        }
        if nav_item(ui, self.nav_index == 1, Icon::SETTINGS, "仓库配置") {
            self.nav_index = 1;
        }
        if nav_item(ui, self.nav_index == 2, Icon::HISTORY, "操作记录") {
            self.nav_index = 2;
        }
        ui.add_space((ui.available_height() - 90.0).max(0.0));
        ui.separator();
        ui.add(
            egui::Label::new(
                egui::RichText::new("PixHarbor Desktop")
                    .size(11.0)
                    .strong()
                    .color(T::TEXT_SECONDARY),
            ),
        );
        T::muted(ui, "图片仓库管理工具");
    }

    pub fn body_ui(&mut self, ui: &mut egui::Ui) {
        match self.nav_index {
            0 => self.workspace_ui(ui),
            1 => self.repo_page_ui(ui),
            2 => self.history_page_ui(ui),
            _ => {}
        }
    }

    pub fn workspace_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                T::heading(ui, "图片工作台", 28.0);
                ui.add_space(2.0);
                T::subtitle(ui, "将本地图片、任务、远程图片和同步差异分区管理。");
            });
            let repos = self.repos.clone();
            let options: Vec<(String, String)> = repos
                .iter()
                .map(|repo| {
                    (
                        repo.id.to_string(),
                        format!("{} · {}", repo.name, repo.platform),
                    )
                })
                .collect();
            let refs: Vec<(&str, &str)> = options
                .iter()
                .map(|(id, label)| (id.as_str(), label.as_str()))
                .collect();
            ui.add_space((ui.available_width() - 470.0).max(0.0));
            ui.horizontal(|ui| {
                T::dropdown(ui, "当前仓库", &mut self.repo_value, &refs, 420.0);
                if T::icon_button(ui, Icon::REFRESH, "刷新仓库列表") {
                    self.refresh_repositories();
                }
            });
        });
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            for (key, label, icon) in [
                ("local", "本地上传", Icon::ADD_IMAGE),
                ("tasks", "任务中心", Icon::TASK),
                ("remote", "远程图片库", Icon::CLOUD),
                ("sync", "同步差异", Icon::COMPARE),
            ] {
                if T::secondary_button(ui, &format!("{} {}", icon, label)) {
                    self.workspace_section = key.to_string();
                }
            }
        });
        ui.add_space(8.0);
        egui::ScrollArea::vertical()
            .id_salt("workspace")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = T::SPACE;
                match self.workspace_section.as_str() {
                    "tasks" => self.task_panel_ui(ui),
                    "remote" => self.remote_panel_ui(ui),
                    "sync" => self.sync_panel_ui(ui),
                    _ => self.local_panel_ui(ui),
                }
            });
    }

    pub fn remote_page_size(&self) -> usize {
        100
    }
}

/// Load an image from disk into an egui texture, under our own control.
pub fn load_texture(ctx: &Context, path: &Path) -> Option<egui::TextureHandle> {
    let image = image::open(path).ok()?;
    let size = [image.width() as usize, image.height() as usize];
    let rgba = image.to_rgba8();
    let color = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
    Some(ctx.load_texture(
        path.to_string_lossy().to_string(),
        color,
        egui::TextureOptions::LINEAR,
    ))
}

/// NavigationRail destination: orange-soft rounded indicator when selected.
fn nav_item(ui: &mut egui::Ui, selected: bool, icon: &str, label: &str) -> bool {
    let frame = egui::Frame {
        inner_margin: egui::Margin::symmetric(12.0, 10.0),
        rounding: egui::Rounding::same(T::RADIUS_CONTROL),
        fill: if selected { T::ORANGE_SOFT } else { T::SURFACE },
        stroke: egui::Stroke::new(0.0_f32, egui::Color32::TRANSPARENT),
        ..Default::default()
    };
    frame
        .show(ui, |ui| {
            ui.set_width(150.0);
            // NavigationRailDestination stacks icon above label.
            ui.vertical_centered(|ui| {
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(icon)
                            .size(24.0)
                            .color(if selected { T::ORANGE_DARK } else { T::TEXT_SECONDARY }),
                    ),
                );
                let text = if selected {
                    egui::RichText::new(label)
                        .size(12.0)
                        .strong()
                        .color(T::ORANGE_DARK)
                } else {
                    egui::RichText::new(label).size(12.0).color(T::TEXT_MUTED)
                };
                ui.add(egui::Label::new(text));
                ui.add_space(4.0);
            });
        })
        .response
        .interact(egui::Sense::click())
        .clicked()
}

impl eframe::App for ImageNestApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        T::configure(ctx);
        self.drain_events(ctx);
        egui::CentralPanel::default()
            .frame(egui::Frame {
                inner_margin: egui::Margin::same(0.0),
                fill: T::BASE,
                stroke: egui::Stroke::new(0.0_f32, egui::Color32::TRANSPARENT),
                ..Default::default()
            })
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    // `allocate_ui` inherits the parent's horizontal layout, so each
                    // column must explicitly switch back to a vertical layout.
                    ui.allocate_ui(egui::vec2(184.0, ui.available_height()), |ui| {
                        egui::Frame {
                            inner_margin: egui::Margin::symmetric(12.0, 16.0),
                            fill: T::SURFACE,
                            stroke: egui::Stroke::new(0.0_f32, egui::Color32::TRANSPARENT),
                            ..Default::default()
                        }
                        .show(ui, |ui| {
                            ui.vertical(|ui| self.sidebar_ui(ui));
                        });
                    });
                    ui.add(egui::Separator::default().vertical().spacing(0.0));
                    let remaining = ui.available_size();
                    ui.allocate_ui(remaining, |ui| {
                        egui::Frame {
                            inner_margin: egui::Margin::same(28.0),
                            fill: T::BASE,
                            stroke: egui::Stroke::new(0.0_f32, egui::Color32::TRANSPARENT),
                            ..Default::default()
                        }
                        .show(ui, |ui| {
                            ui.vertical(|ui| self.body_ui(ui));
                        });
                    });
                });
            });
        if let Some((name, texture)) = self.preview_dialog.clone() {
            let mut open = true;
            egui::Window::new(&name)
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .show(ctx, |ui| {
                    ui.add(
                        egui::Image::new(&texture)
                            .fit_to_exact_size(egui::vec2(620.0, 480.0))
                            .maintain_aspect_ratio(true),
                    );
                    if T::primary_button(ui, "关闭") {
                        self.preview_dialog = None;
                    }
                });
            if !open {
                self.preview_dialog = None;
            }
        }
        if self.busy {
            ctx.request_repaint();
        }
    }
}
