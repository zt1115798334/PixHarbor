//! Local upload section: file selection, previews, upload tasks, retries.

use std::collections::HashMap;
use std::path::PathBuf;

use egui::Ui;
use serde_json::{json, Value};

use super::app::{AppEvent, ImageNestApp, QueueRow};
use crate::database::{self, Repository, RepositoryInput};
use crate::services::{self, FileSignature, UploadControl};
use crate::theme as T;
use crate::theme::Icon;

impl ImageNestApp {
    // ---------- rendering ----------

    pub fn local_panel_ui(&mut self, ui: &mut Ui) {
        T::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    T::section_title(ui, "本地图片", 18.0);
                    T::subtitle(ui, "支持多选图片或扫描整个目录；上传前可预览和移除文件。");
                });
                ui.add_space((ui.available_width() - 120.0).max(0.0));
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&self.local_summary)
                            .size(12.0)
                            .color(T::TEXT_SECONDARY),
                    ),
                );
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if T::secondary_button(ui, &format!("{} 选择图片", Icon::ADD_IMAGE)) {
                    self.pick_files();
                }
                if T::secondary_button(ui, &format!("{} 选择目录", Icon::FOLDER)) {
                    self.pick_folder();
                }
                if T::text_button(ui, &format!("{} 清空选择", Icon::CLOSE)) {
                    self.clear_local_selection();
                }
                let has_files = !self.local_files.is_empty();
                let can_upload = has_files && self.active_control.is_none();
                if T::primary_button_enabled(
                    ui,
                    &format!("{} 上传所选图片", Icon::CLOUD_UPLOAD),
                    can_upload,
                ) {
                    self.upload_selected();
                }
                if T::secondary_button_enabled(
                    ui,
                    &format!("{} 上传整个目录", Icon::FOLDER),
                    can_upload && self.local_mode == "folder" && self.local_root.is_some(),
                ) {
                    self.upload_local();
                }
                if self.upload_progress_visible {
                    ui.add(
                        egui::ProgressBar::new(self.upload_progress)
                            .desired_width(320.0)
                            .fill(T::ORANGE),
                    );
                }
            });
            ui.add_space(4.0);
            // Surface the current status right here so upload errors are visible
            // without switching to the task center.
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&self.status)
                        .size(12.0)
                        .color(if self.status.contains("失败") || self.status.contains("异常") {
                            T::state_color("failed")
                        } else {
                            T::TEXT_SECONDARY
                        }),
                ),
            );
            let width = ui.available_width() - 10.0;
            T::field(
                ui,
                "上传 / 同步本地目录",
                &mut self.local_folder,
                width,
                false,
                "",
            );
            if self.local_files.is_empty() {
                T::muted(ui, "选择图片或目录后，这里会显示图片预览。");
            } else {
                self.local_gallery_ui(ui);
            }
        });

        self.upload_settings_ui(ui);
    }

    fn local_gallery_ui(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            let files = self.local_files.clone();
            for path in files {
                let key = ImageNestApp::local_card_key(&path);
                let (state, message) = self
                    .local_states
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| ("queued".to_string(), String::new()));
                let texture = self.local_textures.get(&key).cloned();
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                ui.allocate_ui(egui::vec2(210.0, 268.0), |ui| {
                T::card_styled(
                    ui,
                    10.0,
                    T::RADIUS_CONTROL,
                    T::SURFACE,
                    T::BORDER,
                    |ui| {
                        ui.vertical(|ui| {
                        ui.set_width(190.0);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        // Reserve the image row first so the rest of the card can
                        // never squeeze it; drawing then happens inside exactly
                        // 190x140 with `put`, so overlays can never leak out.
                        let image_rect = egui::Rect::from_min_size(
                            ui.cursor().min,
                            egui::vec2(190.0, 140.0),
                        );
                        ui.allocate_rect(image_rect, egui::Sense::hover());
                        // Soft backdrop + whole picture (BoxFit.CONTAIN).
                        ui.painter().rect_filled(
                            image_rect,
                            T::RADIUS_CONTROL,
                            T::SURFACE_SOFT,
                        );
                        if let Some(texture) = texture {
                            // Painted directly on the canvas: immune to layout
                            // pressure, always exactly 190x140.
                            T::paint_contain(ui.painter(), image_rect, &texture);
                        } else if state == "failed" {
                            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(image_rect), |ui| {
                                ui.centered_and_justified(|ui| {
                                    ui.vertical_centered(|ui| {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(Icon::BROKEN_IMAGE)
                                                    .size(36.0)
                                                    .color(T::state_color("failed")),
                                            ),
                                        );
                                        T::muted(ui, "预览失败");
                                    });
                                });
                            });
                        } else {
                            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(image_rect), |ui| {
                                ui.centered_and_justified(|ui| {
                                    ui.vertical_centered(|ui| {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(Icon::IMAGE)
                                                    .size(32.0)
                                                    .color(T::TEXT_MUTED),
                                            ),
                                        );
                                        T::muted(ui, "缩略图生成中……");
                                    });
                                });
                            });
                        }
                        // Translucent overlay with spinner, exactly covering the
                        // image area (Python: Badge on a Stack over the image).
                        if state == "uploading" {
                            ui.painter().rect_filled(
                                image_rect,
                                T::RADIUS_CONTROL,
                                egui::Color32::from_black_alpha(128),
                            );
                            // Progress ring + label, painted directly so the
                            // overlay always sits inside the image area.
                            let center = image_rect.center();
                            ui.painter().circle(
                                center - egui::vec2(0.0, 16.0),
                                13.0,
                                egui::Color32::TRANSPARENT,
                                egui::Stroke::new(3.0_f32, egui::Color32::WHITE),
                            );
                            ui.painter().text(
                                center + egui::vec2(0.0, 12.0),
                                egui::Align2::CENTER_CENTER,
                                "上传中",
                                egui::FontId::proportional(10.0),
                                egui::Color32::WHITE,
                            );
                        }
                        ui.add_space(6.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&name)
                                    .size(12.0)
                                    .strong()
                                    .color(T::TEXT_PRIMARY),
                            )
                            .truncate(),
                        );
                        let (has_state, info) = if self.local_states.contains_key(&key) {
                            (
                                true,
                                format!("{}：{}", T::state_label(&state), message),
                            )
                        } else {
                            (false, format!("{} bytes", size))
                        };
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&info)
                                    .size(10.0)
                                    .color(if has_state {
                                        T::state_color(&state)
                                    } else {
                                        T::TEXT_SECONDARY
                                    }),
                            )
                            .truncate(),
                        );
                        let (progress, value) = match state.as_str() {
                            "uploading" => (None, 0.0),
                            "queued" | "paused" => (Some(0.0), 0.0),
                            "uploaded" | "skipped" | "failed" => (Some(1.0), 1.0),
                            _ => (Some(0.0), 0.0),
                        };
                        ui.scope(|ui| {
                            ui.style_mut().visuals.widgets.noninteractive.bg_fill = T::BORDER;
                            let bar = egui::ProgressBar::new(value)
                                .desired_width(190.0)
                                .desired_height(4.0)
                                .fill(T::state_color(&state));
                            ui.add(match progress {
                                Some(_) => bar,
                                None => bar.animate(true),
                            });
                        });
                        ui.horizontal(|ui| {
                            if state == "failed"
                                && T::icon_button(ui, Icon::REFRESH, "重试上传这张图片")
                            {
                                let path = path.clone();
                                self.retry_single_file(path);
                            }
                            ui.add_space(ui.available_width());
                            if T::icon_button(ui, Icon::CLOSE, "从上传列表移除") {
                                self.remove_local_file(path.clone());
                            }
                        });
                        });
                    },
                );
                });
            }
        });
        let shown = self.local_preview_next;
        if shown < self.local_files.len() {
            if T::text_button(
                ui,
                &format!("加载更多（已显示 {}/{}）", shown, self.local_files.len()),
            ) {
                self.load_more_local_previews();
            }
        }
    }

    fn upload_settings_ui(&mut self, ui: &mut Ui) {
        T::card(ui, |ui| {
            T::section_title(ui, "上传设置", 18.0);
            T::subtitle(ui, "设置远程目录、文件冲突规则、提交说明和上传并发。");
            ui.horizontal_wrapped(|ui| {
                T::field(
                    ui,
                    "远程子目录（可选）",
                    &mut self.remote_subpath,
                    260.0,
                    false,
                    "例如：2026/旅行照片",
                );
                T::dropdown(
                    ui,
                    "同名文件处理",
                    &mut self.conflict,
                    &[
                        ("skip", "跳过已存在文件"),
                        ("overwrite", "覆盖远程文件"),
                        ("rename", "自动重命名"),
                    ],
                    220.0,
                );
                T::field(
                    ui,
                    "提交说明",
                    &mut self.commit_message,
                    280.0,
                    false,
                    "",
                );
                T::dropdown(
                    ui,
                    "上传并发",
                    &mut self.upload_workers,
                    &[
                        ("1", "1 线程"),
                        ("2", "2 线程"),
                        ("3", "3 线程"),
                        ("4", "4 线程"),
                        ("5", "5 线程"),
                    ],
                    130.0,
                );
                T::dropdown(
                    ui,
                    "提交方式",
                    &mut self.commit_mode,
                    &[
                        ("per_file", "逐张提交（原版行为，支持断点续传）"),
                        ("batch", "合并为一个提交（更快、历史干净）"),
                    ],
                    300.0,
                );
            });
            if self.conflict == "overwrite" {
                ui.checkbox(&mut self.confirm_overwrite, "我确认覆盖远程同路径图片");
            }
            ui.add_space(8.0);
            ui.allocate_ui(egui::vec2(300.0, T::FIELD_TOTAL_HEIGHT), |ui| {
                ui.vertical(|ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new("网络代理（可选）").size(11.0).color(T::TEXT_SECONDARY),
                        ),
                    );
                    let response = ui.add_sized(
                        egui::Vec2::new(300.0, T::CONTROL_HEIGHT),
                        egui::TextEdit::singleline(&mut self.proxy_url)
                            .hint_text("如 http://127.0.0.1:7890，留空跟随系统代理；回车或失焦生效")
                            .margin(egui::Margin::symmetric(10.0, 8.0))
                            .desired_width(300.0),
                    );
                    // Commit only on Enter or focus loss — never on each keystroke.
                    if response.lost_focus() {
                        let _ = database::set_setting("proxy_url", self.proxy_url.trim());
                        crate::providers::base::set_app_proxy(Some(self.proxy_url.clone()));
                        log::info!(
                            "网络代理设置已更新：{}",
                            if self.proxy_url.trim().is_empty() {
                                "跟随系统"
                            } else {
                                self.proxy_url.trim()
                            }
                        );
                    }
                });
            });
        });
    }

    // ---------- file selection ----------

    pub fn pick_files(&mut self) {
        let extensions = ["jpg", "jpeg", "png", "gif", "webp", "bmp", "tif", "tiff", "avif"];
        let picked = rfd::FileDialog::new()
            .add_filter("Images", &extensions)
            .pick_files();
        if let Some(files) = picked {
            self.local_mode = "files".to_string();
            self.local_root = None;
            self.local_folder.clear();
            self.set_local_files(files);
        }
    }

    pub fn pick_folder(&mut self) {
        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
            self.local_folder = folder.to_string_lossy().to_string();
            let root = folder
                .canonicalize()
                .unwrap_or_else(|_| folder.clone());
            self.local_root = Some(root.clone());
            self.local_mode = "folder".to_string();
            match crate::images::scan_images(&root) {
                Ok(files) if !files.is_empty() => {
                    self.set_local_files(files);
                    self.set_status(format!(
                        "已扫描目录：找到 {} 张图片（保留目录结构）",
                        self.local_files.len()
                    ));
                }
                Ok(_) => {
                    self.clear_local_selection();
                    self.set_status("该目录及其子目录中没有找到支持的图片");
                }
                Err(error) => self.set_status(format!("选择目录失败：{}", error.0)),
            }
        }
    }

    pub fn set_local_files(&mut self, paths: Vec<PathBuf>) {
        let unique = services::unique_paths(&paths);
        self.local_generation = self.local_generation.wrapping_add(1);
        self.local_thumbnails.clear();
        self.local_textures.clear();
        self.local_states.clear();
        self.local_files = unique;
        self.local_preview_next = 0;
        self.local_summary = format!("已选择 {} 张图片", self.local_files.len());
        self.load_more_local_previews();
    }

    pub fn load_more_local_previews(&mut self) {
        let start = self.local_preview_next;
        let end = (start + self.local_page_size).min(self.local_files.len());
        if start >= end {
            return;
        }
        let generation = self.local_generation;
        let paths = self.local_files[start..end].to_vec();
        let cache_root = crate::config::app_cache_dir().join("local");
        let tx = self.event_tx.clone();
        self.busy = true;
        std::thread::spawn(move || {
            // Match Python's asyncio.Semaphore(6): up to 6 thumbnails in parallel.
            let workers = 6.min(paths.len());
            let next = std::sync::atomic::AtomicUsize::new(0);
            std::thread::scope(|scope| {
                for _ in 0..workers {
                    let tx = tx.clone();
                    let next = &next;
                    let paths = &paths;
                    let cache_root = &cache_root;
                    scope.spawn(move || loop {
                        let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if index >= paths.len() {
                            break;
                        }
                        let path = &paths[index];
                        let (thumbnail, error) = match crate::image_cache::create_local_thumbnail(path, cache_root) {
                            Ok(thumbnail) => (Some(thumbnail), None),
                            Err(error) => (None, Some(error)),
                        };
                        tx.send(AppEvent::LocalThumb {
                            generation,
                            path: path.clone(),
                            thumbnail,
                            error,
                        });
                    });
                }
            });
            tx.send(AppEvent::LocalBatchDone { generation, shown: end });
        });
    }

    pub fn remove_local_file(&mut self, path: PathBuf) {
        self.local_files.retain(|item| item != &path);
        self.local_states.remove(&ImageNestApp::local_card_key(&path));
        self.local_thumbnails.remove(&ImageNestApp::local_card_key(&path));
        self.local_textures.remove(&ImageNestApp::local_card_key(&path));
        self.local_summary = format!("已选择 {} 张图片", self.local_files.len());
    }

    pub fn clear_local_selection(&mut self) {
        self.local_generation = self.local_generation.wrapping_add(1);
        self.local_thumbnails.clear();
        self.local_textures.clear();
        self.local_states.clear();
        self.local_files.clear();
        self.local_summary = "尚未选择图片".to_string();
        self.local_mode = "files".to_string();
        self.local_root = None;
        self.local_folder.clear();
        self.upload_details.clear();
        self.set_status("已清空本地图片选择");
    }

    // ---------- upload tasks ----------

    fn prepare_upload_payload(&mut self) -> Result<(i64, Value, Repository, String), String> {
        if self.local_files.is_empty() {
            return Err("请先选择图片或目录".to_string());
        }
        let repo = self.current_repo()?;
        if self.conflict == "overwrite" && !self.confirm_overwrite {
            return Err("覆盖模式会替换远程同路径文件，请先勾选覆盖确认".to_string());
        }
        if self.local_mode == "files" {
            let mut names: Vec<String> = self
                .local_files
                .iter()
                .map(|path| {
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_lowercase()
                })
                .collect();
            let count = names.len();
            names.sort();
            names.dedup();
            if names.len() != count {
                return Err("所选文件中存在同名图片。请分批选择，或改为选择目录以保留子目录结构".to_string());
            }
        }
        let mut signatures = HashMap::new();
        for path in &self.local_files {
            if let Ok(metadata) = std::fs::metadata(path) {
                let mtime = metadata
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                signatures.insert(
                    path.to_string_lossy().to_string(),
                    FileSignature {
                        size: metadata.len(),
                        mtime_ns: mtime,
                    },
                );
            }
        }
        let payload = json!({
            "repository_id": repo.id,
            "paths": self.local_files.iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>(),
            "relative_to": self.local_root.as_ref().map(|p| p.to_string_lossy().to_string()),
            "conflict": self.conflict,
            "commit_message": self.commit_message,
            "remote_subpath": self.remote_subpath,
            "max_workers": self.upload_workers.parse::<usize>().unwrap_or(3),
            "commit_mode": self.commit_mode,
            "completed": {},
            "file_signatures": signatures,
        });
        self.save_preferences();
        let task_id = database::create_upload_task(repo.id, &payload)?;
        let token = self.token_for(&repo)?;
        Ok((task_id, payload, repo, token))
    }

    pub fn upload_local(&mut self) {
        if self.local_mode != "folder" || self.local_root.is_none() {
            self.set_status("请先选择本地图片目录");
            return;
        }
        self.upload_selected();
    }

    pub fn upload_selected(&mut self) {
        match self.prepare_upload_payload() {
            Ok((task_id, payload, repo, token)) => self.start_upload_task(task_id, payload, repo, token),
            Err(error) => self.set_status(format!("上传失败：{}", error)),
        }
    }

    pub fn start_upload_task(&mut self, task_id: i64, payload: Value, repo: Repository, token: String) {
        if self.active_control.is_some() {
            self.set_status("当前已有上传任务正在运行，请先完成或取消当前任务");
            return;
        }
        let paths: Vec<PathBuf> = payload
            .get("paths")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str())
                    .map(PathBuf::from)
                    .collect()
            })
            .unwrap_or_default();
        let completed: HashMap<String, Value> = payload
            .get("completed")
            .and_then(Value::as_object)
            .map(|map| map.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();
        let remaining: Vec<PathBuf> = paths
            .iter()
            .filter(|path| {
                let key = path.to_string_lossy().to_string();
                let state = completed
                    .get(&key)
                    .and_then(|v| v.get("state"))
                    .and_then(Value::as_str)
                    .unwrap_or("queued");
                !matches!(state, "uploaded" | "skipped")
            })
            .cloned()
            .collect();

        if remaining.is_empty() {
            let _ = database::update_upload_task(
                task_id,
                Some(&payload),
                Some("completed"),
                Some("所有图片均已处理"),
            );
            self.refresh_tasks();
            self.set_status("任务已完成，没有待上传文件");
            return;
        }

        self.active_task_id = Some(task_id);
        self.active_task_payload = Some(payload.clone());
        self.selected_saved_task_id = None;
        let control = UploadControl::new();
        self.active_control = Some(control.clone());
        self.upload_queue_rows = paths
            .iter()
            .map(|path| {
                let key = path.to_string_lossy().to_string();
                let info = completed.get(&key);
                QueueRow {
                    path: key,
                    state: info
                        .and_then(|v| v.get("state"))
                        .and_then(Value::as_str)
                        .unwrap_or("queued")
                        .to_string(),
                    message: info
                        .and_then(|v| v.get("message"))
                        .and_then(Value::as_str)
                        .unwrap_or("等待上传")
                        .to_string(),
                }
            })
            .collect();
        self.upload_progress_visible = true;
        self.upload_progress = 0.0;
        self.busy = true;
        self.set_status(format!(
            "任务 #{} 正在上传，剩余 {} 张",
            task_id,
            remaining.len()
        ));
        let _ = database::update_upload_task(
            task_id,
            Some(&payload),
            Some("running"),
            Some(&format!("正在上传，剩余 {} 张", remaining.len())),
        );
        self.refresh_tasks();

        let input = RepositoryInput::from(&repo);
        let tx = self.event_tx.clone();
        let sink = tx.clone();
        let subpath = payload
            .get("remote_subpath")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let conflict = payload
            .get("conflict")
            .and_then(Value::as_str)
            .unwrap_or("skip")
            .to_string();
        let commit = payload
            .get("commit_message")
            .and_then(Value::as_str)
            .unwrap_or("GitNest image upload")
            .to_string();
        let workers = payload
            .get("max_workers")
            .and_then(Value::as_u64)
            .unwrap_or(3) as usize;
        let relative_to = payload
            .get("relative_to")
            .and_then(Value::as_str)
            .map(PathBuf::from);
        let expected: HashMap<String, FileSignature> = payload
            .get("file_signatures")
            .cloned()
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default();

        let commit_mode = payload
            .get("commit_mode")
            .and_then(Value::as_str)
            .unwrap_or("per_file")
            .to_string();
        std::thread::spawn(move || {
            let outcomes = if commit_mode == "batch" {
                services::upload_paths_batch(
                    &input,
                    &token,
                    &remaining,
                    &conflict,
                    &commit,
                    &subpath,
                    relative_to.as_deref(),
                    Some(&sink),
                    Some(&control),
                    workers,
                    Some(&expected),
                )
            } else {
                services::upload_paths(
                    &input,
                    &token,
                    &remaining,
                    &conflict,
                    &commit,
                    &subpath,
                    relative_to.as_deref(),
                    Some(&sink),
                    Some(&control),
                    workers,
                    Some(&expected),
                )
            };
            let mut completed = completed;
            let mut final_payload = payload.clone();
            match outcomes {
                Ok(outcomes) => {
                    for (index, (_, state, message)) in outcomes.iter().enumerate() {
                        if let Some(path) = remaining.get(index) {
                            completed.insert(
                                path.to_string_lossy().to_string(),
                                json!({ "state": state, "message": message }),
                            );
                        }
                    }
                    let cancelled = control.is_cancelled();
                    let paused = control.is_paused() && !cancelled;
                    let failed = completed
                        .values()
                        .filter(|value| value.get("state").and_then(Value::as_str) == Some("failed"))
                        .count();
                    let pending = paths
                        .iter()
                        .filter(|path| {
                            let state = completed
                                .get(&path.to_string_lossy().to_string())
                                .and_then(|v| v.get("state"))
                                .and_then(Value::as_str)
                                .unwrap_or("queued");
                            !matches!(state, "uploaded" | "skipped")
                        })
                        .count();
                    let (status, summary) = if pending == 0 {
                        ("completed", "全部图片已处理".to_string())
                    } else if cancelled {
                        (
                            "cancelled",
                            format!("用户取消任务，仍有 {} 张未处理", pending),
                        )
                    } else if paused {
                        ("paused", format!("已暂停，剩余 {} 张", pending))
                    } else {
                        (
                            "failed",
                            format!(
                                "有 {} 张未成功处理，其中失败 {} 张；可继续重试",
                                pending, failed
                            ),
                        )
                    };
                    final_payload["completed"] = json!(completed);
                    let _ = database::update_upload_task(
                        task_id,
                        Some(&final_payload),
                        Some(status),
                        Some(&summary),
                    );
                    tx.send(AppEvent::UploadFinished {
                        task_id,
                        payload: final_payload,
                        results: outcomes,
                        summary,
                        status: status.to_string(),
                    });
                }
                Err(error) => {
                    let summary = format!("任务异常：{}", error);
                    let _ = database::update_upload_task(
                        task_id,
                        Some(&final_payload),
                        Some("failed"),
                        Some(&summary),
                    );
                    tx.send(AppEvent::Status(format!("任务 #{} 执行失败：{}", task_id, error)));
                    tx.send(AppEvent::Busy(false));
                }
            }
        });
    }

    pub fn pause_upload(&mut self) {
        if let Some(control) = &self.active_control {
            control.pause();
            if let (Some(id), Some(payload)) = (self.active_task_id, &self.active_task_payload) {
                let _ = database::update_upload_task(
                    id,
                    Some(payload),
                    Some("paused"),
                    Some("暂停请求已发送，当前文件结束后暂停"),
                );
            }
            self.set_status("正在完成当前图片，随后暂停……");
        }
    }

    pub fn resume_upload(&mut self) {
        if let Some(control) = &self.active_control {
            control.resume();
            if let (Some(id), Some(payload)) = (self.active_task_id, &self.active_task_payload) {
                let _ = database::update_upload_task(
                    id,
                    Some(payload),
                    Some("running"),
                    Some("继续上传中"),
                );
            }
            self.set_status("继续上传中……");
        }
    }

    pub fn cancel_upload(&mut self) {
        if let Some(control) = &self.active_control {
            control.cancel();
            self.set_status("正在停止任务（当前正在进行的单张图片请求结束后生效）……");
        }
    }

    pub fn retry_single_file(&mut self, path: PathBuf) {
        self.apply_local_state(
            &ImageNestApp::local_card_key(&path),
            "uploading",
            "正在重试上传",
        );
        self.set_status(format!("正在重试：{}", path.display()));
        if self.active_control.is_some() {
            self.apply_local_state(
                &ImageNestApp::local_card_key(&path),
                "queued",
                "等待当前任务结束后重试",
            );
            return;
        }
        let repo = match self.current_repo() {
            Ok(repo) => repo,
            Err(error) => {
                self.apply_local_state(&ImageNestApp::local_card_key(&path), "failed", &error);
                return;
            }
        };
        if !path.is_file() {
            self.apply_local_state(
                &ImageNestApp::local_card_key(&path),
                "failed",
                "原文件已不存在，无法重试",
            );
            return;
        }
        let token = match self.token_for(&repo) {
            Ok(token) => token,
            Err(error) => {
                self.apply_local_state(&ImageNestApp::local_card_key(&path), "failed", &error);
                return;
            }
        };
        let input = RepositoryInput::from(&repo);
        let key = path.to_string_lossy().to_string();
        let metadata = std::fs::metadata(&path).ok();
        let mut expected = HashMap::new();
        if let Some(metadata) = metadata {
            let mtime = metadata
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            expected.insert(
                key.clone(),
                FileSignature {
                    size: metadata.len(),
                    mtime_ns: mtime,
                },
            );
        }
        let conflict = self.conflict.clone();
        let commit = self.commit_message.clone();
        let subpath = self.remote_subpath.clone();
        let relative_to = if self.local_mode == "folder" {
            self.local_root.clone()
        } else {
            None
        };
        let tx = self.event_tx.clone();
        self.busy = true;
        std::thread::spawn(move || {
            let outcomes = services::upload_paths(
                &input,
                &token,
                &[path.clone()],
                &conflict,
                &commit,
                &subpath,
                relative_to.as_deref(),
                None,
                None,
                1,
                Some(&expected),
            );
            match outcomes {
                Ok(outcomes) if !outcomes.is_empty() => {
                    let (_, state, message) = &outcomes[0];
                    let log_status = if state == "uploaded" { "success" } else { state };
                    let _ = database::add_log(
                        Some(repo.id),
                        "upload",
                        &path.to_string_lossy(),
                        log_status,
                        message,
                    );
                    tx.send(AppEvent::SingleRetry {
                        path: key,
                        state: state.clone(),
                        message: message.clone(),
                    });
                }
                _ => {
                    tx.send(AppEvent::SingleRetry {
                        path: key,
                        state: "failed".to_string(),
                        message: "重试执行异常".to_string(),
                    });
                }
            }
        });
    }

    pub fn retry_failed_uploads(&mut self) {
        let failed: Vec<PathBuf> = self
            .upload_queue_rows
            .iter()
            .filter(|row| row.state == "failed")
            .map(|row| PathBuf::from(&row.path))
            .filter(|path| path.is_file())
            .collect();
        if failed.is_empty() {
            self.set_status("没有可重试的失败任务（请检查原文件是否仍存在）");
            return;
        }
        self.local_files = failed;
        self.local_summary = format!("准备重试 {} 张失败图片", self.local_files.len());
        self.upload_selected();
    }

    pub fn resume_saved_task(&mut self, task_id: i64) {
        if self.active_control.is_some() {
            self.set_status("请先暂停或结束当前任务");
            return;
        }
        let task = match database::get_upload_task(task_id) {
            Ok(Some(task)) => task,
            _ => {
                self.set_status("找不到该上传任务");
                return;
            }
        };
        let repo = match task.repository_id.and_then(|id| self.repos.iter().find(|r| r.id == id).cloned()) {
            Some(repo) => repo,
            None => {
                self.set_status("原仓库配置已删除，无法恢复该任务");
                return;
            }
        };
        let payload = task.payload;
        self.local_files = payload
            .get("paths")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| v.as_str())
                    .map(PathBuf::from)
                    .collect()
            })
            .unwrap_or_default();
        self.local_root = payload
            .get("relative_to")
            .and_then(Value::as_str)
            .map(PathBuf::from);
        self.local_mode = if self.local_root.is_some() {
            "folder".to_string()
        } else {
            "files".to_string()
        };
        if let Some(value) = payload.get("conflict").and_then(Value::as_str) {
            self.conflict = value.to_string();
        }
        if let Some(value) = payload.get("commit_mode").and_then(Value::as_str) {
            self.commit_mode = value.to_string();
        }
        if let Some(value) = payload.get("remote_subpath").and_then(Value::as_str) {
            self.remote_subpath = value.to_string();
        }
        if let Some(value) = payload.get("commit_message").and_then(Value::as_str) {
            self.commit_message = value.to_string();
        }
        if let Some(value) = payload.get("max_workers").and_then(Value::as_u64) {
            self.upload_workers = value.to_string();
        }
        self.local_summary = format!("恢复任务 #{}：{} 张图片", task_id, self.local_files.len());
        let missing = self
            .local_files
            .iter()
            .filter(|path| !path.is_file())
            .count();
        if missing > 0 {
            self.set_status(format!("有 {} 个原文件已不存在，请恢复原文件后再继续", missing));
            return;
        }
        let token = match self.token_for(&repo) {
            Ok(token) => token,
            Err(error) => {
                self.set_status(error);
                return;
            }
        };
        self.start_upload_task(task_id, payload, repo, token);
    }
}
