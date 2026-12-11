//! Gate 38.1 — SQLite Additive Migrations, Historical 13-Orphan Preservation,
//! Pre-Migration Snapshots, and Async Database Concurrency Test Suite (DB-01..DB-10).
//!
//! Strictly operates on ephemeral isolated `TempDir` databases — NEVER opens `%APPDATA%`
//! or the protected `D:\` recovery backup for writing.

use std::path::Path;

use chrono::Utc;
use rusqlite::{params, Connection, OpenFlags};
use tempfile::tempdir;

use tdm_core::db::{
    inspect_orphan_parity, AsyncDatabase, MigrationOptions, ProcessingStepRecord,
    TaskV2PersistencePatch, LATEST_SCHEMA_VERSION,
};
use tdm_core::v2::{
    CollisionPolicy, ExternalToolRequirement, FailureCategory, FailureInfo, FallbackPolicy,
    FormatSelection, OutputContainer, OutputPlan, OutputProfile, ProcessingStepKind, ResourceSize,
    ResumeCapability, RetryPolicy, RunId, SourceIdentity, SourceKind, TaskPlan, TaskPlanDraft,
    TaskStage, TransferStrategy, VerificationMethod, CURRENT_TASK_PLAN_VERSION,
};
use tdm_core::{ChunkRecord, Database, DownloadJob, JobState, JobType, Priority};

const EXPECTED_HISTORICAL_ORPHAN_ROWIDS: [i64; 13] = [
    104, 106, 108, 109, 111, 112, 114, 115, 117, 118, 202, 203, 204,
];
const EXPECTED_FK_CHECK_CANONICAL_SHA256: &str =
    "7c67dab7731f830b2e6199418bd563714fa0eae58bf4661884869eaf11fceddf";

/// Constructs an exact synthetic replica of the `v1.0.9` production SQLite topology
/// (`PRAGMA user_version = 0`, `schema_migrations = 0` rows, `56` downloads [32 completed,
/// 21 failed, 3 paused], `531` chunks including the exact `13` historical orphaned rows at
/// rowids `[104, 106, 108, 109, 111, 112, 114, 115, 117, 118, 202, 203, 204]`, `7` engine_settings,
/// `3` external_tools_registry, and `36` format_metadata_cache rows) using sanitized dummy payloads.
fn create_synthetic_v109_clone(db_path: &Path) {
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

    let now = Utc::now().to_rfc3339();
    // 56 downloads: 32 completed, 21 failed, 3 paused
    for i in 0..56 {
        let state = if i < 32 {
            "completed"
        } else if i < 53 {
            "failed"
        } else {
            "paused"
        };
        let err: Option<&str> = if state == "failed" {
            Some("Synthetic historical failure")
        } else {
            None
        };
        conn.execute(
            "INSERT INTO downloads (
                id, url, filename, target_path, temp_path, total_bytes, downloaded_bytes,
                state, job_type, priority, is_resumable, chunk_count, error_message,
                created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'http_file', 'normal', 1, 8, ?9, ?10, ?10)",
            params![
                format!("dl-{:03}", i),
                format!("https://fixtures.invalid/file_{:03}.bin", i),
                format!("file_{:03}.bin", i),
                format!(r"C:\Fixtures\file_{:03}.bin", i),
                format!(r"C:\Fixtures\file_{:03}.bin.tdm-part", i),
                10_485_760i64,
                if state == "completed" {
                    10_485_760i64
                } else {
                    1_048_576i64
                },
                state,
                err,
                now,
            ],
        )
        .unwrap();
    }

    // 531 chunks total: 13 orphaned rows at exact historical rowids + 518 valid parented rows
    let orphan_set: std::collections::BTreeSet<i64> =
        EXPECTED_HISTORICAL_ORPHAN_ROWIDS.into_iter().collect();
    let mut valid_chunk_counter = 0usize;
    for rowid in 1..=531i64 {
        if orphan_set.contains(&rowid) {
            conn.execute(
                "INSERT INTO download_chunks (
                    id, download_id, chunk_index, start_byte, end_byte, written_bytes, is_complete
                 ) VALUES (?1, ?2, ?3, 0, 1023, 512, 0)",
                params![rowid, format!("orphan-parent-{}", rowid), rowid % 8],
            )
            .unwrap();
        } else {
            let parent_idx = valid_chunk_counter % 56;
            let chunk_idx = valid_chunk_counter / 56;
            valid_chunk_counter += 1;
            conn.execute(
                "INSERT INTO download_chunks (
                    id, download_id, chunk_index, start_byte, end_byte, written_bytes, is_complete
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1)",
                params![
                    rowid,
                    format!("dl-{:03}", parent_idx),
                    chunk_idx as i64,
                    (chunk_idx as i64) * 1024,
                    (chunk_idx as i64) * 1024 + 1023,
                    1024i64,
                ],
            )
            .unwrap();
        }
    }

    // 7 engine_settings
    for (k, v) in [
        ("max_concurrent_downloads", "4"),
        ("max_connections_per_download", "8"),
        ("theme", "dark"),
        ("accent", "blue"),
        ("close_to_tray", "true"),
        ("auto_open_progress", "true"),
        ("speed_limit_bps", "0"),
    ] {
        conn.execute(
            "INSERT INTO engine_settings (key, value) VALUES (?1, ?2)",
            params![k, v],
        )
        .unwrap();
    }

    // 3 external_tools_registry
    for (id, name, ver) in [
        ("yt-dlp", "yt-dlp", "2026.03.17"),
        ("ffmpeg", "FFmpeg", "7.1.1"),
        ("ffprobe", "FFprobe", "7.1.1"),
    ] {
        conn.execute(
            "INSERT INTO external_tools_registry (tool_id, display_name, installed_version) VALUES (?1, ?2, ?3)",
            params![id, name, ver],
        )
        .unwrap();
    }

    // 36 format_metadata_cache rows
    for i in 0..36 {
        conn.execute(
            "INSERT INTO format_metadata_cache (
                cache_key, platform, video_id, canonical_url, metadata_json,
                created_at, expires_at, last_accessed_at
             ) VALUES (?1, 'youtube', ?2, ?3, '{}', 1700000000, 1900000000, 1700000000)",
            params![
                format!("yt:fixture{:02}", i),
                format!("fixture{:02}", i),
                format!("https://www.youtube.com/watch?v=fixture{:02}", i),
            ],
        )
        .unwrap();
    }
}

#[test]
fn db_01_fresh_schema_initialization() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("fresh.sqlite");
    let (db, report) = Database::open_with_options(&db_path, &MigrationOptions::default()).unwrap();

    assert_eq!(report.previous_version, 0);
    assert_eq!(report.current_version, LATEST_SCHEMA_VERSION);
    assert_eq!(report.applied_versions, vec![1, 2, 3]);
    assert!(
        report.snapshot_path.is_none(),
        "Fresh empty DB needs no pre-migration snapshot"
    );
    assert_eq!(db.schema_version().unwrap(), LATEST_SCHEMA_VERSION);
    assert_eq!(db.recorded_migrations().unwrap(), vec![1, 2, 3]);
    assert!(report
        .post_fingerprint
        .tables
        .iter()
        .any(|t| t == "task_processing_steps"));
}

#[test]
fn db_02_legacy_v109_schema_recognition() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("v109_clone.sqlite");
    create_synthetic_v109_clone(&db_path);

    let (db, report) = Database::open_with_options(&db_path, &MigrationOptions::default()).unwrap();
    assert_eq!(report.previous_version, 0);
    assert_eq!(report.current_version, LATEST_SCHEMA_VERSION);
    assert_eq!(report.applied_versions, vec![1, 2, 3]);
    assert_eq!(
        report.pre_fingerprint.recorded_migrations,
        Vec::<i32>::new()
    );
    assert_eq!(db.recorded_migrations().unwrap(), vec![1, 2, 3]);
    assert_eq!(db.list_jobs().unwrap().len(), 56);
}

#[test]
fn db_03_additive_migration_and_verified_snapshot() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("wal_clone.sqlite");
    create_synthetic_v109_clone(&db_path);

    // Write an uncheckpointed WAL transaction before migration so we prove VACUUM INTO captures WAL
    {
        let raw = Connection::open(&db_path).unwrap();
        raw.execute(
            "INSERT INTO engine_settings (key, value) VALUES ('wal_marker', 'present_in_wal')",
            [],
        )
        .unwrap();
    }

    let (db, report) = Database::open_with_options(&db_path, &MigrationOptions::default()).unwrap();
    let snap = report
        .snapshot_path
        .expect("Upgrading existing on-disk DB must create verified VACUUM INTO snapshot");
    assert!(snap.exists());

    // Verify snapshot is consistent, passes integrity_check, has user_version=0, AND includes WAL row!
    let snap_conn = Connection::open_with_flags(&snap, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let ic: String = snap_conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(ic, "ok");
    let snap_uv: i32 = snap_conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(snap_uv, 0);
    let wal_val: String = snap_conn
        .query_row(
            "SELECT value FROM engine_settings WHERE key = 'wal_marker'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(wal_val, "present_in_wal");
    drop(snap_conn);

    // Verify additive V2 metadata & processing steps round-trip cleanly on upgraded DB
    let plan = TaskPlan::try_new(TaskPlanDraft {
        plan_version: CURRENT_TASK_PLAN_VERSION,
        task_id: "dl-000".to_string(),
        source: SourceIdentity {
            source_url: "https://fixtures.invalid/file_000.bin".to_string(),
            canonical_url: "https://fixtures.invalid/file_000.bin".to_string(),
            platform: Some("direct".to_string()),
            external_id: None,
        },
        source_kind: SourceKind::DirectHttp,
        output_profile: OutputProfile::DirectFile,
        format_selection: FormatSelection {
            video_format_id: None,
            audio_format_id: None,
            video_codec: None,
            audio_codec: None,
            video_stream_url: None,
            audio_stream_url: None,
            container: OutputContainer::Mp4,
            requires_mux: false,
            requires_transcode: false,
            expected_size: ResourceSize::Exact(10_485_760),
            fallback_policy: FallbackPolicy::StrictPrompt,
        },
        required_tools: vec![ExternalToolRequirement::Ffprobe],
        transfer_strategy: TransferStrategy::HttpMultiChunk,
        output_plan: OutputPlan {
            destination_root: dir.path().to_path_buf(),
            final_filename: "file_000.mp4".to_string(),
            temp_path: dir.path().join(".staging").join("dl-000"),
            container: OutputContainer::Mp4,
            collision_policy: CollisionPolicy::AutoRename,
            processing_steps: vec![
                ProcessingStepKind::FfprobeVerify,
                ProcessingStepKind::AtomicPublish,
            ],
            verification_method: VerificationMethod::FfprobeContainer,
        },
        max_connections: 8,
        retry_policy: RetryPolicy::default(),
        resume_capability: ResumeCapability::ByteExactRange,
        created_at: Utc::now(),
        scheduled_at: None,
    })
    .unwrap();

    db.apply_task_v2_patch(
        "dl-000",
        &TaskV2PersistencePatch {
            v2_stage: Some(TaskStage::Completed),
            task_plan: Some(plan.clone()),
            failure_info: Some(None),
            progress_seq: Some(42),
            run_id: Some(RunId::new(2).unwrap()),
            ..Default::default()
        },
    )
    .unwrap();

    db.upsert_processing_step(&ProcessingStepRecord {
        download_id: "dl-000".to_string(),
        step_order: 1,
        step_kind: "atomic_publish".to_string(),
        status: "completed".to_string(),
        started_at: Some(Utc::now().to_rfc3339()),
        finished_at: Some(Utc::now().to_rfc3339()),
        error_message: None,
    })
    .unwrap();

    let v2_task = db.get_task_v2("dl-000").unwrap().unwrap();
    assert_eq!(v2_task.stage, TaskStage::Completed);
    assert_eq!(v2_task.run_id.value(), 2);
    assert_eq!(v2_task.plan.as_ref(), Some(&plan));
    assert_eq!(db.get_processing_steps("dl-000").unwrap().len(), 1);
}

#[test]
fn db_04_migration_idempotency() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("idempotent.sqlite");
    create_synthetic_v109_clone(&db_path);

    let (_, r1) = Database::open_with_options(&db_path, &MigrationOptions::default()).unwrap();
    let (_, r2) = Database::open_with_options(&db_path, &MigrationOptions::default()).unwrap();
    let (db3, r3) = Database::open_with_options(&db_path, &MigrationOptions::default()).unwrap();

    assert_eq!(r1.applied_versions, vec![1, 2, 3]);
    assert!(r2.applied_versions.is_empty());
    assert!(r3.applied_versions.is_empty());
    assert!(r2.snapshot_path.is_none());
    assert_eq!(r1.post_fingerprint.sha256, r2.post_fingerprint.sha256);
    assert_eq!(r2.post_fingerprint.sha256, r3.post_fingerprint.sha256);
    assert_eq!(db3.recorded_migrations().unwrap(), vec![1, 2, 3]);
}

#[test]
fn db_05_rollback_on_migration_failure() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("rollback.sqlite");
    create_synthetic_v109_clone(&db_path);

    // Inject deterministic mid-transaction failure during migration v2
    let fail_opts = MigrationOptions {
        create_snapshot_on_upgrade: true,
        forbid_production_appdata: true,
        fail_after_version_ddl_for_test: Some(2),
    };
    let err = Database::open_with_options(&db_path, &fail_opts);
    assert!(
        err.is_err(),
        "Injected v2 migration failure must return Err"
    );

    // Verify v1 committed cleanly while v2 rolled back atomically with ZERO half-migrated columns!
    {
        let raw = Connection::open(&db_path).unwrap();
        let ic: String = raw
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ic, "ok");
        let uv: i32 = raw
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(uv, 1, "Failed v2 must roll back cleanly to user_version=1");
        let has_steps_table: i64 = raw
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='task_processing_steps'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(has_steps_table, 0);
        let dl_count: i64 = raw
            .query_row("SELECT COUNT(*) FROM downloads", [], |r| r.get(0))
            .unwrap();
        assert_eq!(dl_count, 56);
    }

    // Subsequent normal open recovers cleanly from v1 -> v2 -> v3 (and creates a non-overwriting snapshot!)
    let (db, recovered) =
        Database::open_with_options(&db_path, &MigrationOptions::default()).unwrap();
    assert_eq!(recovered.previous_version, 1);
    assert_eq!(recovered.current_version, LATEST_SCHEMA_VERSION);
    assert_eq!(recovered.applied_versions, vec![2, 3]);
    assert_eq!(db.list_jobs().unwrap().len(), 56);
}

#[test]
fn db_06_historical_row_preservation_and_v109_readability() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("preserve.sqlite");
    create_synthetic_v109_clone(&db_path);

    let (db, _) = Database::open_with_options(&db_path, &MigrationOptions::default()).unwrap();

    // Verify exact counts across all tables
    let jobs = db.list_jobs().unwrap();
    assert_eq!(jobs.len(), 56);
    assert_eq!(
        jobs.iter()
            .filter(|j| j.state == JobState::Completed)
            .count(),
        32
    );
    assert_eq!(
        jobs.iter().filter(|j| j.state == JobState::Failed).count(),
        21
    );
    assert_eq!(
        jobs.iter().filter(|j| j.state == JobState::Paused).count(),
        3
    );

    // Verify historical failed tasks are NOT reclassified as resumable V2 tasks
    let v2_tasks = db.list_tasks_v2().unwrap();
    assert_eq!(v2_tasks.len(), 56);
    for failed_task in v2_tasks.iter().filter(|t| t.stage == TaskStage::Failed) {
        assert_eq!(failed_task.resume_capability, ResumeCapability::RestartOnly);
        assert!(failed_task.plan.is_none());
    }

    // Simulate legacy v1.0.9 SELECT query against v2-migrated database (forward compatibility)
    let raw = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let legacy_count: i64 = raw
        .query_row(
            "SELECT COUNT(*) FROM (
                SELECT id, url, resolved_url, filename, target_path, temp_path,
                       total_bytes, downloaded_bytes, state, job_type, priority, etag,
                       last_modified, is_resumable, chunk_count, error_message,
                       created_at, updated_at, thumbnail_url, referer, user_agent, scheduled_at
                FROM downloads
            )",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(legacy_count, 56);
}

#[test]
fn db_07_exact_13_orphan_preservation() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("orphans.sqlite");
    create_synthetic_v109_clone(&db_path);

    // Capture exact pre-migration orphan parity (both FK check SHA-256 and full logical row hash)
    let pre_parity = {
        let raw = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        inspect_orphan_parity(&raw).unwrap()
    };
    assert_eq!(pre_parity.foreign_key_violation_count, 13);
    assert_eq!(
        pre_parity.violated_rowids,
        EXPECTED_HISTORICAL_ORPHAN_ROWIDS.to_vec()
    );
    assert_eq!(
        pre_parity.fk_check_sha256,
        EXPECTED_FK_CHECK_CANONICAL_SHA256
    );

    // Apply v0 -> v1 -> v2 migration
    let (db, _) = Database::open_with_options(&db_path, &MigrationOptions::default()).unwrap();
    let post_parity = db.inspect_orphan_parity().unwrap();

    assert_eq!(post_parity.foreign_key_violation_count, 13);
    assert_eq!(
        post_parity.violated_rowids,
        EXPECTED_HISTORICAL_ORPHAN_ROWIDS.to_vec()
    );
    assert_eq!(
        post_parity.fk_check_sha256,
        EXPECTED_FK_CHECK_CANONICAL_SHA256
    );
    assert_eq!(
        post_parity.logical_rows_sha256, pre_parity.logical_rows_sha256,
        "Full logical row content of all 13 historical orphans must remain byte-identical"
    );

    // Verify inserting + transactionally deleting a NEW job creates ZERO new orphans!
    let now = Utc::now();
    let new_job = DownloadJob {
        id: "new-temp-job".to_string(),
        url: "https://fixtures.invalid/temp.bin".to_string(),
        resolved_url: None,
        filename: "temp.bin".to_string(),
        target_path: dir.path().join("temp.bin").to_string_lossy().to_string(),
        temp_path: dir
            .path()
            .join("temp.bin.tdm-part")
            .to_string_lossy()
            .to_string(),
        total_bytes: Some(2048),
        downloaded_bytes: 0,
        state: JobState::Queued,
        job_type: JobType::HttpFile,
        priority: Priority::Normal,
        etag: None,
        last_modified: None,
        is_resumable: true,
        chunk_count: 2,
        error_message: None,
        created_at: now,
        updated_at: now,
        thumbnail_url: None,
        referer: None,
        user_agent: None,
        scheduled_at: None,
    };
    db.insert_job(&new_job).unwrap();
    db.save_chunks(&[
        ChunkRecord {
            id: None,
            download_id: "new-temp-job".to_string(),
            chunk_index: 0,
            start_byte: 0,
            end_byte: 1023,
            written_bytes: 0,
            is_complete: false,
        },
        ChunkRecord {
            id: None,
            download_id: "new-temp-job".to_string(),
            chunk_index: 1,
            start_byte: 1024,
            end_byte: 2047,
            written_bytes: 0,
            is_complete: false,
        },
    ])
    .unwrap();
    db.delete_job("new-temp-job").unwrap();

    let after_delete_parity = db.inspect_orphan_parity().unwrap();
    assert_eq!(after_delete_parity, pre_parity);
}

#[test]
fn db_08_unsupported_schema_fail_closed() {
    let dir = tempdir().unwrap();

    // 1. Foreign / unrecognized schema missing `downloads` columns
    let foreign_path = dir.path().join("foreign.sqlite");
    {
        let raw = Connection::open(&foreign_path).unwrap();
        raw.execute_batch("CREATE TABLE unrelated_app (k TEXT PRIMARY KEY, v TEXT);")
            .unwrap();
    }
    assert!(Database::open_with_options(&foreign_path, &MigrationOptions::default()).is_err());

    // 2. Future unsupported user_version = 99
    let future_path = dir.path().join("future.sqlite");
    create_synthetic_v109_clone(&future_path);
    {
        let raw = Connection::open(&future_path).unwrap();
        raw.execute_batch("PRAGMA user_version = 99;").unwrap();
    }
    assert!(Database::open_with_options(&future_path, &MigrationOptions::default()).is_err());

    // 3. Ambiguous partial marker: schema_migrations has version 2 while user_version is 0
    let ambiguous_path = dir.path().join("ambiguous.sqlite");
    create_synthetic_v109_clone(&ambiguous_path);
    {
        let raw = Connection::open(&ambiguous_path).unwrap();
        raw.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (2, '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
    }
    assert!(Database::open_with_options(&ambiguous_path, &MigrationOptions::default()).is_err());
}

#[tokio::test]
async fn db_09_concurrent_database_operations() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("concurrent.sqlite");
    create_synthetic_v109_clone(&db_path);

    let (db, _) = Database::open_with_options(&db_path, &MigrationOptions::default()).unwrap();
    let async_db = AsyncDatabase::new(db);

    let mut handles = Vec::new();
    // 16 concurrent writers updating settings & V2 patches
    for i in 0..16usize {
        let adb = async_db.clone();
        handles.push(tokio::spawn(async move {
            adb.set_setting(format!("k_{}", i), format!("v_{}", i))
                .await
                .unwrap();
            let err_info = FailureInfo::new(
                FailureCategory::NetworkTimeout,
                format!("timeout {}", i),
                Some(TaskStage::Downloading),
            );
            adb.apply_task_v2_patch(
                format!("dl-{:03}", i),
                TaskV2PersistencePatch {
                    failure_info: Some(Some(err_info)),
                    progress_seq: Some((i as u64) + 1),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        }));
    }

    // 24 concurrent readers
    for i in 0..24usize {
        let adb = async_db.clone();
        handles.push(tokio::spawn(async move {
            let task = adb.get_task_v2(format!("dl-{:03}", i % 56)).await.unwrap();
            assert!(task.is_some());
            assert_eq!(adb.schema_version().await.unwrap(), LATEST_SCHEMA_VERSION);
        }));
    }

    for h in handles {
        h.await.unwrap();
    }

    // Verify transaction rollback leaves zero partial state
    let rollback_res: Result<(), _> = async_db
        .write(|db| {
            db.with_immediate_transaction(|tx| {
                tx.execute(
                    "INSERT INTO engine_settings (key, value) VALUES ('rolled_back_key', 'nope')",
                    [],
                )?;
                Err(tdm_core::EngineError::Other("forced rollback".to_string()))
            })
        })
        .await;
    assert!(rollback_res.is_err());
    assert_eq!(
        async_db
            .get_setting("rolled_back_key".to_string())
            .await
            .unwrap(),
        None
    );
}

#[test]
fn db_10_existing_settings_and_tools_compatibility() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("settings_tools.sqlite");
    create_synthetic_v109_clone(&db_path);

    let (db, _) = Database::open_with_options(&db_path, &MigrationOptions::default()).unwrap();
    let settings = db.get_all_settings().unwrap();
    assert_eq!(settings.len(), 7);
    assert_eq!(settings.get("theme").map(String::as_str), Some("dark"));
    assert_eq!(
        settings.get("max_concurrent_downloads").map(String::as_str),
        Some("4")
    );
    assert_eq!(db.format_cache_count().unwrap(), 36);

    let raw = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let tools_count: i64 = raw
        .query_row("SELECT COUNT(*) FROM external_tools_registry", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(tools_count, 3);
}

/// Optional isolated clone verification test (run explicitly with `TORI_G38_1_CLONE_DB_PATH`
/// pointing to a disposable temporary clone copied into `%TEMP%` — never against live `%APPDATA%`
/// or `D:\`). Prints only anonymized counts and privacy-safe hashes.
#[test]
#[ignore = "Run explicitly against an ephemeral cloned SQLite file via TORI_G38_1_CLONE_DB_PATH"]
fn db_external_clone_migration_verification() {
    let clone_path_str = std::env::var("TORI_G38_1_CLONE_DB_PATH")
        .expect("TORI_G38_1_CLONE_DB_PATH must point to an ephemeral temporary clone");
    let clone_path = Path::new(&clone_path_str);
    assert!(clone_path.is_file(), "Clone DB path does not exist");

    let pre = {
        let raw =
            Connection::open_with_flags(clone_path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let ic: String = raw
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ic, "ok");
        inspect_orphan_parity(&raw).unwrap()
    };

    let (db, report) =
        Database::open_with_options(clone_path, &MigrationOptions::default()).unwrap();
    let post = db.inspect_orphan_parity().unwrap();

    // Idempotency check (2nd and 3rd opens)
    let (_, r2) = Database::open_with_options(clone_path, &MigrationOptions::default()).unwrap();
    let (_, r3) = Database::open_with_options(clone_path, &MigrationOptions::default()).unwrap();
    assert!(r2.applied_versions.is_empty());
    assert!(r3.applied_versions.is_empty());

    assert_eq!(report.current_version, LATEST_SCHEMA_VERSION);
    assert_eq!(
        pre, post,
        "Orphan parity must remain 100% byte-identical across migration"
    );
    assert_eq!(post.foreign_key_violation_count, 13);
    assert_eq!(
        post.violated_rowids,
        EXPECTED_HISTORICAL_ORPHAN_ROWIDS.to_vec()
    );

    let jobs = db.list_jobs().unwrap();
    let comp = jobs
        .iter()
        .filter(|j| j.state == JobState::Completed)
        .count();
    let fail = jobs.iter().filter(|j| j.state == JobState::Failed).count();
    let paused = jobs.iter().filter(|j| j.state == JobState::Paused).count();
    let settings = db.get_all_settings().unwrap().len();
    let cache = db.format_cache_count().unwrap();
    let raw_post =
        Connection::open_with_flags(clone_path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let chunks: i64 = raw_post
        .query_row("SELECT COUNT(*) FROM download_chunks", [], |r| r.get(0))
        .unwrap();
    let tools: i64 = raw_post
        .query_row("SELECT COUNT(*) FROM external_tools_registry", [], |r| {
            r.get(0)
        })
        .unwrap();
    let ic_post: String = raw_post
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(ic_post, "ok");

    println!(
        "CLONE_MIGRATION_OK: prev_v={} -> curr_v={}, snapshot_created={}, downloads={} (comp={}, fail={}, paused={}), chunks={}, settings={}, tools={}, cache={}, orphans={}, fk_sha256={}, logical_orphan_sha256={}",
        report.previous_version,
        report.current_version,
        report.snapshot_path.is_some(),
        jobs.len(),
        comp,
        fail,
        paused,
        chunks,
        settings,
        tools,
        cache,
        post.foreign_key_violation_count,
        post.fk_check_sha256,
        post.logical_rows_sha256,
    );
}
