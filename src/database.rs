//! SQLite persistence: repositories, operation logs, upload tasks, settings.
//! Mirrors `gitnest/database.py` from the original project.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::db_path;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Repository {
    pub id: i64,
    pub name: String,
    pub platform: String,
    pub owner: String,
    pub repo: String,
    pub branch: String,
    pub base_path: String,
    pub created_at: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RepositoryInput {
    pub name: String,
    pub platform: String,
    pub owner: String,
    pub repo: String,
    pub branch: String,
    pub base_path: String,
}

impl RepositoryInput {
    pub fn credential_key(&self) -> String {
        format!("{}:{}/{}:{}", self.platform, self.owner, self.repo, self.branch)
    }
}

impl From<&Repository> for RepositoryInput {
    fn from(r: &Repository) -> Self {
        Self {
            name: r.name.clone(),
            platform: r.platform.clone(),
            owner: r.owner.clone(),
            repo: r.repo.clone(),
            branch: r.branch.clone(),
            base_path: r.base_path.clone(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct LogRow {
    pub id: i64,
    pub repository_id: Option<i64>,
    pub action: String,
    pub file_path: String,
    pub status: String,
    pub message: String,
    pub created_at: String,
    pub repository_name: Option<String>,
}

#[derive(Clone, Debug)]
pub struct UploadTaskRow {
    pub id: i64,
    pub repository_id: Option<i64>,
    pub payload: Value,
    pub status: String,
    pub summary: String,
    pub created_at: String,
    pub updated_at: String,
}

fn open() -> Result<Connection, String> {
    let conn = Connection::open(db_path()).map_err(|e| e.to_string())?;
    conn.busy_timeout(std::time::Duration::from_secs(10))
        .map_err(|e| e.to_string())?;
    conn.execute_batch("PRAGMA foreign_keys=ON;")
        .map_err(|e| e.to_string())?;
    Ok(conn)
}

pub fn initialize() -> Result<(), String> {
    let db = open()?;
    db.execute_batch("PRAGMA journal_mode=WAL;")
        .map_err(|e| e.to_string())?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS repositories (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL, platform TEXT NOT NULL CHECK(platform IN ('github','gitee')),
            owner TEXT NOT NULL, repo TEXT NOT NULL, branch TEXT NOT NULL,
            base_path TEXT NOT NULL DEFAULT 'images',
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            UNIQUE(platform, owner, repo, branch, base_path));
         CREATE TABLE IF NOT EXISTS operation_logs (
            id INTEGER PRIMARY KEY AUTOINCREMENT, repository_id INTEGER,
            action TEXT NOT NULL, file_path TEXT NOT NULL DEFAULT '', status TEXT NOT NULL,
            message TEXT NOT NULL DEFAULT '', created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            FOREIGN KEY(repository_id) REFERENCES repositories(id) ON DELETE SET NULL);
         CREATE TABLE IF NOT EXISTS upload_tasks (
            id INTEGER PRIMARY KEY AUTOINCREMENT, repository_id INTEGER,
            payload_json TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'queued',
            summary TEXT NOT NULL DEFAULT '', created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            FOREIGN KEY(repository_id) REFERENCES repositories(id) ON DELETE SET NULL);
         CREATE INDEX IF NOT EXISTS idx_upload_tasks_status_updated ON upload_tasks(status, updated_at DESC);
         CREATE INDEX IF NOT EXISTS idx_operation_logs_created ON operation_logs(id DESC);
         CREATE TABLE IF NOT EXISTS app_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
    )
    .map_err(|e| e.to_string())?;
    // A task that was running when the app last exited is marked as paused so
    // the user can resume or cancel it explicitly.
    db.execute(
        "UPDATE upload_tasks SET status='paused', summary='程序上次未正常结束，可继续或取消' WHERE status='running'",
        [],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn repositories() -> Result<Vec<Repository>, String> {
    let db = open()?;
    let mut stmt = db
        .prepare("SELECT * FROM repositories ORDER BY name COLLATE NOCASE")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok(Repository {
                id: row.get(0)?,
                name: row.get(1)?,
                platform: row.get(2)?,
                owner: row.get(3)?,
                repo: row.get(4)?,
                branch: row.get(5)?,
                base_path: row.get(6)?,
                created_at: row.get(7)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut result = Vec::new();
    for row in rows {
        result.push(row.map_err(|e| e.to_string())?);
    }
    Ok(result)
}

pub fn save_repository(data: &RepositoryInput) -> Result<Repository, String> {
    let db = open()?;
    db.execute(
        "INSERT INTO repositories(name,platform,owner,repo,branch,base_path)
         VALUES(?1,?2,?3,?4,?5,?6)
         ON CONFLICT(platform,owner,repo,branch,base_path) DO UPDATE SET name=excluded.name",
        params![
            data.name,
            data.platform,
            data.owner,
            data.repo,
            data.branch,
            data.base_path
        ],
    )
    .map_err(|e| e.to_string())?;
    db.query_row(
        "SELECT * FROM repositories WHERE platform=?1 AND owner=?2 AND repo=?3 AND branch=?4 AND base_path=?5",
        params![data.platform, data.owner, data.repo, data.branch, data.base_path],
        |row| {
            Ok(Repository {
                id: row.get(0)?,
                name: row.get(1)?,
                platform: row.get(2)?,
                owner: row.get(3)?,
                repo: row.get(4)?,
                branch: row.get(5)?,
                base_path: row.get(6)?,
                created_at: row.get(7)?,
            })
        },
    )
    .map_err(|e| e.to_string())
}

pub fn delete_repository(id: i64) -> Result<(), String> {
    let db = open()?;
    db.execute("DELETE FROM repositories WHERE id=?1", params![id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn clip(message: &str) -> String {
    message.chars().take(1500).collect()
}

pub fn add_log(
    repository_id: Option<i64>,
    action: &str,
    path: &str,
    status: &str,
    message: &str,
) -> Result<(), String> {
    let db = open()?;
    db.execute(
        "INSERT INTO operation_logs(repository_id,action,file_path,status,message) VALUES(?1,?2,?3,?4,?5)",
        params![repository_id, action, path, status, clip(message)],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn logs(limit: i64) -> Result<Vec<LogRow>, String> {
    let db = open()?;
    let mut stmt = db
        .prepare(
            "SELECT l.*, r.name AS repository_name FROM operation_logs l
             LEFT JOIN repositories r ON r.id=l.repository_id
             ORDER BY l.id DESC LIMIT ?1",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![limit], |row| {
            Ok(LogRow {
                id: row.get(0)?,
                repository_id: row.get(1)?,
                action: row.get(2)?,
                file_path: row.get(3)?,
                status: row.get(4)?,
                message: row.get(5)?,
                created_at: row.get(6)?,
                repository_name: row.get(7)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut result = Vec::new();
    for row in rows {
        result.push(row.map_err(|e| e.to_string())?);
    }
    Ok(result)
}

fn task_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<UploadTaskRow> {
    let raw: String = row.get(2)?;
    let payload = serde_json::from_str(&raw).unwrap_or_else(|_| Value::Object(Default::default()));
    Ok(UploadTaskRow {
        id: row.get(0)?,
        repository_id: row.get(1)?,
        payload,
        status: row.get(3)?,
        summary: row.get(4)?,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

pub fn create_upload_task(repository_id: i64, payload: &Value) -> Result<i64, String> {
    let db = open()?;
    let json = serde_json::to_string(payload).map_err(|e| e.to_string())?;
    db.execute(
        "INSERT INTO upload_tasks(repository_id,payload_json,status,summary) VALUES(?1,?2,'queued','等待上传')",
        params![repository_id, json],
    )
    .map_err(|e| e.to_string())?;
    Ok(db.last_insert_rowid())
}

pub fn update_upload_task(
    task_id: i64,
    payload: Option<&Value>,
    status: Option<&str>,
    summary: Option<&str>,
) -> Result<(), String> {
    let mut fields: Vec<String> = Vec::new();
    let mut values: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
    if let Some(payload) = payload {
        fields.push("payload_json=?".to_string());
        values.push(Box::new(serde_json::to_string(payload).map_err(|e| e.to_string())?));
    }
    if let Some(status) = status {
        fields.push("status=?".to_string());
        values.push(Box::new(status.to_string()));
    }
    if let Some(summary) = summary {
        fields.push("summary=?".to_string());
        values.push(Box::new(clip(summary)));
    }
    if fields.is_empty() {
        return Ok(());
    }
    fields.push("updated_at=CURRENT_TIMESTAMP".to_string());
    values.push(Box::new(task_id));
    let sql = format!(
        "UPDATE upload_tasks SET {} WHERE id=?",
        fields.join(", ")
    );
    let params: Vec<&dyn rusqlite::ToSql> = values.iter().map(|v| v.as_ref()).collect();
    let db = open()?;
    db.execute(&sql, params.as_slice())
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn upload_task_rows(limit: i64) -> Result<Vec<UploadTaskRow>, String> {
    let db = open()?;
    let mut stmt = db
        .prepare("SELECT * FROM upload_tasks ORDER BY id DESC LIMIT ?1")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![limit], task_from_row)
        .map_err(|e| e.to_string())?;
    let mut result = Vec::new();
    for row in rows {
        result.push(row.map_err(|e| e.to_string())?);
    }
    Ok(result)
}

pub fn get_upload_task(id: i64) -> Result<Option<UploadTaskRow>, String> {
    let db = open()?;
    db.query_row("SELECT * FROM upload_tasks WHERE id=?1", params![id], task_from_row)
        .optional()
        .map_err(|e| e.to_string())
}

pub fn get_settings() -> Result<std::collections::HashMap<String, String>, String> {
    let db = open()?;
    let mut stmt = db
        .prepare("SELECT key, value FROM app_settings")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
        .map_err(|e| e.to_string())?;
    let mut result = std::collections::HashMap::new();
    for row in rows {
        let (key, value) = row.map_err(|e| e.to_string())?;
        result.insert(key, value);
    }
    Ok(result)
}

/// Read a single `app_settings` value. Returns `None` for missing keys and
/// for databases that are not initialized yet (fresh tests, first run).
pub fn get_setting(key: &str) -> Option<String> {
    let db = open().ok()?;
    db.query_row(
        "SELECT value FROM app_settings WHERE key = ?1",
        [key],
        |row| row.get::<_, String>(0),
    )
    .ok()
}

pub fn set_setting(key: &str, value: &str) -> Result<(), String> {
    let db = open()?;
    db.execute(
        "INSERT INTO app_settings(key,value) VALUES(?1,?2)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![key, value],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}
