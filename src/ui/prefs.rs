//! Persisted UI preferences (SQLite `app_settings`), split out of `ui/app.rs`.

use crate::database;
use crate::ui::app::ImageNestApp;

impl ImageNestApp {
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
            if let Some(value) = values.get("commit_mode") {
                self.commit_mode = value.clone();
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
            ("commit_mode", self.commit_mode.clone()),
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

}
