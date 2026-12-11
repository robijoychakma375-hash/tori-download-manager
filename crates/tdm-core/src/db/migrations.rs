use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use chrono::Utc;
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{EngineError, Result};

/// Current additive Download System V2 schema version (Gate 38.2: Metadata Cache v3).
pub const LATEST_SCHEMA_VERSION: i32 = 3;

/// Minimum safety reserve (16 MiB) required on disk before creating a pre-migration snapshot.
const SNAPSHOT_MIN_DISK_RESERVE_BYTES: u64 = 16 * 1024 * 1024;

/// Core columns that MUST exist on `downloads` for any supported historical `v1.0.x` database.
const REQUIRED_LEGACY_DOWNLOAD_COLUMNS: &[&str] = &[
    "id",
    "url",
    "filename",
    "target_path",
    "temp_path",
    "downloaded_bytes",
    "state",
    "created_at",
    "updated_at",
];

/// Core columns that MUST exist on `download_chunks` for any supported historical database.
const REQUIRED_LEGACY_CHUNK_COLUMNS: &[&str] = &[
    "id",
    "download_id",
    "chunk_index",
    "start_byte",
    "end_byte",
    "written_bytes",
    "is_complete",
];

/// Structural fingerprint computed before stamping or migrating a database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaFingerprint {
    pub user_version: i32,
    pub recorded_migrations: Vec<i32>,
    pub tables: Vec<String>,
    pub downloads_columns: Vec<String>,
    pub download_chunks_columns: Vec<String>,
    pub sha256: String,
}

/// Logical & `PRAGMA foreign_key_check` parity report for historical orphaned `download_chunks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrphanParityReport {
    pub foreign_key_violation_count: usize,
    pub violated_rowids: Vec<i64>,
    /// Canonical SHA-256 of `PRAGMA foreign_key_check` JSON array matching Gate 37.13C / 38.0.
    pub fk_check_sha256: String,
    /// Full logical row-content SHA-256 of every orphaned row in `download_chunks`.
    pub logical_rows_sha256: String,
}

/// Execution options controlling pre-migration snapshot creation and test failure injection.
#[derive(Debug, Clone)]
pub struct MigrationOptions {
    /// When `true` and migrating an existing on-disk database from an older schema version,
    /// writes a consistent `VACUUM INTO` snapshot before altering schema and verifies it.
    pub create_snapshot_on_upgrade: bool,
    /// Fail closed if the target path lies inside `%APPDATA%\tori-download-manager`.
    /// Defaults to `false` for normal installed Desktop/NativeHost/CLI execution;
    /// automatically enforced whenever isolated QA env markers are set or when
    /// explicitly enabled via `MigrationOptions::strict_qa_guard()`.
    pub forbid_production_appdata: bool,
    /// Optional deterministic failure injection for testing atomic rollback on mid-migration failure.
    pub fail_after_version_ddl_for_test: Option<i32>,
}

impl MigrationOptions {
    /// Explicit fail-closed QA/test preset that blocks opening or snapshotting any
    /// database under `%APPDATA%\tori-download-manager`.
    pub fn strict_qa_guard() -> Self {
        Self {
            create_snapshot_on_upgrade: true,
            forbid_production_appdata: true,
            fail_after_version_ddl_for_test: None,
        }
    }

    fn should_forbid_production_appdata(&self) -> bool {
        let non_empty = |k: &str| {
            std::env::var(k)
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false)
        };
        let truthy = |k: &str| {
            std::env::var(k)
                .map(|v| {
                    let t = v.trim();
                    t == "1" || t.eq_ignore_ascii_case("true")
                })
                .unwrap_or(false)
        };
        self.forbid_production_appdata
            || non_empty("TORI_QA_PROFILE")
            || non_empty("TORI_DATA_DIR")
            || truthy("TORI_FORBID_PRODUCTION_APPDATA")
    }
}

impl Default for MigrationOptions {
    fn default() -> Self {
        Self {
            create_snapshot_on_upgrade: true,
            forbid_production_appdata: false,
            fail_after_version_ddl_for_test: None,
        }
    }
}

/// Summary returned after applying or verifying migrations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationReport {
    pub previous_version: i32,
    pub current_version: i32,
    pub applied_versions: Vec<i32>,
    pub snapshot_path: Option<PathBuf>,
    pub pre_fingerprint: SchemaFingerprint,
    pub post_fingerprint: SchemaFingerprint,
}

/// Inspects an open SQLite database read-only and computes a deterministic schema fingerprint.
pub fn compute_schema_fingerprint(conn: &Connection) -> Result<SchemaFingerprint> {
    let user_version: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;

    let mut tables = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT name FROM sqlite_master
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%'
             ORDER BY name ASC",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        for r in rows {
            tables.push(r?);
        }
    }

    let recorded_migrations = if tables.iter().any(|t| t == "schema_migrations") {
        let mut stmt =
            conn.prepare("SELECT version FROM schema_migrations ORDER BY version ASC")?;
        let rows = stmt.query_map([], |r| r.get::<_, i32>(0))?;
        let mut versions = Vec::new();
        for r in rows {
            versions.push(r?);
        }
        versions
    } else {
        Vec::new()
    };

    let downloads_columns = list_table_columns(conn, "downloads")?;
    let download_chunks_columns = list_table_columns(conn, "download_chunks")?;

    let canonical = serde_json::json!({
        "user_version": user_version,
        "recorded_migrations": recorded_migrations,
        "tables": tables,
        "downloads_columns": downloads_columns,
        "download_chunks_columns": download_chunks_columns,
    });
    let mut hasher = Sha256::new();
    hasher.update(canonical.to_string().as_bytes());
    let sha256 = hex::encode(hasher.finalize());

    Ok(SchemaFingerprint {
        user_version,
        recorded_migrations,
        tables,
        downloads_columns,
        download_chunks_columns,
        sha256,
    })
}

pub fn list_table_columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    // Only allow known alphanumeric/underscore identifiers.
    if !table.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(EngineError::Other(format!(
            "Invalid SQLite table identifier '{}'",
            table
        )));
    }
    let query = format!("PRAGMA table_info({})", table);
    let mut stmt = conn.prepare(&query)?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
    let mut cols = Vec::new();
    for r in rows {
        cols.push(r?);
    }
    Ok(cols)
}

fn is_path_inside_production_appdata(path: &Path) -> bool {
    let Ok(appdata) = std::env::var("APPDATA") else {
        return false;
    };
    let prod_root = PathBuf::from(appdata).join("tori-download-manager");
    let norm = |p: &Path| {
        p.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    };
    let candidate = norm(path);
    let prod = norm(&prod_root);
    candidate == prod || candidate.starts_with(&(prod + "\\"))
}

#[cfg(windows)]
fn available_disk_space_bytes(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    extern "system" {
        fn GetDiskFreeSpaceExW(
            lp_directory_name: *const u16,
            lp_free_bytes_available_to_caller: *mut u64,
            lp_total_number_of_bytes: *mut u64,
            lp_total_number_of_free_bytes: *mut u64,
        ) -> i32;
    }
    let wide: Vec<u16> = dir
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut avail: u64 = 0;
    let mut total: u64 = 0;
    let mut total_free: u64 = 0;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut avail as *mut u64,
            &mut total as *mut u64,
            &mut total_free as *mut u64,
        )
    };
    if ok != 0 {
        Some(avail)
    } else {
        None
    }
}

#[cfg(not(windows))]
fn available_disk_space_bytes(_dir: &Path) -> Option<u64> {
    None
}

/// Creates a consistent, verified standalone SQLite snapshot using `VACUUM INTO` (captures all
/// committed WAL transactions atomically without copying raw files while WAL is active).
/// Never overwrites an existing snapshot file and verifies `PRAGMA integrity_check == "ok"`.
pub fn create_consistent_sqlite_snapshot(
    conn: &Connection,
    db_path: &Path,
    target_version: i32,
    forbid_production_appdata: bool,
) -> Result<PathBuf> {
    if forbid_production_appdata && is_path_inside_production_appdata(db_path) {
        return Err(EngineError::Other(
            "Refusing to create pre-migration snapshot inside protected production %APPDATA%\\tori-download-manager directory".to_string(),
        ));
    }

    let parent = db_path.parent().ok_or_else(|| {
        EngineError::Other("Database path has no parent directory for snapshot".to_string())
    })?;
    let stem = db_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("tdm_storage");

    // Check available disk space before writing snapshot.
    let db_len = std::fs::metadata(db_path).map(|m| m.len()).unwrap_or(0);
    let wal_path = PathBuf::from(format!("{}-wal", db_path.display()));
    let wal_len = std::fs::metadata(&wal_path).map(|m| m.len()).unwrap_or(0);
    let required_bytes = db_len
        .saturating_add(wal_len)
        .saturating_mul(2)
        .saturating_add(SNAPSHOT_MIN_DISK_RESERVE_BYTES);
    if let Some(avail) = available_disk_space_bytes(parent) {
        if avail < required_bytes {
            return Err(EngineError::Other(format!(
                "Insufficient disk space for pre-migration snapshot: available {} B < required {} B",
                avail, required_bytes
            )));
        }
    }

    // Never overwrite an existing snapshot file.
    let primary_candidate = parent.join(format!("{}.pre_v{}.sqlite", stem, target_version));
    let snapshot_path = if !primary_candidate.exists() {
        primary_candidate
    } else {
        let ts = Utc::now().format("%Y%m%d_%H%M%S_%3fZ");
        let unique = parent.join(format!("{}.pre_v{}.{}.sqlite", stem, target_version, ts));
        if unique.exists() {
            return Err(EngineError::Other(format!(
                "Refusing to overwrite existing snapshot file '{}'",
                unique.display()
            )));
        }
        unique
    };

    let snap_str = snapshot_path.to_str().ok_or_else(|| {
        EngineError::Other("Snapshot path is not valid UTF-8 for SQLite VACUUM INTO".to_string())
    })?;
    conn.execute("VACUUM INTO ?1", params![snap_str])?;

    // Verify snapshot integrity read-only (fail closed if corrupt).
    let verify_conn =
        Connection::open_with_flags(&snapshot_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let integrity: String = verify_conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    drop(verify_conn);
    if !integrity.eq_ignore_ascii_case("ok") {
        let _ = std::fs::remove_file(&snapshot_path);
        return Err(EngineError::Other(format!(
            "Pre-migration snapshot failed PRAGMA integrity_check: {}",
            integrity
        )));
    }

    Ok(snapshot_path)
}

/// Validates that an existing database matches either an empty DB or a supported TORI schema
/// before allowing baseline stamping or incremental migrations. Fails closed on unsupported
/// layouts or inconsistent `user_version` / `schema_migrations` markers.
fn validate_compatibility_before_migration(fp: &SchemaFingerprint) -> Result<()> {
    if fp.user_version < 0 || fp.user_version > LATEST_SCHEMA_VERSION {
        return Err(EngineError::Other(format!(
            "Unsupported SQLite schema user_version={} (supported: 0..={})",
            fp.user_version, LATEST_SCHEMA_VERSION
        )));
    }

    // Detect ambiguous partial state: `schema_migrations` has a higher recorded version than `user_version`.
    if let Some(&max_recorded) = fp.recorded_migrations.iter().max() {
        if max_recorded > LATEST_SCHEMA_VERSION {
            return Err(EngineError::Other(format!(
                "Unsupported schema_migrations version={} (supported: 0..={})",
                max_recorded, LATEST_SCHEMA_VERSION
            )));
        }
        if max_recorded > fp.user_version {
            return Err(EngineError::Other(format!(
                "Ambiguous schema state detected: schema_migrations has version {} while PRAGMA user_version is {}",
                max_recorded, fp.user_version
            )));
        }
    }

    // Empty database: allowed (fresh initialization).
    if fp.tables.is_empty() {
        if fp.user_version != 0 {
            return Err(EngineError::Other(format!(
                "Ambiguous empty database has non-zero PRAGMA user_version={}",
                fp.user_version
            )));
        }
        return Ok(());
    }

    // Non-empty existing database: MUST contain compatible `downloads` and `download_chunks`.
    let dl_cols: BTreeSet<&str> = fp.downloads_columns.iter().map(String::as_str).collect();
    for &req in REQUIRED_LEGACY_DOWNLOAD_COLUMNS {
        if !dl_cols.contains(req) {
            return Err(EngineError::Other(format!(
                "Unsupported database schema: table 'downloads' is missing required column '{}'",
                req
            )));
        }
    }

    let chunk_cols: BTreeSet<&str> = fp
        .download_chunks_columns
        .iter()
        .map(String::as_str)
        .collect();
    for &req in REQUIRED_LEGACY_CHUNK_COLUMNS {
        if !chunk_cols.contains(req) {
            return Err(EngineError::Other(format!(
                "Unsupported database schema: table 'download_chunks' is missing required column '{}'",
                req
            )));
        }
    }

    // If claiming user_version >= 2, ensure v2 marker columns actually exist.
    if fp.user_version >= 2 {
        for &col in &[
            "v2_stage",
            "task_plan_json",
            "failure_info_json",
            "resume_policy",
            "max_connections",
            "collision_policy",
            "temp_dir",
            "progress_seq",
            "run_id",
        ] {
            if !dl_cols.contains(col) {
                return Err(EngineError::Other(format!(
                    "Inconsistent v2 schema: user_version={} but downloads missing column '{}'",
                    fp.user_version, col
                )));
            }
        }
        if !fp.tables.iter().any(|t| t == "task_processing_steps") {
            return Err(EngineError::Other(
                "Inconsistent v2 schema: missing 'task_processing_steps' table".to_string(),
            ));
        }
    }

    Ok(())
}

/// Executes deterministic, transactional, strictly additive migrations (`0 -> 1 -> 2`).
/// Preserves all existing rows and all historical orphaned `download_chunks` records untouched.
pub fn migrate_database(
    conn: &mut Connection,
    db_path: Option<&Path>,
    options: &MigrationOptions,
) -> Result<MigrationReport> {
    let forbid_prod = options.should_forbid_production_appdata();
    if let Some(p) = db_path {
        if forbid_prod && is_path_inside_production_appdata(p) {
            return Err(EngineError::Other(
                "Refusing to run Gate 38.1 migrations against protected production %APPDATA%\\tori-download-manager database".to_string(),
            ));
        }
    }

    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;",
    )?;

    let pre_fingerprint = compute_schema_fingerprint(conn)?;
    validate_compatibility_before_migration(&pre_fingerprint)?;
    validate_v3_cache_compatibility(conn, &pre_fingerprint)?;

    let previous_version = pre_fingerprint.user_version;
    let is_existing_non_empty = !pre_fingerprint.tables.is_empty();

    // Create consistent verified pre-migration snapshot BEFORE mutating an existing on-disk DB.
    let snapshot_path = if previous_version < LATEST_SCHEMA_VERSION
        && is_existing_non_empty
        && options.create_snapshot_on_upgrade
    {
        if let Some(path) = db_path {
            Some(create_consistent_sqlite_snapshot(
                conn,
                path,
                LATEST_SCHEMA_VERSION,
                forbid_prod,
            )?)
        } else {
            None
        }
    } else {
        None
    };

    let mut applied_versions = Vec::new();
    let mut current_version = previous_version;

    // -------------------------------------------------------------------------
    // Migration v1: Idempotent baseline initialization & legacy v1.0.9 stamp
    // -------------------------------------------------------------------------
    if current_version < 1 {
        apply_migration_v1(conn, options.fail_after_version_ddl_for_test == Some(1))?;
        applied_versions.push(1);
        current_version = 1;
    }

    // -------------------------------------------------------------------------
    // Migration v2: Strictly additive Download System V2 metadata & steps table
    // -------------------------------------------------------------------------
    if current_version < 2 {
        apply_migration_v2(conn, options.fail_after_version_ddl_for_test == Some(2))?;
        applied_versions.push(2);
        current_version = 2;
    }

    // -------------------------------------------------------------------------
    // Migration v3: Strictly additive Metadata Cache v3 columns & index (Gate 38.2)
    // -------------------------------------------------------------------------
    if current_version < 3 {
        apply_migration_v3(conn, options.fail_after_version_ddl_for_test == Some(3))?;
        applied_versions.push(3);
        current_version = 3;
    }

    let post_fingerprint = compute_schema_fingerprint(conn)?;

    Ok(MigrationReport {
        previous_version,
        current_version,
        applied_versions,
        snapshot_path,
        pre_fingerprint,
        post_fingerprint,
    })
}

fn add_column_if_missing(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
    col_name: &str,
    col_ddl: &str,
) -> Result<()> {
    let cols = list_table_columns(tx, table)?;
    if !cols.iter().any(|c| c.eq_ignore_ascii_case(col_name)) {
        let sql = format!("ALTER TABLE {} ADD COLUMN {} {}", table, col_name, col_ddl);
        tx.execute(&sql, [])?;
    }
    Ok(())
}

fn apply_migration_v1(conn: &mut Connection, inject_failure: bool) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            applied_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS downloads (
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
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS download_chunks (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            download_id TEXT NOT NULL REFERENCES downloads(id) ON DELETE CASCADE,
            chunk_index INTEGER NOT NULL,
            start_byte INTEGER NOT NULL,
            end_byte INTEGER NOT NULL,
            written_bytes INTEGER NOT NULL DEFAULT 0,
            is_complete INTEGER NOT NULL DEFAULT 0,
            UNIQUE(download_id, chunk_index)
        );

        CREATE TABLE IF NOT EXISTS engine_settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS format_metadata_cache (
            cache_key TEXT PRIMARY KEY,
            platform TEXT NOT NULL,
            video_id TEXT NOT NULL,
            canonical_url TEXT NOT NULL,
            metadata_json TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL,
            last_accessed_at INTEGER NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_downloads_state ON downloads(state);
        CREATE INDEX IF NOT EXISTS idx_download_chunks_lookup ON download_chunks(download_id, chunk_index);
        CREATE INDEX IF NOT EXISTS idx_format_cache_expires ON format_metadata_cache(expires_at);
        CREATE INDEX IF NOT EXISTS idx_format_cache_platform_id ON format_metadata_cache(platform, video_id);

        CREATE TABLE IF NOT EXISTS external_tools_registry (
            tool_id TEXT PRIMARY KEY,
            display_name TEXT NOT NULL,
            installed_version TEXT,
            available_version TEXT,
            active_binary_path TEXT,
            source TEXT NOT NULL DEFAULT 'bundled',
            platform TEXT NOT NULL DEFAULT 'windows',
            architecture TEXT NOT NULL DEFAULT 'x86_64',
            artifact_sha256 TEXT,
            installed_at TEXT,
            last_checked_at TEXT,
            last_updated_at TEXT,
            last_successful_version TEXT,
            update_status TEXT NOT NULL DEFAULT 'up_to_date',
            last_error TEXT,
            rollback_available INTEGER NOT NULL DEFAULT 0,
            rollback_version TEXT,
            rollback_binary_path TEXT,
            pending_version TEXT,
            pending_binary_path TEXT,
            failed_versions_json TEXT NOT NULL DEFAULT '[]'
        );

        CREATE TABLE IF NOT EXISTS external_tool_update_history (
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
        );

        CREATE INDEX IF NOT EXISTS idx_ext_tools_history_created ON external_tool_update_history(created_at DESC);
        CREATE INDEX IF NOT EXISTS idx_ext_tools_history_tool ON external_tool_update_history(tool_id, created_at DESC);",
    )?;

    // Idempotently add any missing v1.0.9 columns on historical v1.0.0..v1.0.8 tables
    // (replaces unchecked `let _ = conn.execute("ALTER TABLE ...")`).
    add_column_if_missing(
        &tx,
        "downloads",
        "priority",
        "TEXT NOT NULL DEFAULT 'normal'",
    )?;
    add_column_if_missing(&tx, "downloads", "thumbnail_url", "TEXT")?;
    add_column_if_missing(&tx, "downloads", "referer", "TEXT")?;
    add_column_if_missing(&tx, "downloads", "user_agent", "TEXT")?;
    add_column_if_missing(&tx, "downloads", "scheduled_at", "TEXT")?;
    tx.execute(
        "CREATE INDEX IF NOT EXISTS idx_downloads_scheduled_at ON downloads(scheduled_at)",
        [],
    )?;

    if inject_failure {
        return Err(EngineError::Other(
            "Injected test failure during migration v1 (must roll back cleanly)".to_string(),
        ));
    }

    let now = Utc::now().to_rfc3339();
    tx.execute(
        "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (1, ?1)",
        params![now],
    )?;
    tx.execute_batch("PRAGMA user_version = 1;")?;
    tx.commit()?;
    Ok(())
}

fn apply_migration_v2(conn: &mut Connection, inject_failure: bool) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    // Strictly additive nullable/defaulted columns on `downloads`.
    // Zero existing rows altered; zero `download_chunks` rebuilt or touched.
    add_column_if_missing(&tx, "downloads", "v2_stage", "TEXT")?;
    add_column_if_missing(&tx, "downloads", "task_plan_json", "TEXT")?;
    add_column_if_missing(&tx, "downloads", "failure_info_json", "TEXT")?;
    add_column_if_missing(&tx, "downloads", "resume_policy", "TEXT")?;
    add_column_if_missing(&tx, "downloads", "max_connections", "INTEGER")?;
    add_column_if_missing(&tx, "downloads", "collision_policy", "TEXT")?;
    add_column_if_missing(&tx, "downloads", "temp_dir", "TEXT")?;
    add_column_if_missing(
        &tx,
        "downloads",
        "progress_seq",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    add_column_if_missing(&tx, "downloads", "run_id", "INTEGER NOT NULL DEFAULT 1")?;

    // Strictly additive multi-stage processing audit table.
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS task_processing_steps (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            download_id TEXT NOT NULL REFERENCES downloads(id) ON DELETE CASCADE,
            step_order INTEGER NOT NULL,
            step_kind TEXT NOT NULL,
            status TEXT NOT NULL,
            started_at TEXT,
            finished_at TEXT,
            error_message TEXT,
            UNIQUE(download_id, step_order)
        );
        CREATE INDEX IF NOT EXISTS idx_processing_steps_dl
            ON task_processing_steps(download_id);",
    )?;

    if inject_failure {
        return Err(EngineError::Other(
            "Injected test failure during migration v2 (must roll back cleanly)".to_string(),
        ));
    }

    let now = Utc::now().to_rfc3339();
    tx.execute(
        "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (2, ?1)",
        params![now],
    )?;
    tx.execute_batch("PRAGMA user_version = 2;")?;
    tx.commit()?;
    Ok(())
}

fn validate_v3_cache_compatibility(conn: &Connection, fp: &SchemaFingerprint) -> Result<()> {
    if fp.user_version >= 3 {
        if !fp.tables.iter().any(|t| t == "format_metadata_cache") {
            return Err(EngineError::Other(
                "Inconsistent v3 schema: missing 'format_metadata_cache' table".to_string(),
            ));
        }
        let cache_cols: BTreeSet<String> = list_table_columns(conn, "format_metadata_cache")?
            .into_iter()
            .collect();
        for &col in &[
            "extractor_version",
            "resource_kind",
            "auth_scope",
            "discovery_options_hash",
        ] {
            if !cache_cols.contains(col) {
                return Err(EngineError::Other(format!(
                    "Inconsistent v3 schema: user_version={} but format_metadata_cache missing column '{}'",
                    fp.user_version, col
                )));
            }
        }
    }
    Ok(())
}

fn apply_migration_v3(conn: &mut Connection, inject_failure: bool) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    // Strictly additive nullable/defaulted columns on `format_metadata_cache` (Gate 38.2 Phase 10).
    // Preserves ALL existing historical cache rows, ALL downloads, ALL download_chunks,
    // and ALL 13 pre-existing historical orphaned chunk rows untouched.
    add_column_if_missing(&tx, "format_metadata_cache", "extractor_version", "TEXT")?;
    add_column_if_missing(&tx, "format_metadata_cache", "resource_kind", "TEXT")?;
    add_column_if_missing(
        &tx,
        "format_metadata_cache",
        "auth_scope",
        "TEXT NOT NULL DEFAULT 'public'",
    )?;
    add_column_if_missing(
        &tx,
        "format_metadata_cache",
        "discovery_options_hash",
        "TEXT",
    )?;

    tx.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_format_cache_kind_ver
            ON format_metadata_cache(resource_kind, extractor_version, auth_scope);",
    )?;

    if inject_failure {
        return Err(EngineError::Other(
            "Injected test failure during migration v3 (must roll back cleanly)".to_string(),
        ));
    }

    let now = Utc::now().to_rfc3339();
    tx.execute(
        "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (3, ?1)",
        params![now],
    )?;
    tx.execute_batch("PRAGMA user_version = 3;")?;
    tx.commit()?;
    Ok(())
}

/// Computes both the canonical `PRAGMA foreign_key_check` SHA-256 fingerprint (matching Gate 37.13C)
/// and the full logical row-content SHA-256 of every orphaned `download_chunks` row.
pub fn inspect_orphan_parity(conn: &Connection) -> Result<OrphanParityReport> {
    let mut fk_stmt = conn.prepare("PRAGMA foreign_key_check")?;
    let fk_rows: Vec<(String, i64, String, i64)> = fk_stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut violated_rowids: Vec<i64> = fk_rows.iter().map(|r| r.1).collect();
    violated_rowids.sort_unstable();

    let fk_json_array: Vec<serde_json::Value> = fk_rows
        .iter()
        .map(|(tbl, rowid, parent, fkid)| serde_json::json!([tbl, rowid, parent, fkid]))
        .collect();
    let fk_serialized = serde_json::to_string(&fk_json_array)
        .map_err(|e| EngineError::Other(format!("Failed to serialize foreign_key_check: {}", e)))?;
    let mut fk_hasher = Sha256::new();
    fk_hasher.update(fk_serialized.as_bytes());
    let fk_check_sha256 = hex::encode(fk_hasher.finalize());

    // Compute full logical row-content hash over all orphaned rows in `download_chunks`.
    let mut orphan_stmt = conn.prepare(
        "SELECT id, download_id, chunk_index, start_byte, end_byte, written_bytes, is_complete
         FROM download_chunks
         WHERE download_id NOT IN (SELECT id FROM downloads)
         ORDER BY id ASC",
    )?;
    let logical_rows: Vec<serde_json::Value> = orphan_stmt
        .query_map([], |r| {
            Ok(serde_json::json!([
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i32>(6)?
            ]))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let logical_serialized = serde_json::to_string(&logical_rows)
        .map_err(|e| EngineError::Other(format!("Failed to serialize orphan rows: {}", e)))?;
    let mut logical_hasher = Sha256::new();
    logical_hasher.update(logical_serialized.as_bytes());
    let logical_rows_sha256 = hex::encode(logical_hasher.finalize());

    Ok(OrphanParityReport {
        foreign_key_violation_count: fk_rows.len(),
        violated_rowids,
        fk_check_sha256,
        logical_rows_sha256,
    })
}
