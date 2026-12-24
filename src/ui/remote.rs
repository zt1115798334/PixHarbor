//! Remote gallery: listing, thumbnails, search/filter/sort, preview and downloads.

use std::path::PathBuf;

use egui::Ui;

use super::app::{AppEvent, ImageNestApp};
use crate::database::{self, RepositoryInput};
use crate::providers::base::RemoteFile;
use crate::services;
use crate::theme as T;
use crate::theme::Icon;

impl ImageNestApp {
    pub fn remote_panel_ui(&mut self, ui: &mut Ui) {
        T::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    T::section_title(ui, "远程图片库", 18.0);
                    T::subtitle(ui, "浏览仓库中的图片，支持搜索、格式筛选、排序、预览和下载。");
                });
                ui.add_space((ui.available_width() - 260.0).max(0.0));
                if T::secondary_button(ui, &format!("{} 读取远程图片", Icon::REFRESH)) {
                    self.load_remote();
                }
                if T::secondary_button(ui, &format!("{} 批量下载", Icon::DOWNLOAD)) {
                    self.download_remote_all();
                }
            });
            ui.horizontal_wrapped(|ui| {
                T::field_readonly(
                    ui,
                    "远程图片下载到本地目录",
                    &mut self.download_folder,
                    360.0,
                    "",
                );
                if T::secondary_button(ui, &format!("{} 选择下载目录", Icon::FOLDER)) {
                    if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                        self.download_folder = folder.to_string_lossy().to_string();
                        self.save_preferences();
                        self.set_status(format!("下载目录已设置：{}", self.download_folder));
                    }
                }
                T::dropdown(
                    ui,
                    "下载同名文件",
                    &mut self.download_conflict,
                    &[
                        ("skip", "跳过本地文件"),
                        ("rename", "自动重命名"),
                        ("overwrite", "覆盖本地文件"),
                    ],
                    180.0,
                );
                T::dropdown(
                    ui,
                    "下载并发",
                    &mut self.download_workers,
                    &[
                        ("1", "1 线程"),
                        ("2", "2 线程"),
                        ("3", "3 线程"),
                        ("4", "4 线程"),
                        ("6", "6 线程"),
                        ("8", "8 线程"),
                    ],
                    130.0,
                );
            });
            if self.download_conflict == "overwrite" {
                ui.checkbox(&mut self.confirm_download_overwrite, "我确认覆盖本地同名文件");
            }
            ui.horizontal_wrapped(|ui| {
                if T::field(
                    ui,
                    "搜索图片名称或路径",
                    &mut self.remote_search,
                    280.0,
                    false,
                    "",
                )
                .changed()
                {
                    self.remote_shown = self.remote_page_size();
                }
                if T::dropdown(
                    ui,
                    "格式",
                    &mut self.remote_type,
                    &[
                        ("all", "全部格式"),
                        ("jpg", "JPG"),
                        ("png", "PNG"),
                        ("webp", "WEBP"),
                        ("gif", "GIF"),
                        ("other", "其他"),
                    ],
                    130.0,
                )
                .changed()
                {
                    self.remote_shown = self.remote_page_size();
                }
                if T::dropdown(
                    ui,
                    "排序",
                    &mut self.remote_sort,
                    &[
                        ("name_asc", "名称升序"),
                        ("name_desc", "名称降序"),
                        ("size_desc", "文件最大优先"),
                        ("size_asc", "文件最小优先"),
                    ],
                    150.0,
                )
                .changed()
                {
                    self.remote_shown = self.remote_page_size();
                }
                T::muted(ui, &self.remote_count);
            });
            if self.remote_loading {
                T::card_styled(
                    ui,
                    0.0,
                    T::RADIUS_CONTROL,
                    T::ORANGE_SOFT,
                    T::ORANGE_SOFT,
                    |ui| {
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.add_space(10.0);
                            ui.add(egui::Spinner::new().size(20.0).color(T::ORANGE));
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&self.remote_loading_text)
                                        .size(12.0)
                                        .color(T::ORANGE_DARK),
                                ),
                            );
                        });
                        ui.add_space(4.0);
                    },
                );
            }
            if self.download_progress_visible {
                egui::Frame {
                    inner_margin: egui::Margin::symmetric(14.0, 12.0),
                    rounding: egui::Rounding::same(T::RADIUS_CONTROL),
                    fill: T::SURFACE_SOFT,
                    stroke: egui::Stroke::new(1.0_f32, T::BORDER),
                    ..Default::default()
                }
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(Icon::DOWNLOAD)
                                    .size(18.0)
                                    .color(T::ORANGE),
                            ),
                        );
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&self.download_text)
                                    .size(12.0)
                                    .color(T::TEXT_SECONDARY),
                            ),
                        );
                    });
                    ui.add(
                        egui::ProgressBar::new(self.download_bar)
                            .desired_width(ui.available_width())
                            .fill(T::ORANGE),
                    );
                });
            }
            if !self.remote_gallery_loaded {
                T::muted(ui, "尚未读取远程图片。点击“读取远程图片”开始浏览。");
            } else {
                self.remote_gallery_ui(ui);
            }
        });
    }

    fn remote_gallery_ui(&mut self, ui: &mut Ui) {
        let query = self.remote_search.trim().to_lowercase();
        let mut items: Vec<RemoteFile> = self.remote_items.clone();
        items.retain(|item| {
            let suffix = std::path::Path::new(&item.name)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let kind = if matches!(suffix.as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif") {
                suffix.as_str()
            } else {
                "other"
            };
            let selected = if self.remote_type.is_empty() {
                "all"
            } else {
                self.remote_type.as_str()
            };
            let type_ok = selected == "all"
                || (selected == "jpg" && (kind == "jpg" || kind == "jpeg"))
                || (selected == "other" && kind == "other")
                || kind == selected;
            let search_ok = query.is_empty()
                || item.name.to_lowercase().contains(&query)
                || item.path.to_lowercase().contains(&query);
            type_ok && search_ok
        });
        match self.remote_sort.as_str() {
            "name_desc" => items.sort_by(|a, b| b.name.to_lowercase().cmp(&a.name.to_lowercase())),
            "size_desc" => items.sort_by(|a, b| b.size.cmp(&a.size)),
            "size_asc" => items.sort_by(|a, b| a.size.cmp(&b.size)),
            _ => items.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
        }
        let shown_count = self.remote_shown.min(items.len());
        self.remote_count = format!(
            "显示 {} / 共 {} 张",
            shown_count,
            self.remote_items.len()
        );
        let more = shown_count < items.len();
        if items.is_empty() {
            T::muted(ui, "没有匹配的图片，请调整搜索关键词或格式筛选。");
        } else {
            ui.horizontal_wrapped(|ui| {
                for item in items.iter().take(shown_count) {
                    let texture = self.remote_textures.get(&item.path).cloned();
                    let state = self
                        .remote_card_states
                        .get(&item.path)
                        .cloned()
                        .unwrap_or_default();
                    let badge = match state.as_str() {
                        "downloading" => "下载中……",
                        "downloaded" => "已下载",
                        "skipped" => "已跳过",
                        "failed" => "下载失败",
                        _ => "",
                    };
                    let has_error = self
                        .remote_cache
                        .get(&item.path)
                        .and_then(|entry| entry.error.as_ref())
                        .is_some();
                    ui.allocate_ui(egui::vec2(220.0, 282.0), |ui| {
                    T::card_styled(
                        ui,
                        10.0,
                        T::RADIUS_CONTROL,
                        T::SURFACE,
                        T::BORDER,
                        |ui| {
                            ui.vertical(|ui| {
                            ui.set_width(200.0);
                            ui.spacing_mut().item_spacing.y = 2.0;
                            let rect = egui::Rect::from_min_size(
                                ui.cursor().min,
                                egui::vec2(180.0, 120.0),
                            );
                            ui.allocate_rect(rect, egui::Sense::hover());
                            if let Some(texture) = texture {
                                ui.put(
                                    rect,
                                    egui::Image::new(&texture)
                                        .fit_to_exact_size(egui::vec2(180.0, 120.0))
                                        .maintain_aspect_ratio(true), // BoxFit.CONTAIN
                                );
                            } else {
                                ui.painter().rect_filled(
                                    rect,
                                    T::RADIUS_CONTROL,
                                    T::SURFACE_SOFT,
                                );
                                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rect), |ui| {
                                    ui.centered_and_justified(|ui| {
                                        ui.vertical_centered(|ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(
                                                        if has_error { Icon::BROKEN_IMAGE } else { Icon::IMAGE },
                                                    )
                                                    .size(32.0)
                                                    .color(T::TEXT_MUTED),
                                                ),
                                            );
                                            T::muted(ui, if has_error {
                                                "缩略图不可用"
                                            } else {
                                                "缩略图生成中……"
                                            });
                                        });
                                    });
                                });
                            }
                            ui.add_space(3.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&item.name)
                                        .size(12.0)
                                        .strong()
                                        .color(T::TEXT_PRIMARY),
                                )
                                .truncate(),
                            );
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(T::format_bytes(Some(item.size)))
                                        .size(11.0)
                                        .color(T::TEXT_SECONDARY),
                                ),
                            );
                            if !badge.is_empty() {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(badge)
                                            .size(10.0)
                                            .color(T::state_color(&state)),
                                    ),
                                );
                            }
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&item.path)
                                        .size(10.0)
                                        .color(T::TEXT_MUTED),
                                )
                                .truncate(),
                            );
                            ui.horizontal(|ui| {
                                ui.add_space(ui.available_width());
                                if T::icon_button(ui, Icon::PREVIEW, "查看大图") {
                                    self.preview_image(item.clone());
                                }
                                if T::icon_button(ui, Icon::DOWNLOAD, "下载") {
                                    self.download_single(item.clone());
                                }
                            });
                            });
                        },
                    );
                    });
                }
            });
        }
        if more
            && T::text_button(
                ui,
                &format!("加载更多远程图片（已显示 {}/{}）", shown_count, items.len()),
            )
        {
            self.remote_shown += self.remote_page_size();
        }
    }

    pub fn load_remote(&mut self) {
        let repo = match self.current_repo() {
            Ok(repo) => repo,
            Err(error) => {
                self.set_status(format!("读取失败：{}", error));
                return;
            }
        };
        let token = match self.token_for(&repo) {
            Ok(token) => token,
            Err(error) => {
                self.set_status(format!("读取失败：{}", error));
                return;
            }
        };
        self.remote_loading = true;
        self.remote_load_button_disabled_hint();
        self.busy = true;
        let input = RepositoryInput::from(&repo);
        let tx = self.event_tx.clone();
        let listing_token = token.clone();
        std::thread::spawn(move || {
            match services::remote_images(&input, &listing_token) {
                Ok(items) => {
                    tx.send(AppEvent::RemoteList { items: items.clone() });
                    let tx2 = tx.clone();
                    let sink = tx.clone();
                    let cache_root = crate::config::app_cache_dir();
                    std::thread::spawn(move || {
                        let result = services::cache_remote_thumbnails(
                            &input,
                            &token,
                            &items,
                            &cache_root,
                            Some(&sink),
                            4,
                        );
                        let failed = result.values().filter(|entry| entry.error.is_some()).count();
                        tx2.send(AppEvent::RemoteDone {
                            count: items.len(),
                            failed,
                        });
                    });
                }
                Err(error) => {
                    tx.send(AppEvent::Status(format!("读取失败：{}", error)));
                    tx.send(AppEvent::Busy(false));
                }
            }
        });
    }

    fn remote_load_button_disabled_hint(&mut self) {
        self.remote_loading_text = "正在读取远程图片列表……".to_string();
    }

    pub fn preview_image(&mut self, item: RemoteFile) {
        let repo = match self.current_repo() {
            Ok(repo) => repo,
            Err(error) => {
                self.set_status(format!("预览失败：{}", error));
                return;
            }
        };
        let token = match self.token_for(&repo) {
            Ok(token) => token,
            Err(error) => {
                self.set_status(format!("预览失败：{}", error));
                return;
            }
        };
        let input = RepositoryInput::from(&repo);
        let tx = self.event_tx.clone();
        std::thread::spawn(move || {
            let cache_root = crate::config::app_cache_dir();
            let cached = services::cache_remote_thumbnails(
                &input,
                &token,
                &[item.clone()],
                &cache_root,
                None,
                1,
            );
            let original = cached
                .get(&item.path)
                .and_then(|entry| entry.original.clone())
                .filter(|path| PathBuf::from(path).is_file());
            if let Some(path) = original {
                tx.send(AppEvent::PreviewReady {
                    name: item.name,
                    path: PathBuf::from(path),
                });
                return;
            }
            // The thumbnail cache may outlive a cleaned original; re-download
            // that single file on demand instead of failing the preview.
            let preview = (|| -> Result<PathBuf, String> {
                let mut provider = crate::providers::create_provider(&input, &token)
                    .map_err(|e| e.message)?;
                let (content, _) = provider.get_file(&item.path).map_err(|e| e.message)?;
                let (original, _) =
                    crate::image_cache::save_remote_image(&content, &item.path, &cache_root)?;
                Ok(original)
            })();
            match preview {
                Ok(original) => tx.send(AppEvent::PreviewReady {
                    name: item.name,
                    path: original,
                }),
                Err(message) => tx.send(AppEvent::PreviewFailed { message }),
            }
        });
    }

    pub fn download_single(&mut self, item: RemoteFile) {
        if self.download_folder.trim().is_empty() {
            self.set_status("请先选择独立的下载目录");
            return;
        }
        if self.download_conflict == "overwrite" && !self.confirm_download_overwrite {
            self.set_status("覆盖模式会替换本地同名文件，请先勾选覆盖确认");
            return;
        }
        let repo = match self.current_repo() {
            Ok(repo) => repo,
            Err(error) => {
                self.set_status(format!("下载失败：{}", error));
                return;
            }
        };
        let token = match self.token_for(&repo) {
            Ok(token) => token,
            Err(error) => {
                self.set_status(format!("下载失败：{}", error));
                return;
            }
        };
        self.remote_card_states
            .insert(item.path.clone(), "downloading".to_string());
        self.download_text = format!("正在下载：{}", item.name);
        self.download_progress_visible = true;
        let input = RepositoryInput::from(&repo);
        let target = self.download_folder.clone();
        let conflict = self.download_conflict.clone();
        let tx = self.event_tx.clone();
        let path = item.path.clone();
        self.busy = true;
        std::thread::spawn(move || {
            let outcome = services::download_one(&input, &token, &path, &target, &conflict);
            let (state, message) = match outcome {
                Ok(None) => (
                    "skipped".to_string(),
                    "本地同名文件已存在，按策略跳过".to_string(),
                ),
                Ok(Some(destination)) => (
                    "downloaded".to_string(),
                    destination.to_string_lossy().to_string(),
                ),
                Err(error) => ("failed".to_string(), error),
            };
            let log_state = if state == "downloaded" {
                "success"
            } else {
                state.as_str()
            };
            let _ = database::add_log(Some(repo.id), "download", &path, log_state, &message);
            tx.send(AppEvent::Download {
                path: path.clone(),
                state: state.clone(),
                message: message.clone(),
                done: 1,
                total: 1,
            });
            tx.send(AppEvent::Status(message));
            tx.send(AppEvent::Busy(false));
        });
    }

    pub fn download_remote_all(&mut self) {
        if self.download_folder.trim().is_empty() {
            self.set_status("请先选择独立的下载目录");
            return;
        }
        if self.remote_items.is_empty() {
            self.set_status("请先读取远程图片");
            return;
        }
        if self.download_conflict == "overwrite" && !self.confirm_download_overwrite {
            self.set_status("覆盖模式会替换本地同名文件，请先勾选覆盖确认");
            return;
        }
        self.save_preferences();
        let repo = match self.current_repo() {
            Ok(repo) => repo,
            Err(error) => {
                self.set_status(format!("下载失败：{}", error));
                return;
            }
        };
        let token = match self.token_for(&repo) {
            Ok(token) => token,
            Err(error) => {
                self.set_status(format!("下载失败：{}", error));
                return;
            }
        };
        let input = RepositoryInput::from(&repo);
        let target = self.download_folder.clone();
        let conflict = self.download_conflict.clone();
        let items = self.remote_items.clone();
        let workers = self.download_workers.parse::<usize>().unwrap_or(4);
        let tx = self.event_tx.clone();
        let sink = tx.clone();
        self.download_text = format!("正在下载 0/{}", items.len());
        self.download_bar = 0.0;
        self.download_progress_visible = true;
        self.busy = true;
        std::thread::spawn(move || {
            let results = services::download_all(
                &input,
                &token,
                &target,
                &items,
                &conflict,
                workers,
                Some(&sink),
            );
            let mut counts = std::collections::HashMap::new();
            for (path, state, message) in &results {
                *counts.entry(state.clone()).or_insert(0usize) += 1;
                let log_state = if state == "downloaded" {
                    "success"
                } else {
                    state.as_str()
                };
                let _ = database::add_log(Some(repo.id), "download", path, log_state, message);
            }
            let summary = format!(
                "批量下载完成：成功 {}，跳过 {}，失败 {}",
                *counts.get("downloaded").unwrap_or(&0),
                *counts.get("skipped").unwrap_or(&0),
                *counts.get("failed").unwrap_or(&0)
            );
            tx.send(AppEvent::DownloadDone { summary });
        });
    }
}
