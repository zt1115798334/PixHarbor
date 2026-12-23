//! Repository configuration page and operation history page.

use egui::Ui;

use super::app::ImageNestApp;
use crate::database::{self, RepositoryInput};
use crate::security;
use crate::services;
use crate::theme as T;


impl ImageNestApp {
    pub fn repo_page_ui(&mut self, ui: &mut Ui) {
        T::heading(ui, "仓库配置", 30.0);
        T::subtitle(ui, "管理 GitHub 与 Gitee 仓库连接，访问令牌安全保存在系统凭据库。");
        T::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                T::dropdown(
                    ui,
                    "平台",
                    &mut self.form.platform,
                    &[("github", "GitHub"), ("gitee", "Gitee")],
                    160.0,
                );
                T::field(
                    ui,
                    "Owner / 用户名",
                    &mut self.form.owner,
                    220.0,
                    false,
                    "",
                );
                T::field(
                    ui,
                    "仓库名称",
                    &mut self.form.repo,
                    220.0,
                    false,
                    "",
                );
                T::field(
                    ui,
                    "分支（留空自动使用默认分支）",
                    &mut self.form.branch,
                    240.0,
                    false,
                    "例如 main、master；留空自动检测",
                );
            });
            ui.horizontal_wrapped(|ui| {
                T::field(
                    ui,
                    "显示名称",
                    &mut self.form.name,
                    220.0,
                    false,
                    "",
                );
                T::field(
                    ui,
                    "图片根目录",
                    &mut self.form.base_path,
                    220.0,
                    false,
                    "",
                );
            });
            let width = ui.available_width() - 20.0;
            T::field_password(
                ui,
                "访问令牌（不会保存到普通配置文件）",
                &mut self.form.token,
                width,
                "",
                &mut self.form.token_revealed,
            );
            ui.horizontal_wrapped(|ui| {
                if T::primary_button(ui, "保存仓库") {
                    self.save_repo();
                }
                if T::secondary_button(ui, "测试连接") {
                    self.test_repo();
                }
                if T::text_button(ui, "清空") {
                    self.clear_repo_form();
                }
            });
            if !self.form.message.is_empty() {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&self.form.message)
                            .size(12.0)
                            .color(T::TEXT_SECONDARY),
                    ),
                );
            }
        });
        T::card_styled(
            ui,
            22.0,
            T::RADIUS_CARD,
            T::SURFACE,
            T::BORDER,
            |ui| {
            T::section_title(ui, "已配置仓库", 18.0);
            ui.separator();
            let repos = self.repos.clone();
            for repo in repos {
                T::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&repo.name)
                                        .strong()
                                        .color(T::TEXT_PRIMARY),
                                ),
                            );
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(format!(
                                        "{} · {}/{} · {} · {}",
                                        repo.platform,
                                        repo.owner,
                                        repo.repo,
                                        repo.branch,
                                        repo.base_path
                                    ))
                                    .size(12.0)
                                    .color(T::TEXT_SECONDARY),
                                ),
                            );
                        });
                        ui.add_space((ui.available_width() - 130.0).max(0.0));
                        if T::secondary_button(ui, "删除配置") {
                            self.confirm_remove_repo(repo.clone());
                        }
                    });
                });
                ui.add_space(4.0);
            }
            },
        );
        if self.confirm_delete_repo.is_some() {
            self.delete_confirmation_ui(ui);
        }
    }

    pub fn save_repo(&mut self) {
        match self.form_data() {
            Ok(data) => match database::save_repository(&data) {
                Ok(_row) => {
                    if !self.form.token.trim().is_empty() {
                        match security::save_token(&data, self.form.token.trim()) {
                            Ok(()) => {}
                            Err(error) => {
                                self.form.message = format!("令牌未保存：{}", error);
                            }
                        }
                    }
                    self.form.token.clear();
                    if self.form.message.is_empty() || self.form.message.contains("已保存") {
                        self.form.message = "仓库配置已保存".to_string();
                    }
                    self.refresh_repositories();
                }
                Err(error) => self.form.message = format!("保存失败：{}", error),
            },
            Err(error) => self.form.message = format!("保存失败：{}", error),
        }
    }

    pub fn test_repo(&mut self) {
        let data = match self.form_data() {
            Ok(data) => data,
            Err(error) => {
                self.form.message = format!("连接失败：{}", error);
                return;
            }
        };
        let token = self.form.token.trim().to_string();
        if token.is_empty() {
            self.form.message = "测试连接前请填写 Token".to_string();
            return;
        }
        match services::test_repository(&data, &token) {
            Ok(()) => self.form.message = "连接成功：仓库和分支均可访问".to_string(),
            Err(error) => self.form.message = format!("连接失败：{}", error),
        }
    }

    pub fn clear_repo_form(&mut self) {
        self.form.owner.clear();
        self.form.repo.clear();
        self.form.name.clear();
        self.form.token.clear();
        self.form.branch.clear();
        self.form.message.clear();
    }

    pub fn confirm_remove_repo(&mut self, repo: crate::database::Repository) {
        self.confirm_delete_repo = Some(repo);
    }

    pub fn remove_repo(&mut self, repo: &RepositoryInput) {
        if let Some(id) = self.confirm_delete_repo.as_ref().map(|r| r.id) {
            let _ = database::delete_repository(id);
        }
        security::delete_token(repo);
        self.confirm_delete_repo = None;
        self.refresh_repositories();
        self.set_status(format!("已删除仓库配置：{}", repo.name));
    }

    fn delete_confirmation_ui(&mut self, ui: &mut Ui) {
        let repo = match self.confirm_delete_repo.clone() {
            Some(repo) => repo,
            None => return,
        };
        let mut open = true;
        egui::Window::new("删除仓库配置？")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ui.ctx(), |ui| {
                ui.add(
                    egui::Label::new(format!(
                        "确定删除“{}”吗？关联的历史任务和操作记录会保留，但该仓库的访问凭据也会被删除。",
                        repo.name
                    )),
                );
                ui.horizontal(|ui| {
                    if T::text_button(ui, "取消") {
                        self.confirm_delete_repo = None;
                    }
                    if T::primary_button(ui, "确认删除") {
                        let input = RepositoryInput::from(&repo);
                        self.remove_repo(&input);
                    }
                });
            });
        if !open {
            self.confirm_delete_repo = None;
        }
    }

    pub fn history_page_ui(&mut self, ui: &mut Ui) {
        T::heading(ui, "操作记录", 30.0);
        T::subtitle(ui, "查看图片上传、下载和仓库操作的执行结果。");
        ui.horizontal(|ui| {
            ui.add_space((ui.available_width() - 120.0).max(0.0));
            if T::secondary_button(ui, "刷新记录") {
                self.refresh_history();
            }
        });
        T::card(ui, |ui| {
            if self.logs.is_empty() {
                T::muted(ui, "暂无操作记录");
            } else {
                let logs = self.logs.clone();
                for row in logs {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!(
                                "{} · {} · {}",
                                row.action, row.file_path, row.status
                            ))
                            .size(12.0)
                            .strong()
                            .color(T::TEXT_PRIMARY),
                        )
                        .truncate(),
                    );
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!(
                                "{} · {} · {}",
                                row.repository_name.unwrap_or_else(|| "仓库".to_string()),
                                row.message,
                                row.created_at
                            ))
                            .size(11.0)
                            .color(T::TEXT_SECONDARY),
                        )
                        .truncate(),
                    );
                    ui.separator();
                }
            }
        });
    }
}
