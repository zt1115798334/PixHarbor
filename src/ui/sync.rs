//! Sync diff panel: compare local and remote by SHA-256 and sync selections.

use std::path::PathBuf;

use egui::Ui;

use super::app::{AppEvent, ImageNestApp};
use crate::database::{self, RepositoryInput};
use crate::services::{self, CompareRow};
use crate::theme as T;
use crate::theme::Icon;

impl ImageNestApp {
    pub fn sync_panel_ui(&mut self, ui: &mut Ui) {
        T::card(ui, |ui| {
            T::section_title(ui, "同步差异", 18.0);
            T::subtitle(ui, "按文件内容 SHA-256 比较本地和远程图片，不会自动删除任何文件。");
            ui.horizontal_wrapped(|ui| {
                if T::secondary_button(ui, &format!("{} 比较本地与远程内容", Icon::COMPARE)) {
                    self.sync_preview();
                }
                let uploads = self
                    .sync_rows
                    .iter()
                    .filter(|row| self.sync_selected.contains(&row.path) && row.action == "upload")
                    .count();
                let downloads = self
                    .sync_rows
                    .iter()
                    .filter(|row| self.sync_selected.contains(&row.path) && row.action == "download")
                    .count();
                if T::primary_button_enabled(
                    ui,
                    &format!("{} 上传选中项", Icon::CLOUD_UPLOAD),
                    uploads > 0,
                ) {
                    self.sync_upload_selected();
                }
                if T::secondary_button_enabled(
                    ui,
                    &format!("{} 下载选中项", Icon::DOWNLOAD),
                    downloads > 0,
                ) {
                    self.sync_download_selected();
                }
            });
            T::muted(ui, &self.sync_summary);
            egui::Frame {
                inner_margin: egui::Margin::same(8.0),
                rounding: egui::Rounding::same(T::RADIUS_CONTROL),
                fill: T::SURFACE_SOFT,
                stroke: egui::Stroke::new(1.0_f32, T::BORDER),
                ..Default::default()
            }
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("sync-results")
                    .max_height(430.0)
                    .show(ui, |ui| {
                        let rows: Vec<CompareRow> = self.sync_rows.clone();
                        for row in rows {
                            let actionable = matches!(row.status.as_str(), "local_only" | "remote_only");
                            let mut checked = self.sync_selected.contains(&row.path);
                            ui.horizontal(|ui| {
                                let response = ui.add_enabled(actionable, egui::Checkbox::new(&mut checked, ""));
                                if response.changed() {
                                    self.update_sync_selection(&row.path, checked);
                                }
                                ui.vertical(|ui| {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(format!(
                                                "{}  |  {}",
                                                sync_status_label(&row.status),
                                                row.path
                                            ))
                                            .size(12.0)
                                            .strong()
                                            .color(T::TEXT_PRIMARY),
                                        )
                                        .truncate(),
                                    );
                                    let mut details = format!(
                                        "本地：{} bytes  |  远程：{} bytes",
                                        row.local_size
                                            .map(|v| v.to_string())
                                            .unwrap_or_else(|| "-".to_string()),
                                        row.remote_size
                                            .map(|v| v.to_string())
                                            .unwrap_or_else(|| "-".to_string())
                                    );
                                    if let Some(error) = &row.error {
                                        details.push_str(&format!("  |  {}", error));
                                    }
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(&details)
                                                .size(11.0)
                                                .color(T::TEXT_SECONDARY),
                                        )
                                        .truncate(),
                                    );
                                });
                            });
                        }
                    });
            });
            if !self.sync_preview_text.is_empty() {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&self.sync_preview_text)
                            .size(12.0)
                            .color(T::TEXT_SECONDARY),
                    ),
                );
            }
        });
    }

    pub fn update_sync_selection(&mut self, path: &str, checked: bool) {
        if checked {
            self.sync_selected.insert(path.to_string());
        } else {
            self.sync_selected.remove(path);
        }
        let selected: Vec<&CompareRow> = self
            .sync_rows
            .iter()
            .filter(|row| self.sync_selected.contains(&row.path))
            .collect();
        let uploads = selected.iter().filter(|row| row.action == "upload").count();
        let downloads = selected.iter().filter(|row| row.action == "download").count();
        self.sync_summary = format!(
            "已勾选 {} 项：上传 {}，下载 {}（内容不同/比对失败的项目不会自动同步）",
            selected.len(),
            uploads,
            downloads
        );
    }

    pub fn sync_preview(&mut self) {
        if self.local_folder.trim().is_empty() {
            self.sync_preview_text = "请先选择本地目录".to_string();
            self.set_status("同步比较失败：请先选择本地目录");
            return;
        }
        if self.remote_items.is_empty() {
            self.sync_preview_text = "请先读取远程图片".to_string();
            self.set_status("同步比较失败：请先读取远程图片");
            return;
        }
        let repo = match self.current_repo() {
            Ok(repo) => repo,
            Err(error) => {
                self.sync_preview_text = format!("比较失败：{}", error);
                return;
            }
        };
        let token = match self.token_for(&repo) {
            Ok(token) => token,
            Err(error) => {
                self.sync_preview_text = format!("比较失败：{}", error);
                return;
            }
        };
        let input = RepositoryInput::from(&repo);
        let local_root = self.local_folder.clone();
        let items = self.remote_items.clone();
        let tx = self.event_tx.clone();
        self.busy = true;
        std::thread::spawn(move || {
            let result = services::compare_folders(&input, &token, &local_root, &items);
            match result {
                Ok(rows) => {
                    let mut summary = Vec::new();
                    for (status, label) in [
                        ("local_only", "仅本地 · 可上传"),
                        ("remote_only", "仅远程 · 可下载"),
                        ("same", "内容一致"),
                        ("different", "内容不同 · 需要人工确认"),
                        ("error", "比对失败 · 暂不可同步"),
                    ] {
                        let count = rows.iter().filter(|row| row.status == status).count();
                        if count > 0 {
                            summary.push(format!("{} {}", label, count));
                        }
                    }
                    let text = if rows.is_empty() {
                        "两端没有图片文件".to_string()
                    } else {
                        format!("比较完成：{}", summary.join("；"))
                    };
                    tx.send(AppEvent::SyncPreview {
                        rows,
                        text,
                        status: "差异分析完成：仅本地和仅远程项目可勾选执行".to_string(),
                    });
                }
                Err(error) => {
                    tx.send(AppEvent::SyncPreview {
                        rows: Vec::new(),
                        text: format!("比较失败：{}", error),
                        status: format!("同步比较失败：{}", error),
                    });
                }
            }
        });
    }

    pub fn sync_upload_selected(&mut self) {
        let selected: Vec<CompareRow> = self
            .sync_rows
            .iter()
            .filter(|row| self.sync_selected.contains(&row.path) && row.action == "upload")
            .cloned()
            .collect();
        if selected.is_empty() {
            self.set_status("请先勾选仅本地的图片");
            return;
        }
        if self.conflict == "overwrite" && !self.confirm_overwrite {
            self.set_status("覆盖远程文件需要先勾选覆盖确认");
            return;
        }
        let root = PathBuf::from(&self.local_folder)
            .canonicalize()
            .unwrap_or_else(|_| PathBuf::from(&self.local_folder));
        let paths: Vec<PathBuf> = selected
            .iter()
            .map(|row| root.join(&row.path))
            .map(|path| path.canonicalize().unwrap_or(path))
            .collect();
        let missing = paths.iter().filter(|path| !path.is_file()).count();
        if missing > 0 {
            self.set_status("部分本地文件已不存在或路径异常，请重新比较");
            return;
        }
        self.local_root = Some(root);
        self.local_mode = "folder".to_string();
        self.local_files = paths;
        self.local_summary = format!("同步待上传 {} 张图片", self.local_files.len());
        self.upload_selected();
    }

    pub fn sync_download_selected(&mut self) {
        let selected: Vec<CompareRow> = self
            .sync_rows
            .iter()
            .filter(|row| self.sync_selected.contains(&row.path) && row.action == "download")
            .cloned()
            .collect();
        if selected.is_empty() {
            self.set_status("请先勾选仅远程的图片");
            return;
        }
        if self.download_folder.trim().is_empty() {
            self.set_status("请先设置独立的下载目录");
            return;
        }
        if self.download_conflict == "overwrite" && !self.confirm_download_overwrite {
            self.set_status("覆盖本地文件需要先勾选覆盖确认");
            return;
        }
        let selected_paths: std::collections::HashSet<String> =
            selected.iter().map(|row| row.path.clone()).collect();
        let items: Vec<crate::providers::base::RemoteFile> = self
            .remote_items
            .iter()
            .filter(|item| {
                selected_paths.iter().any(|path| {
                    item.path == *path || item.path.ends_with(&format!("/{}", path))
                })
            })
            .cloned()
            .collect();
        if items.len() != selected.len() {
            self.set_status("远程文件列表已变化，请重新读取远程图片并比较");
            return;
        }
        let repo = match self.current_repo() {
            Ok(repo) => repo,
            Err(error) => {
                self.set_status(format!("同步下载失败：{}", error));
                return;
            }
        };
        let token = match self.token_for(&repo) {
            Ok(token) => token,
            Err(error) => {
                self.set_status(format!("同步下载失败：{}", error));
                return;
            }
        };
        let input = RepositoryInput::from(&repo);
        let target = self.download_folder.clone();
        let conflict = self.download_conflict.clone();
        let workers = self.download_workers.parse::<usize>().unwrap_or(4);
        let tx = self.event_tx.clone();
        self.busy = true;
        std::thread::spawn(move || {
            let results = services::download_all(&input, &token, &target, &items, &conflict, workers, None);
            let mut counts = std::collections::HashMap::new();
            for (path, state, message) in &results {
                *counts.entry(state.clone()).or_insert(0usize) += 1;
                let log_state = if state == "sync_download" || state == "downloaded" {
                    "success"
                } else {
                    state.as_str()
                };
                let _ = database::add_log(Some(repo.id), "sync_download", path, log_state, message);
            }
            let summary = format!(
                "选中项下载完成：成功 {}，跳过 {}，失败 {}",
                *counts.get("downloaded").unwrap_or(&0),
                *counts.get("skipped").unwrap_or(&0),
                *counts.get("failed").unwrap_or(&0)
            );
            tx.send(AppEvent::DownloadDone { summary });
        });
        self.sync_selected.clear();
        self.sync_summary = "请勾选需要上传或下载的项目；内容不同的文件需先人工确认。".to_string();
    }
}

fn sync_status_label(status: &str) -> String {
    match status {
        "local_only" => "仅本地 · 可上传".to_string(),
        "remote_only" => "仅远程 · 可下载".to_string(),
        "same" => "内容一致".to_string(),
        "different" => "内容不同 · 需要人工确认".to_string(),
        "error" => "比对失败 · 暂不可同步".to_string(),
        _ => status.to_string(),
    }
}
