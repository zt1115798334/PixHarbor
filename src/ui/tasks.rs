//! Task center: live upload queue, pause/resume/cancel, saved task history.

use egui::Ui;

use super::app::ImageNestApp;
use crate::database::{self, UploadTaskRow};
use crate::theme as T;
use crate::theme::Icon;

impl ImageNestApp {
    pub fn task_panel_ui(&mut self, ui: &mut Ui) {
        T::card(ui, |ui| {
            ui.horizontal(|ui| {
                T::section_title(ui, "任务中心", 20.0);
                ui.add_space(ui.available_width() - 160.0);
                T::muted(ui, "独立查看任务状态与处理进度");
            });
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&self.status)
                        .size(12.0)
                        .color(T::TEXT_SECONDARY),
                ),
            );
            self.upload_queue_ui(ui);
            ui.horizontal_wrapped(|ui| {
                let active = self.active_control.is_some();
                if T::secondary_button(ui, &format!("{} 暂停上传", Icon::PAUSE)) {
                    self.pause_upload();
                }
                if T::secondary_button(ui, &format!("{} 继续上传", Icon::PLAY)) {
                    self.resume_upload();
                }
                if T::secondary_button(ui, &format!("{} 取消任务", Icon::CANCEL)) {
                    self.cancel_upload();
                }
                let _ = active;
            });
            if !self.upload_details.is_empty() {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&self.upload_details)
                            .size(12.0)
                            .color(T::TEXT_SECONDARY),
                    ),
                );
            }
            let has_failed = self
                .upload_queue_rows
                .iter()
                .any(|row| row.state == "failed");
            if has_failed && T::secondary_button(ui, &format!("{} 重试失败任务", Icon::REFRESH)) {
                self.retry_failed_uploads();
            }
            ui.separator();
            T::section_title(ui, "历史上传任务", 14.0);
            egui::ScrollArea::vertical()
                .id_salt("saved-tasks")
                .max_height(520.0)
                .show(ui, |ui| self.saved_tasks_ui(ui));
        });
    }

    fn upload_queue_ui(&mut self, ui: &mut Ui) {
        if self.upload_queue_rows.is_empty() {
            return;
        }
        ui.horizontal(|ui| {
            ui.add(
                egui::Label::new(
                    egui::RichText::new("上传任务队列")
                        .size(13.0)
                        .strong()
                        .color(T::TEXT_PRIMARY),
                ),
            );
            if T::icon_button(
                ui,
                if self.queue_expanded { Icon::EXPAND_LESS } else { Icon::EXPAND_MORE },
                if self.queue_expanded { "收起上传任务队列" } else { "展开上传任务队列" },
            ) {
                self.queue_expanded = !self.queue_expanded;
            }
        });
        let mut counts = std::collections::HashMap::new();
        for row in &self.upload_queue_rows {
            *counts.entry(row.state.clone()).or_insert(0usize) += 1;
        }
        let get = |key: &str| *counts.get(key).unwrap_or(&0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(format!(
                    "上传任务队列  ·  共 {} 项  ·  排队 {}  ·  上传中 {}  ·  成功 {}  ·  跳过 {}  ·  失败 {}",
                    self.upload_queue_rows.len(),
                    get("queued"),
                    get("uploading"),
                    get("uploaded"),
                    get("skipped"),
                    get("failed")
                ))
                .size(13.0)
                .strong()
                .color(T::TEXT_PRIMARY),
            ),
        );
        if self.queue_expanded {
            T::soft_panel(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("upload-queue")
                    .max_height(280.0)
                    .show(ui, |ui| {
                        for row in &self.upload_queue_rows {
                            let name = std::path::Path::new(&row.path)
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_default();
                            let info = if row.message.is_empty() {
                                T::state_label(&row.state).to_string()
                            } else {
                                format!("{} · {}", T::state_label(&row.state), row.message)
                            };
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new("●")
                                            .size(9.0)
                                            .color(T::state_color(&row.state)),
                                    ),
                                );
                                ui.vertical(|ui| {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(&name)
                                                .size(12.0)
                                                .color(T::TEXT_PRIMARY),
                                        )
                                        .truncate(),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(&info)
                                                .size(10.0)
                                                .color(T::state_color(&row.state)),
                                        )
                                        .truncate(),
                                    );
                                });
                            });
                        }
                    });
            });
        }
    }

    fn saved_tasks_ui(&mut self, ui: &mut Ui) {
        let tasks: Vec<UploadTaskRow> = self.tasks.clone();
        if tasks.is_empty() {
            T::muted(ui, "暂无历史上传任务");
            return;
        }
        for task in tasks {
            let selected = self.selected_saved_task_id == Some(task.id);
            let can_resume = matches!(task.status.as_str(), "paused" | "failed" | "queued");
            let accent = if selected { T::ORANGE } else { T::BORDER };
            let frame = egui::Frame {
                inner_margin: egui::Margin::same(12.0),
                rounding: egui::Rounding::same(T::RADIUS_CONTROL),
                fill: if selected { T::ORANGE_SOFT } else { T::SURFACE },
                stroke: egui::Stroke::new(1.0_f32, accent),
                ..Default::default()
            };
            let response = frame.show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(format!(
                                    "任务 #{} · {}",
                                    task.id,
                                    task_state_label(&task)
                                ))
                                .strong()
                                .color(T::TEXT_PRIMARY),
                            ),
                        );
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&task.summary)
                                    .size(11.0)
                                    .color(T::TEXT_SECONDARY),
                            ),
                        );
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&task.created_at)
                                    .size(10.0)
                                    .color(T::TEXT_MUTED),
                            ),
                        );
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(if selected {
                                    "已在上传队列中显示"
                                } else {
                                    "点击任务查看上传队列"
                                })
                                .size(10.0)
                                .color(accent),
                            ),
                        );
                    });
                    if T::secondary_button_enabled(
                        ui,
                        "继续 / 重试",
                        can_resume && self.active_control.is_none(),
                    ) {
                        self.resume_saved_task(task.id);
                    }
                });
            });
            if response.response.clicked() {
                self.load_saved_task_in_queue(task.id);
            }
        }
    }

    pub fn load_saved_task_in_queue(&mut self, task_id: i64) {
        if self.active_control.is_some() {
            self.set_status("当前有上传任务正在进行，请先完成或暂停后再查看历史任务队列");
            return;
        }
        let task = match database::get_upload_task(task_id) {
            Ok(Some(task)) => task,
            _ => {
                self.set_status("找不到该上传任务");
                return;
            }
        };
        let payload = task.payload.clone();
        let completed = payload.get("completed").cloned().unwrap_or_default();
        let rows = payload
            .get("paths")
            .and_then(serde_json::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|value| value.as_str())
                    .map(|path| super::app::QueueRow {
                        path: path.to_string(),
                        state: completed
                            .get(path)
                            .or_else(|| {
                                completed.get(&std::path::Path::new(path).to_string_lossy().to_string())
                            })
                            .and_then(|v| v.get("state"))
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("queued")
                            .to_string(),
                        message: completed
                            .get(path)
                            .or_else(|| {
                                completed.get(&std::path::Path::new(path).to_string_lossy().to_string())
                            })
                            .and_then(|v| v.get("message"))
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("等待上传")
                            .to_string(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.upload_queue_rows = rows;
        self.selected_saved_task_id = Some(task_id);
        self.queue_expanded = true;
        self.upload_progress_visible = false;
        self.upload_progress = 0.0;
        self.set_status(format!(
            "任务 #{}（{}）已载入上传队列：共 {} 项",
            task_id,
            task_state_label(&task),
            self.upload_queue_rows.len()
        ));
        self.refresh_tasks();
    }
}

fn task_state_label(task: &UploadTaskRow) -> String {
    match task.status.as_str() {
        "queued" => "等待执行".to_string(),
        "running" => "正在执行".to_string(),
        "paused" => "已暂停".to_string(),
        "completed" => "已完成".to_string(),
        "failed" => "失败".to_string(),
        "cancelled" => "已取消".to_string(),
        other => other.to_string(),
    }
}
