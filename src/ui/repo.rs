//! Repository configuration page and operation history page.

use egui::Ui;

use super::app::{AppEvent, ImageNestApp};
use crate::database::{self, RepositoryInput};
use crate::security;
use crate::services;
use crate::theme::{self as T, Icon};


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
        self.account_card_ui(ui);
        self.cache_card_ui(ui);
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

    // ---------- 缓存管理 ----------

    fn cache_card_ui(&mut self, ui: &mut Ui) {
        T::card(ui, |ui| {
            T::section_title(ui, "缓存管理", 18.0);
            let root = crate::config::app_cache_dir();
            let (count, bytes) = crate::image_cache::cache_stats(&root);
            let (_, thumb_bytes) = crate::image_cache::cache_stats(&root.join("thumbs"));
            let (_, original_bytes) = crate::image_cache::cache_stats(&root.join("original"));
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!(
                        "缓存：{} 个文件 / {}（缩略图 {}，原图 {}；自动保留 90 天，原图上限 4 GB，缩略图上限 100 MB 且优先保留）",
                        count,
                        T::format_bytes(Some(bytes)),
                        T::format_bytes(Some(thumb_bytes)),
                        T::format_bytes(Some(original_bytes))
                    ))
                    .size(12.0)
                    .color(T::TEXT_SECONDARY),
                ),
            );
            if T::secondary_button(ui, &format!("{} 立即清理缓存", Icon::DELETE)) {
                let (removed, freed) = crate::image_cache::cleanup_cache(
                    &root,
                    crate::image_cache::CACHE_MAX_AGE,
                    crate::image_cache::ORIGINAL_CACHE_MAX_BYTES,
                );
                // Also drop in-memory textures so deleted previews are reloaded.
                self.remote_textures.clear();
                self.remote_texture_order.clear();
                self.local_thumbnails.clear();
                self.local_textures.clear();
                self.local_texture_order.clear();
                self.set_status(format!(
                    "缓存已清理：删除 {} 个文件，释放 {}",
                    removed,
                    T::format_bytes(Some(freed))
                ));
            }
        });
    }

    // ---------- 账号登录 ----------

    fn account_card_ui(&mut self, ui: &mut Ui) {
        T::card(ui, |ui| {
            T::section_title(ui, "账号登录", 18.0);
            T::subtitle(ui,
                "GitHub 通过设备码在浏览器里用账号密码（+两步验证）授权；Gitee 用账号密码直接换取令牌。登录后该平台的所有仓库都能使用账户令牌，无需逐仓库填 Token。");
            ui.horizontal_wrapped(|ui| {
                T::dropdown(
                    ui,
                    "登录平台",
                    &mut self.account_platform,
                    &[("github", "GitHub"), ("gitee", "Gitee")],
                    160.0,
                );
                if self.account_platform == "github" {
                    T::field(
                        ui,
                        "OAuth App Client ID",
                        &mut self.gh_client_id,
                        340.0,
                        false,
                        "GitHub Settings → Developer settings → OAuth Apps 创建，无需 secret",
                    );
                    if !self.gh_polling
                        && T::primary_button(ui, &format!("{} 开始登录", Icon::LINK))
                    {
                        self.start_github_device_login();
                    }
                } else {
                    T::field(ui, "用户名", &mut self.gitee_username, 180.0, false, "");
                    T::field_password(
                        ui,
                        "密码",
                        &mut self.gitee_password,
                        180.0,
                        "",
                        &mut self.gitee_password_revealed,
                    );
                    T::field(ui, "Client ID", &mut self.gitee_client_id, 180.0, false, "");
                    T::field(ui, "Client Secret", &mut self.gitee_client_secret, 180.0, false, "");
                    if T::primary_button(ui, &format!("{} 登录", Icon::LINK)) {
                        self.start_gitee_password_login();
                    }
                }
            });
            if !self.gh_device_user_code.is_empty() && self.gh_polling {
                T::soft_panel(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(16.0).color(T::ORANGE));
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(
                                    "等待授权中：已自动打开浏览器并填入一次性代码，登录 GitHub 后点击“Authorize xxx”即可",
                                )
                                .size(12.0)
                                .color(T::TEXT_SECONDARY),
                            ),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new("一次性代码")
                                    .size(12.0)
                                    .color(T::TEXT_SECONDARY),
                            ),
                        );
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&self.gh_device_user_code)
                                    .size(16.0)
                                    .strong()
                                    .color(T::ORANGE_DARK),
                            ),
                        );
                        if T::secondary_button(ui, &format!("{} 复制代码", Icon::CONTENT_COPY)) {
                            ui.ctx().copy_text(self.gh_device_user_code.clone());
                        }
                        ui.add_space(8.0);
                        if T::secondary_button(ui, &format!("{} 重新打开浏览器", Icon::OPEN_IN_NEW)) {
                            let complete = format!(
                                "{}?user_code={}",
                                self.gh_device_verification_uri, self.gh_device_user_code
                            );
                            if let Err(error) = crate::accounts::open_in_browser(&complete) {
                                self.account_status = format!(
                                    "无法打开浏览器：{}。请手动访问 {}",
                                    error, complete
                                );
                                self.account_status_failed = true;
                            }
                        }
                    });
                });
            }
            if !self.account_status.is_empty() {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&self.account_status)
                            .size(12.0)
                            .color(if self.account_status_failed {
                                T::state_color("failed")
                            } else {
                                T::TEXT_SECONDARY
                            }),
                    ),
                );
            }
            let accounts = crate::security::logged_in_accounts();
            if !accounts.is_empty() {
                ui.separator();
                for (platform, login) in accounts {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(format!(
                                    "{} {}",
                                    if platform == "github" { Icon::GRID } else { Icon::CLOUD },
                                    login
                                ))
                                .size(12.0)
                                .color(T::TEXT_PRIMARY),
                            ),
                        );
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(platform.clone())
                                    .size(11.0)
                                    .color(T::TEXT_MUTED),
                            ),
                        );
                        ui.add_space(ui.available_width() - 90.0);
                        if T::text_button(ui, "退出登录") {
                            crate::security::delete_account_token(&platform, &login);
                            crate::security::clear_current_account(&platform);
                            self.set_status(format!("已退出 {} 账号 {}", platform, login));
                        }
                    });
                }
            }
        });
    }

    /// GitHub device flow: request a code, show it, then poll in the background.
    pub fn start_github_device_login(&mut self) {
        let client_id = self.gh_client_id.trim().to_string();
        if client_id.is_empty() {
            self.account_status = "请先填写 GitHub OAuth App 的 Client ID（设备码授权不需要 secret）".to_string();
            self.account_status_failed = true;
            return;
        }
        if self.gh_polling {
            return;
        }
        self.gh_polling = true;
        self.gh_device_user_code.clear();
        self.gh_device_verification_uri.clear();
        self.save_preferences();
        let tx = self.event_tx.clone();
        std::thread::spawn(move || {
            let device = match crate::accounts::github_device_start(&client_id) {
                Ok(device) => device,
                Err(error) => {
                    tx.send(AppEvent::AccountLoginFailed(format!("获取设备码失败：{}", error)));
                    return;
                }
            };
            let user_code = device.user_code.clone();
            let verification_uri = device.verification_uri.clone();
            tx.send(AppEvent::AccountLoginStep(format!(
                "请在浏览器打开 {} 并输入一次性代码完成授权……",
                verification_uri
            )));
            tx.send(AppEvent::AccountDeviceCode {
                user_code,
                verification_uri,
            });
            let deadline = std::time::Instant::now()
                + std::time::Duration::from_secs(device.expires_in.max(60));
            let interval = std::time::Duration::from_secs(device.interval.clamp(3, 15));
            loop {
                if std::time::Instant::now() >= deadline {
                    tx.send(AppEvent::AccountLoginFailed("设备码已过期，请重新开始登录".to_string()));
                    return;
                }
                std::thread::sleep(interval);
                match crate::accounts::github_device_poll(&client_id, &device.device_code) {
                    Ok(crate::accounts::DevicePoll::Pending) => continue,
                    Ok(crate::accounts::DevicePoll::Success(token)) => {
                        match crate::accounts::github_user_login(&token) {
                            Ok(login) => {
                                if let Err(error) =
                                    crate::security::save_account_token("github", &login, &token)
                                {
                                    tx.send(AppEvent::AccountLoginFailed(error));
                                } else {
                                    crate::security::set_current_account("github", &login);
                                    tx.send(AppEvent::AccountLoginSuccess {
                                        platform: "github".to_string(),
                                        login,
                                    });
                                }
                            }
                            Err(error) => tx.send(AppEvent::AccountLoginFailed(format!(
                                "获取账号信息失败：{}",
                                error
                            ))),
                        }
                        return;
                    }
                    Ok(crate::accounts::DevicePoll::Denied) => {
                        tx.send(AppEvent::AccountLoginFailed("你拒绝了授权".to_string()));
                        return;
                    }
                    Ok(crate::accounts::DevicePoll::Expired) => {
                        tx.send(AppEvent::AccountLoginFailed("设备码已过期，请重新开始登录".to_string()));
                        return;
                    }
                    Err(error) => {
                        tx.send(AppEvent::AccountLoginFailed(format!("轮询授权状态失败：{}", error)));
                        return;
                    }
                }
            }
        });
    }

    /// Gitee OAuth2 password grant: username + password -> token.
    pub fn start_gitee_password_login(&mut self) {
        let username = self.gitee_username.trim().to_string();
        let password = self.gitee_password.clone();
        let client_id = self.gitee_client_id.trim().to_string();
        let client_secret = self.gitee_client_secret.trim().to_string();
        if username.is_empty() || password.is_empty() {
            self.account_status = "请填写 Gitee 用户名和密码".to_string();
            self.account_status_failed = true;
            return;
        }
        if client_id.is_empty() || client_secret.is_empty() {
            self.account_status = "请填写 Gitee 个人授权应用的 Client ID 和 Client Secret".to_string();
            self.account_status_failed = true;
            return;
        }
        self.save_preferences();
        let tx = self.event_tx.clone();
        std::thread::spawn(move || {
            tx.send(AppEvent::AccountLoginStep("正在使用账号密码登录 Gitee……".to_string()));
            match crate::accounts::gitee_password_login(&username, &password, &client_id, &client_secret) {
                Ok(token) => match crate::accounts::gitee_user_login(&token) {
                    Ok(login) => {
                        if let Err(error) = crate::security::save_account_token("gitee", &login, &token) {
                            tx.send(AppEvent::AccountLoginFailed(error));
                        } else {
                            crate::security::set_current_account("gitee", &login);
                            tx.send(AppEvent::AccountLoginSuccess {
                                platform: "gitee".to_string(),
                                login,
                            });
                        }
                    }
                    Err(error) => tx.send(AppEvent::AccountLoginFailed(format!(
                        "获取账号信息失败：{}",
                        error
                    ))),
                },
                Err(error) => tx.send(AppEvent::AccountLoginFailed(error)),
            }
        });
    }
}
