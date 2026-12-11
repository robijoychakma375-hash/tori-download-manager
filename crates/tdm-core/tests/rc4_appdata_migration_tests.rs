//! RC4 Regression Suite — Synthetic %APPDATA% Production Startup, Native Host Access,
//! v1.0.9 Migration & Checkpoint Preservation, Idempotency, and Explicit QA Guards.
//!
//! Strictly uses disposable `TempDir` directories and synthetic `APPDATA` / `TORI_DATA_DIR`
//! environment overrides behind a file-local mutex; never reads or mutates the real user profile.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use rusqlite::{params, Connection, OpenFlags};
use tempfile::TempDir;

use tdm_core::db::MigrationOptions;
use tdm_core::tools::{ExternalToolsManager, ToolsManagerConfig};
use tdm_core::v2::isolation::{
    IsolationConfig, IsolationError, PROD_APP_IDENTIFIER, PROD_IPC_PIPE, PROD_SERVER_PORT,
};
use tdm_core::{Database, DownloadManager, EventBus, JobState};

static ENV_MUTEX: Mutex<()> = Mutex::new(());

struct EnvRestoreGuard {
    _lock: MutexGuard<'static, ()>,
    saved: BTreeMap<&'static str, Option<OsString>>,
}

impl EnvRestoreGuard {
    fn clean(keys: &[&'static str]) -> Self {
        let lock = ENV_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        let mut saved = BTreeMap::new();
        for &k in keys {
            saved.insert(k, std::env::var_os(k));
            std::env::remove_var(k);
        }
        Self { _lock: lock, saved }
    }
}

impl Drop for EnvRestoreGuard {
    fn drop(&mut self) {
        for (k, v) in &self.saved {
            match v {
                Some(val) => std::env::set_var(k, val),
                None => std::env::remove_var(k),
            }
        }
    }
}

const ENV_KEYS: &[&str] = &[
    "APPDATA",
    "LOCALAPPDATA",
    "USERPROFILE",
    "TORI_QA_PROFILE",
    "TORI_DATA_DIR",
    "TORI_IPC_PIPE",
    "WEBVIEW2_USER_DATA_FOLDER",
    "TORI_DOWNLOADS_DIR",
    "TORI_SERVER_PORT",
    "TORI_FORBID_PRODUCTION_APPDATA",
];

fn synthetic_appdata_env(root: &Path) -> (EnvRestoreGuard, PathBuf, PathBuf) {
    let guard = EnvRestoreGuard::clean(ENV_KEYS);
    let appdata = root.join("AppData").join("Roaming");
    let local_appdata = root.join("AppData").join("Local");
    let downloads = root.join("Downloads");
    std::fs::create_dir_all(&appdata).unwrap();
    std::fs::create_dir_all(&local_appdata).unwrap();
    std::fs::create_dir_all(&downloads).unwrap();

    std::env::set_var("APPDATA", &appdata);
    std::env::set_var("LOCALAPPDATA", &local_appdata);
    std::env::set_var("USERPROFILE", root);

    let prod_data_dir = appdata.join("tori-download-manager");
    let prod_db_path = prod_data_dir.join("tdm_storage.sqlite");
    (guard, prod_data_dir, prod_db_path)
}

fn seed_genuine_v109_database(db_path: &Path) {
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    let conn = Connection::open(db_path).unwrap();
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = OFF;
         PRAGMA user_version = 0;

         CREATE TABLE schema_migrations (
             version INTEGER PRIMARY KEY,
             applied_at TEXT NOT NULL
         );

         CREATE TABLE downloads (
             id TEXT PRIMARY KEY,
             url TEXT NOT NULL,
             resolved_url TEXT,
             filename TEXT NOT NULL,
             target_path TEXT NOT NULL,
             temp_path TEXT NOT NULL,
             total_bytes INTEGER,
             downloaded_bytes INTEGER NOT NULL DEFAULT 0,
             state TEXT NOT NULL,
             job_type TEXT NOT NULL DEFAULT 'http_file',
             priority TEXT NOT NULL DEFAULT 'normal',
             etag TEXT,
             last_modified TEXT,
             is_resumable INTEGER NOT NULL DEFAULT 0,
             chunk_count INTEGER NOT NULL DEFAULT 1,
             error_message TEXT,
             created_at TEXT NOT NULL,
             updated_at TEXT NOT NULL,
             thumbnail_url TEXT,
             referer TEXT,
             user_agent TEXT,
             scheduled_at TEXT
         );

         CREATE TABLE download_chunks (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             download_id TEXT NOT NULL REFERENCES downloads(id) ON DELETE CASCADE,
             chunk_index INTEGER NOT NULL,
             start_byte INTEGER NOT NULL,
             end_byte INTEGER NOT NULL,
             written_bytes INTEGER NOT NULL DEFAULT 0,
             is_complete INTEGER NOT NULL DEFAULT 0,
             UNIQUE(download_id, chunk_index)
         );

         CREATE TABLE engine_settings (
             key TEXT PRIMARY KEY,
             value TEXT NOT NULL
         );

         CREATE TABLE format_metadata_cache (
             cache_key TEXT PRIMARY KEY,
             platform TEXT NOT NULL,
             video_id TEXT NOT NULL,
             canonical_url TEXT NOT NULL,
             metadata_json TEXT NOT NULL,
             created_at INTEGER NOT NULL,
             expires_at INTEGER NOT NULL,
             last_accessed_at INTEGER NOT NULL
         );

         CREATE TABLE external_tools_registry (
             tool_id TEXT PRIMARY KEY,
             display_name TEXT NOT NULL,
             installed_version TEXT,
             active_binary_path TEXT,
             active_sha256 TEXT,
             install_source TEXT NOT NULL DEFAULT 'bundled',
             latest_known_version TEXT,
             last_checked_at TEXT,
             last_updated_at TEXT,
             last_error TEXT,
             rollback_version TEXT,
             rollback_binary_path TEXT,
             rollback_sha256 TEXT,
             pending_version TEXT,
             pending_binary_path TEXT,
             failed_versions_json TEXT NOT NULL DEFAULT '[]'
         );

         CREATE TABLE external_tool_update_history (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             tool_id TEXT NOT NULL,
             action TEXT NOT NULL,
             from_version TEXT,
             to_version TEXT,
             status TEXT NOT NULL,
             source TEXT,
             artifact_sha256 TEXT,
             trust_level TEXT,
             message TEXT,
             created_at TEXT NOT NULL
         );",
    )
    .unwrap();

    conn.execute(
        "INSERT INTO engine_settings (key, value) VALUES ('app_settings', ?1)",
        params![r#"{"con":10,"theme":"light","accent":"ocean","motion":true,"closeToTray":true}"#],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO engine_settings (key, value) VALUES ('server_port', '6800')",
        [],
    )
    .unwrap();

    let now = "2026-12-09T00:00:00Z";
    conn.execute(
        "INSERT INTO downloads (
            id, url, filename, target_path, temp_path, total_bytes, downloaded_bytes,
            state, is_resumable, chunk_count, created_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'completed', 0, 1, ?8, ?8)",
        params![
            "rc4-completed",
            "https://fixtures.invalid/done.bin",
            "done.bin",
            r"C:\Temp\done.bin",
            r"C:\Temp\done.bin.tdm-part",
            4096_i64,
            4096_i64,
            now
        ],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO downloads (
            id, url, filename, target_path, temp_path, total_bytes, downloaded_bytes,
            state, etag, is_resumable, chunk_count, created_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'paused', ?8, 1, 2, ?9, ?9)",
        params![
            "rc4-paused-ckpt",
            "https://fixtures.invalid/part.bin",
            "part.bin",
            r"C:\Temp\part.bin",
            r"C:\Temp\part.bin.tdm-part",
            2048_i64,
            1024_i64,
            "\"etag-v109\"",
            now
        ],
    )
    .unwrap();

    conn.execute(
        "INSERT INTO download_chunks (download_id, chunk_index, start_byte, end_byte, written_bytes, is_complete)
         VALUES ('rc4-paused-ckpt', 0, 0, 1023, 1024, 1)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO download_chunks (download_id, chunk_index, start_byte, end_byte, written_bytes, is_complete)
         VALUES ('rc4-paused-ckpt', 1, 1024, 2047, 256, 0)",
        [],
    )
    .unwrap();
}

fn check_sqlite_integrity(db_path: &Path) -> String {
    let raw = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    raw.query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap()
}

#[tokio::test]
async fn rc4_01_normal_installed_desktop_and_native_host_open_synthetic_appdata_db() {
    let temp = TempDir::new().unwrap();
    let (_guard, prod_data_dir, prod_db_path) = synthetic_appdata_env(temp.path());

    // Simulate normal installed Desktop startup (no TORI_QA_PROFILE / TORI_DATA_DIR)
    let iso = IsolationConfig::resolve().expect("Default production config must resolve");
    assert!(!iso.is_isolated);
    assert_eq!(iso.data_dir, prod_data_dir);
    assert_eq!(iso.db_path, prod_db_path);
    assert_eq!(iso.ipc_pipe_name, PROD_IPC_PIPE);
    assert_eq!(iso.app_identifier, PROD_APP_IDENTIFIER);
    assert_eq!(iso.server_port, PROD_SERVER_PORT);

    std::fs::create_dir_all(&iso.data_dir).unwrap();
    let desktop_db =
        Database::open(&iso.db_path).expect("Normal Desktop DB init under %APPDATA% must succeed");
    assert_eq!(check_sqlite_integrity(&iso.db_path), "ok");
    assert_eq!(desktop_db.schema_version().unwrap(), 3);

    let desktop_mgr = DownloadManager::new(desktop_db.clone(), EventBus::default())
        .expect("Desktop DownloadManager init must succeed");
    let _tools = ExternalToolsManager::with_config(
        desktop_db.clone(),
        iso.data_dir.clone(),
        ToolsManagerConfig::default(),
    )
    .expect("ExternalToolsManager init must succeed");

    // Simulate Native Host opening the exact same legitimate %APPDATA% DB
    let native_host_db = Database::open(&prod_db_path)
        .expect("Normal Native Host DB open under %APPDATA% must succeed");
    let _native_mgr = DownloadManager::new(native_host_db.clone(), EventBus::default())
        .expect("Native Host DownloadManager init must succeed");

    desktop_db
        .set_setting("pairing_token", "synthetic-token")
        .unwrap();
    assert_eq!(
        native_host_db.get_setting("pairing_token").unwrap().as_deref(),
        Some("synthetic-token")
    );
    drop(desktop_mgr);
}

#[tokio::test]
async fn rc4_02_existing_v109_appdata_migration_preserves_checkpoints_integrity_and_idempotency() {
    let temp = TempDir::new().unwrap();
    let (_guard, prod_data_dir, prod_db_path) = synthetic_appdata_env(temp.path());
    seed_genuine_v109_database(&prod_db_path);
    assert_eq!(check_sqlite_integrity(&prod_db_path), "ok");

    // First Desktop startup after upgrade from v1.0.9 -> V2.0.0-rc.4
    let (db_first, report_first) =
        Database::open_with_options(&prod_db_path, &MigrationOptions::default())
            .expect("v1.0.9 %APPDATA% upgrade migration must succeed");
    assert_eq!(report_first.previous_version, 0);
    assert_eq!(report_first.current_version, 3);
    assert_eq!(report_first.applied_versions, vec![1, 2, 3]);
    let snapshot = report_first
        .snapshot_path
        .expect("Upgrading existing %APPDATA% DB must create verified VACUUM INTO snapshot");
    assert!(snapshot.starts_with(&prod_data_dir));
    assert_eq!(check_sqlite_integrity(&snapshot), "ok");
    assert_eq!(check_sqlite_integrity(&prod_db_path), "ok");

    // Repeated startup / Native Host open must be idempotent with zero data loss
    let (db_second, report_second) =
        Database::open_with_options(&prod_db_path, &MigrationOptions::default()).unwrap();
    assert!(report_second.applied_versions.is_empty());
    assert!(report_second.snapshot_path.is_none());

    let (db_third, report_third) =
        Database::open_with_options(&prod_db_path, &MigrationOptions::default()).unwrap();
    assert!(report_third.applied_versions.is_empty());

    assert_eq!(db_first.recorded_migrations().unwrap(), vec![1, 2, 3]);
    assert_eq!(db_second.list_jobs().unwrap().len(), 2);

    let done = db_third.get_job("rc4-completed").unwrap().unwrap();
    assert_eq!(done.state, JobState::Completed);
    assert_eq!(done.downloaded_bytes, 4096);

    let paused = db_third.get_job("rc4-paused-ckpt").unwrap().unwrap();
    assert_eq!(paused.state, JobState::Paused);
    assert_eq!(paused.downloaded_bytes, 1024);
    assert_eq!(paused.etag.as_deref(), Some("\"etag-v109\""));
    assert!(paused.is_resumable);

    let chunks = db_third.get_chunks("rc4-paused-ckpt").unwrap();
    assert_eq!(chunks.len(), 2);
    assert_eq!((chunks[0].written_bytes, chunks[0].is_complete), (1024, true));
    assert_eq!((chunks[1].written_bytes, chunks[1].is_complete), (256, false));

    assert!(db_third.get_setting("app_settings").unwrap().is_some());
    assert_eq!(
        db_third.get_setting("server_port").unwrap().as_deref(),
        Some("6800")
    );
    assert_eq!(check_sqlite_integrity(&prod_db_path), "ok");
}

#[test]
fn rc4_03_explicit_qa_guards_and_isolated_data_dir_remain_enforced() {
    let temp = TempDir::new().unwrap();
    let (_guard, prod_data_dir, prod_db_path) = synthetic_appdata_env(temp.path());
    seed_genuine_v109_database(&prod_db_path);

    // 1. Explicit strict_qa_guard() blocks production %APPDATA% DB access
    let err_strict = Database::open_with_options(&prod_db_path, &MigrationOptions::strict_qa_guard());
    assert!(err_strict.is_err());
    let msg_strict = err_strict.err().unwrap().to_string();
    assert!(
        msg_strict.contains("Refusing to run Gate 38.1 migrations"),
        "Unexpected error: {}",
        msg_strict
    );

    // 2. Explicit TORI_FORBID_PRODUCTION_APPDATA=1 blocks Database::open against %APPDATA%
    std::env::set_var("TORI_FORBID_PRODUCTION_APPDATA", "1");
    assert!(Database::open(&prod_db_path).is_err());
    std::env::remove_var("TORI_FORBID_PRODUCTION_APPDATA");

    // 3. Active isolated QA profile (TORI_QA_PROFILE / TORI_DATA_DIR) MUST block accidental %APPDATA% DB access,
    //    while allowing legitimate isolated TORI_DATA_DIR database operations!
    let qa_dir = temp.path().join("isolated_qa_data");
    std::env::set_var("TORI_QA_PROFILE", "rc4_iso_guard");
    std::env::set_var("TORI_DATA_DIR", &qa_dir);

    let err_during_qa = Database::open(&prod_db_path);
    assert!(
        err_during_qa.is_err(),
        "Isolated QA env must still reject opening %APPDATA% DB"
    );

    let iso = IsolationConfig::resolve().expect("Isolated QA config must resolve");
    assert!(iso.is_isolated);
    assert_eq!(iso.data_dir, qa_dir);
    let qa_db = Database::open(&iso.db_path)
        .expect("Isolated TORI_DATA_DIR database must open cleanly under QA mode");
    qa_db.set_setting("qa_marker", "isolated_ok").unwrap();
    assert_eq!(
        qa_db.get_setting("qa_marker").unwrap().as_deref(),
        Some("isolated_ok")
    );

    // 4. IsolationConfig::resolve must still reject pointing TORI_DATA_DIR inside %APPDATA%\tori-download-manager
    std::env::set_var("TORI_DATA_DIR", &prod_data_dir);
    assert!(matches!(
        IsolationConfig::resolve(),
        Err(IsolationError::ProductionConflict { .. })
    ));
}
