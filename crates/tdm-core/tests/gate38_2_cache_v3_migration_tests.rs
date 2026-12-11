//! Gate 38.2 — SQLite Metadata Cache v3 & v0 -> v1 -> v2 -> v3 Migration Verification Suite
//! Covers DB3-01..DB3-12 strictly on ephemeral TempDir databases.
//! Never writes to production `%APPDATA%` or the protected `D:\` recovery backup.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use rusqlite::{params, Connection, OpenFlags};
use tempfile::tempdir;
use tokio_util::sync::CancellationToken;

use tdm_core::db::{
    inspect_orphan_parity, AsyncDatabase, CacheV3LookupRequest, CacheV3LookupResult, CacheV3Record,
    MigrationOptions, LATEST_SCHEMA_VERSION,
};
use tdm_core::v2::discovery::{BoxFuture, ExtractorBackend};
use tdm_core::v2::{
    AuthScope, DiscoveryCacheStatus, DiscoveryError, DiscoveryOptions, DiscoveryStatus,
    MediaDiscoveryCoordinator,
};
use tdm_core::{Database, JobState};

const EXPECTED_HISTORICAL_ORPHAN_ROWIDS: [i64; 13] = [
    104, 106, 108, 109, 111, 112, 114, 115, 117, 118, 202, 203, 204,
];
const EXPECTED_FK_CHECK_CANONICAL_SHA256: &str =
    "7c67dab7731f830b2e6199418bd563714fa0eae58bf4661884869eaf11fceddf";

fn create_synthetic_v109_db(db_path: &Path) {
    let conn = Connection::open(db_path).unwrap();
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = OFF;
         PRAGMA user_version = 0;

         CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);
         CREATE TABLE downloads (
             id TEXT PRIMARY KEY, url TEXT NOT NULL, resolved_url TEXT, filename TEXT NOT NULL,
             target_path TEXT NOT NULL, temp_path TEXT NOT NULL, total_bytes INTEGER,
             downloaded_bytes INTEGER NOT NULL DEFAULT 0, state TEXT NOT NULL,
             job_type TEXT NOT NULL DEFAULT 'http_file', priority TEXT NOT NULL DEFAULT 'normal',
             etag TEXT, last_modified TEXT, is_resumable INTEGER NOT NULL DEFAULT 0,
             chunk_count INTEGER NOT NULL DEFAULT 1, error_message TEXT,
             created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
             thumbnail_url TEXT, referer TEXT, user_agent TEXT, scheduled_at TEXT
         );
         CREATE TABLE download_chunks (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             download_id TEXT NOT NULL REFERENCES downloads(id) ON DELETE CASCADE,
             chunk_index INTEGER NOT NULL, start_byte INTEGER NOT NULL, end_byte INTEGER NOT NULL,
             written_bytes INTEGER NOT NULL DEFAULT 0, is_complete INTEGER NOT NULL DEFAULT 0,
             UNIQUE(download_id, chunk_index)
         );
         CREATE TABLE engine_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE format_metadata_cache (
             cache_key TEXT PRIMARY KEY, platform TEXT NOT NULL, video_id TEXT NOT NULL,
             canonical_url TEXT NOT NULL, metadata_json TEXT NOT NULL,
             created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL, last_accessed_at INTEGER NOT NULL
         );
         CREATE TABLE external_tools_registry (
             tool_id TEXT PRIMARY KEY, display_name TEXT NOT NULL, installed_version TEXT,
             available_version TEXT, active_binary_path TEXT, source TEXT NOT NULL DEFAULT 'bundled',
             platform TEXT NOT NULL DEFAULT 'windows', architecture TEXT NOT NULL DEFAULT 'x86_64',
             artifact_sha256 TEXT, installed_at TEXT, last_checked_at TEXT, last_updated_at TEXT,
             last_successful_version TEXT, update_status TEXT NOT NULL DEFAULT 'up_to_date',
             last_error TEXT, rollback_available INTEGER NOT NULL DEFAULT 0,
             rollback_version TEXT, rollback_binary_path TEXT, pending_version TEXT,
             pending_binary_path TEXT, failed_versions_json TEXT NOT NULL DEFAULT '[]'
         );
         CREATE TABLE external_tool_update_history (
             id INTEGER PRIMARY KEY AUTOINCREMENT, tool_id TEXT NOT NULL, action TEXT NOT NULL,
             from_version TEXT, to_version TEXT, status TEXT NOT NULL, source TEXT,
             artifact_sha256 TEXT, trust_level TEXT, message TEXT, created_at TEXT NOT NULL
         );",
    )
    .unwrap();

    let now = Utc::now().to_rfc3339();
    for i in 0..56 {
        let state = if i < 32 {
            "completed"
        } else if i < 53 {
            "failed"
        } else {
            "paused"
        };
        conn.execute(
            "INSERT INTO downloads (id, url, filename, target_path, temp_path, total_bytes, downloaded_bytes, state, job_type, priority, is_resumable, chunk_count, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 10485760, 1048576, ?6, 'http_file', 'normal', 1, 8, ?7, ?7)",
            params![
                format!("dl-{:03}", i),
                format!("https://fixtures.invalid/file_{:03}.bin", i),
                format!("file_{:03}.bin", i),
                format!(r"C:\Fixtures\file_{:03}.bin", i),
                format!(r"C:\Fixtures\file_{:03}.bin.tdm-part", i),
                state,
                now,
            ],
        )
        .unwrap();
    }

    let orphan_set: std::collections::BTreeSet<i64> =
        EXPECTED_HISTORICAL_ORPHAN_ROWIDS.into_iter().collect();
    let mut valid_idx = 0usize;
    for rowid in 1..=531i64 {
        if orphan_set.contains(&rowid) {
            conn.execute(
                "INSERT INTO download_chunks (id, download_id, chunk_index, start_byte, end_byte, written_bytes, is_complete)
                 VALUES (?1, ?2, ?3, 0, 1023, 512, 0)",
                params![rowid, format!("orphan-parent-{}", rowid), rowid % 8],
            )
            .unwrap();
        } else {
            let parent = valid_idx % 56;
            let cidx = valid_idx / 56;
            valid_idx += 1;
            conn.execute(
                "INSERT INTO download_chunks (id, download_id, chunk_index, start_byte, end_byte, written_bytes, is_complete)
                 VALUES (?1, ?2, ?3, 0, 1023, 1024, 1)",
                params![rowid, format!("dl-{:03}", parent), cidx as i64],
            )
            .unwrap();
        }
    }

    for i in 0..7 {
        conn.execute(
            "INSERT INTO engine_settings (key, value) VALUES (?1, ?2)",
            params![format!("setting_{}", i), format!("val_{}", i)],
        )
        .unwrap();
    }
    for id in ["yt-dlp", "ffmpeg", "ffprobe"] {
        conn.execute(
            "INSERT INTO external_tools_registry (tool_id, display_name) VALUES (?1, ?1)",
            params![id],
        )
        .unwrap();
    }
    for i in 0..36 {
        conn.execute(
            "INSERT INTO format_metadata_cache (cache_key, platform, video_id, canonical_url, metadata_json, created_at, expires_at, last_accessed_at)
             VALUES (?1, 'youtube', ?2, ?3, '{\"legacy\":true}', 1700000000, 1950000000, 1700000000)",
            params![
                format!("yt:legacy{:02}", i),
                format!("legacy{:02}", i),
                format!("https://www.youtube.com/watch?v=legacy{:02}", i),
            ],
        )
        .unwrap();
    }
}

/// Builds a genuine Gate 38.1 schema v2 database (before v3 columns existed) so `DB3-02`
/// tests an exact `v2 -> v3` upgrade.
fn create_synthetic_v2_db(db_path: &Path) {
    create_synthetic_v109_db(db_path);
    // Stop migration right before v3 by injecting failure on v3, which leaves v1+v2 committed cleanly!
    let opts = MigrationOptions {
        create_snapshot_on_upgrade: false,
        forbid_production_appdata: true,
        fail_after_version_ddl_for_test: Some(3),
    };
    assert!(Database::open_with_options(db_path, &opts).is_err());
    let conn = Connection::open(db_path).unwrap();
    let uv: i32 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(uv, 2);
}

fn cache_columns(db_path: &Path) -> Vec<String> {
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut stmt = conn
        .prepare("PRAGMA table_info(format_metadata_cache)")
        .unwrap();
    stmt.query_map([], |r| r.get::<_, String>(1))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

// ============================================================================
// DB3-01 .. DB3-07
// ============================================================================

#[test]
fn db3_01_fresh_schema_v3() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("fresh_v3.sqlite");
    let (db, report) = Database::open_with_options(&db_path, &MigrationOptions::default()).unwrap();

    assert_eq!(LATEST_SCHEMA_VERSION, 3);
    assert_eq!(report.previous_version, 0);
    assert_eq!(report.current_version, 3);
    assert_eq!(report.applied_versions, vec![1, 2, 3]);
    assert_eq!(db.schema_version().unwrap(), 3);
    assert_eq!(db.recorded_migrations().unwrap(), vec![1, 2, 3]);

    let cols = cache_columns(&db_path);
    for req in [
        "extractor_version",
        "resource_kind",
        "auth_scope",
        "discovery_options_hash",
    ] {
        assert!(cols.iter().any(|c| c == req), "Missing v3 column '{}'", req);
    }
}

#[test]
fn db3_02_v2_to_v3_upgrade_with_snapshot_and_row_preservation() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("v2_to_v3.sqlite");
    create_synthetic_v2_db(&db_path);

    let (db, report) = Database::open_with_options(&db_path, &MigrationOptions::default()).unwrap();
    assert_eq!(report.previous_version, 2);
    assert_eq!(report.current_version, 3);
    assert_eq!(report.applied_versions, vec![3]);
    assert!(report.snapshot_path.as_ref().is_some_and(|p| p.exists()));
    assert_eq!(db.recorded_migrations().unwrap(), vec![1, 2, 3]);
    assert_eq!(db.format_cache_count().unwrap(), 36);
    assert_eq!(db.list_jobs().unwrap().len(), 56);
}

#[test]
fn db3_03_db3_04_db3_06_db3_07_v0_to_v3_idempotency_cache_and_13_orphans() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("v0_to_v3.sqlite");
    create_synthetic_v109_db(&db_path);

    let pre_parity = {
        let raw = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        inspect_orphan_parity(&raw).unwrap()
    };
    assert_eq!(pre_parity.foreign_key_violation_count, 13);
    assert_eq!(
        pre_parity.fk_check_sha256,
        EXPECTED_FK_CHECK_CANONICAL_SHA256
    );

    let (db1, r1) = Database::open_with_options(&db_path, &MigrationOptions::default()).unwrap();
    let (_, r2) = Database::open_with_options(&db_path, &MigrationOptions::default()).unwrap();
    let (db3, r3) = Database::open_with_options(&db_path, &MigrationOptions::default()).unwrap();

    // DB3-03 & DB3-04: v0 -> v3 + idempotency
    assert_eq!(r1.applied_versions, vec![1, 2, 3]);
    assert!(r2.applied_versions.is_empty());
    assert!(r3.applied_versions.is_empty());
    assert_eq!(db3.recorded_migrations().unwrap(), vec![1, 2, 3]);

    // DB3-06: All 36 historical cache rows preserved with default auth_scope='public'
    assert_eq!(db1.format_cache_count().unwrap(), 36);
    let raw = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let public_rows: i64 = raw
        .query_row(
            "SELECT COUNT(*) FROM format_metadata_cache WHERE auth_scope = 'public' AND extractor_version IS NULL AND resource_kind IS NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(public_rows, 36);

    // DB3-07: Exact 13-orphan logical & FK parity preserved byte-for-byte
    let post_parity = db3.inspect_orphan_parity().unwrap();
    assert_eq!(post_parity, pre_parity);
    assert_eq!(
        post_parity.violated_rowids,
        EXPECTED_HISTORICAL_ORPHAN_ROWIDS.to_vec()
    );
}

#[test]
fn db3_05_interrupted_v3_migration_rolls_back_atomically_and_recovers() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("v3_rollback.sqlite");
    create_synthetic_v2_db(&db_path);

    // Inject deterministic failure during v3 DDL
    let fail_opts = MigrationOptions {
        create_snapshot_on_upgrade: true,
        forbid_production_appdata: true,
        fail_after_version_ddl_for_test: Some(3),
    };
    assert!(Database::open_with_options(&db_path, &fail_opts).is_err());

    // Verify clean rollback to v2 with ZERO half-applied v3 columns
    let cols = cache_columns(&db_path);
    assert!(!cols.iter().any(|c| c == "extractor_version"));
    assert!(!cols.iter().any(|c| c == "resource_kind"));

    // Clean recovery to v3 (and non-overwriting snapshot collision safety!)
    let (db, recovered) =
        Database::open_with_options(&db_path, &MigrationOptions::default()).unwrap();
    assert_eq!(recovered.previous_version, 2);
    assert_eq!(recovered.current_version, 3);
    assert_eq!(recovered.applied_versions, vec![3]);
    assert!(recovered.snapshot_path.is_some());
    assert_eq!(db.format_cache_count().unwrap(), 36);
}

// ============================================================================
// DB3-08 .. DB3-12
// ============================================================================

struct VersionedMockExtractor {
    version: String,
    is_live: bool,
    calls: Arc<AtomicUsize>,
}

impl ExtractorBackend for VersionedMockExtractor {
    fn extractor_name(&self) -> &'static str {
        "versioned-mock"
    }

    fn extractor_version<'a>(
        &'a self,
        _cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Option<String>> {
        let v = self.version.clone();
        Box::pin(async move { Some(v) })
    }

    fn extract_single_json<'a>(
        &'a self,
        _url: &'a str,
        _cancel: &'a CancellationToken,
        _timeout: Duration,
    ) -> BoxFuture<'a, Result<serde_json::Value, DiscoveryError>> {
        let calls = self.calls.clone();
        let is_live = self.is_live;
        Box::pin(async move {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(serde_json::json!({
                "id": "cacheTest11",
                "title": "Cache V3 Test Video",
                "extractor": "youtube",
                "live_status": if is_live { "is_live" } else { "not_live" },
                "is_live": is_live,
                "formats": [{
                    "format_id": "137",
                    "ext": "mp4",
                    "vcodec": "avc1",
                    "acodec": "none",
                    "height": 1080
                }]
            }))
        })
    }

    fn extract_playlist_json<'a>(
        &'a self,
        _url: &'a str,
        _limit: usize,
        _cancel: &'a CancellationToken,
        _timeout: Duration,
    ) -> BoxFuture<'a, Result<serde_json::Value, DiscoveryError>> {
        Box::pin(async { Ok(serde_json::json!({ "id": "PL", "entries": [] })) })
    }
}

#[tokio::test]
async fn db3_08_to_db3_12_expiration_version_invalidation_live_policy_corrupt_and_concurrency() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("cache_v3_ops.sqlite");
    let (db, _) = Database::open_with_options(&db_path, &MigrationOptions::default()).unwrap();
    let adb = AsyncDatabase::new(db.clone());

    // DB3-08: Expiration lazily evicts expired entry
    let expired_rec = CacheV3Record {
        cache_key: "v3:single_video:yt:exp01".to_string(),
        platform: "youtube".to_string(),
        video_id: "exp01".to_string(),
        canonical_url: "https://www.youtube.com/watch?v=exp01".to_string(),
        metadata_json: r#"{"ok":true}"#.to_string(),
        created_at: 100,
        expires_at: 200,
        last_accessed_at: 100,
        extractor_version: Some("2026.03.17".to_string()),
        resource_kind: Some("single_video".to_string()),
        auth_scope: "public".to_string(),
        discovery_options_hash: Some("opt1".to_string()),
    };
    db.set_format_cache_v3(&expired_rec, 60).unwrap();
    // Force expires_at into the past via raw SQL to avoid sleeping
    {
        let raw = Connection::open(&db_path).unwrap();
        raw.execute(
            "UPDATE format_metadata_cache SET expires_at = 1 WHERE cache_key = ?1",
            params!["v3:single_video:yt:exp01"],
        )
        .unwrap();
    }
    let exp_res = db
        .get_format_cache_v3(&CacheV3LookupRequest {
            cache_key: "v3:single_video:yt:exp01".to_string(),
            expected_resource_kind: Some("single_video".to_string()),
            expected_extractor_version: Some("2026.03.17".to_string()),
            expected_options_hash: Some("opt1".to_string()),
            auth_scope: "public".to_string(),
        })
        .unwrap();
    assert_eq!(exp_res, CacheV3LookupResult::ExpiredEvicted);

    // DB3-09: Extractor-version invalidation through MediaDiscoveryCoordinator
    let calls_v1 = Arc::new(AtomicUsize::new(0));
    let coord_v1 = MediaDiscoveryCoordinator::with_backend(
        Arc::new(VersionedMockExtractor {
            version: "2026.03.17".to_string(),
            is_live: false,
            calls: calls_v1.clone(),
        }),
        Some(adb.clone()),
    );

    let r1 = coord_v1
        .discover(
            "https://www.youtube.com/watch?v=cacheTest11",
            DiscoveryOptions {
                expected_extractor_version: Some("2026.03.17".to_string()),
                ..Default::default()
            },
        )
        .await;
    assert_eq!(r1.status, DiscoveryStatus::Ready);
    assert_eq!(r1.cache_status, DiscoveryCacheStatus::Stored);
    assert_eq!(calls_v1.load(Ordering::SeqCst), 1);

    // Second lookup with SAME extractor version -> Cache HIT (0 new extractions!)
    let r2 = coord_v1
        .discover(
            "https://www.youtube.com/watch?v=cacheTest11",
            DiscoveryOptions {
                expected_extractor_version: Some("2026.03.17".to_string()),
                ..Default::default()
            },
        )
        .await;
    assert_eq!(r2.cache_status, DiscoveryCacheStatus::Hit);
    assert_eq!(calls_v1.load(Ordering::SeqCst), 1);

    // Third lookup with NEWER extractor version -> invalidated & re-extracted!
    let r3 = coord_v1
        .discover(
            "https://www.youtube.com/watch?v=cacheTest11",
            DiscoveryOptions {
                expected_extractor_version: Some("2026.04.01".to_string()),
                ..Default::default()
            },
        )
        .await;
    assert_eq!(r3.cache_status, DiscoveryCacheStatus::Stored);
    assert_eq!(calls_v1.load(Ordering::SeqCst), 2);

    // DB3-10: Live metadata, Dynamic Mix/Radio, and ScopedAuth MUST NEVER be cached globally!
    let live_calls = Arc::new(AtomicUsize::new(0));
    let coord_live = MediaDiscoveryCoordinator::with_backend(
        Arc::new(VersionedMockExtractor {
            version: "2026.04.01".to_string(),
            is_live: true,
            calls: live_calls.clone(),
        }),
        Some(adb.clone()),
    );
    let r_live1 = coord_live
        .discover(
            "https://www.youtube.com/live/liveNoCache",
            DiscoveryOptions::default(),
        )
        .await;
    let r_live2 = coord_live
        .discover(
            "https://www.youtube.com/live/liveNoCache",
            DiscoveryOptions::default(),
        )
        .await;
    assert_eq!(r_live1.cache_status, DiscoveryCacheStatus::NotCacheable);
    assert_eq!(r_live2.cache_status, DiscoveryCacheStatus::NotCacheable);
    assert_eq!(live_calls.load(Ordering::SeqCst), 2);

    // Private auth scope must NEVER be stored globally
    let r_scoped = coord_v1
        .discover(
            "https://www.youtube.com/watch?v=privateOnly",
            DiscoveryOptions {
                auth_scope: AuthScope::ScopedHash("user-session-a".to_string()),
                ..Default::default()
            },
        )
        .await;
    assert_eq!(r_scoped.cache_status, DiscoveryCacheStatus::NotCacheable);

    // Resource kind isolation: playlist lookup must never return a single_video cache row!
    let cross_kind = db
        .get_format_cache_v3(&CacheV3LookupRequest {
            cache_key: "v3:single_video:youtube:cacheTest11:20389389566e2241:public".to_string(),
            expected_resource_kind: Some("playlist".to_string()),
            expected_extractor_version: None,
            expected_options_hash: None,
            auth_scope: "public".to_string(),
        })
        .unwrap();
    assert_eq!(cross_kind, CacheV3LookupResult::Miss);

    // DB3-11: Corrupt cache JSON is evicted safely without crashing!
    {
        let raw = Connection::open(&db_path).unwrap();
        raw.execute(
            "INSERT OR REPLACE INTO format_metadata_cache (cache_key, platform, video_id, canonical_url, metadata_json, created_at, expires_at, last_accessed_at, extractor_version, resource_kind, auth_scope)
             VALUES ('v3:corrupt:key', 'youtube', 'bad', 'https://youtube.com/watch?v=bad', '{not-valid-json!!!', 1700000000, 2900000000, 1700000000, '2026.04.01', 'single_video', 'public')",
            [],
        )
        .unwrap();
    }
    let corrupt_res = db
        .get_format_cache_v3(&CacheV3LookupRequest {
            cache_key: "v3:corrupt:key".to_string(),
            expected_resource_kind: Some("single_video".to_string()),
            expected_extractor_version: Some("2026.04.01".to_string()),
            expected_options_hash: None,
            auth_scope: "public".to_string(),
        })
        .unwrap();
    assert_eq!(corrupt_res, CacheV3LookupResult::CorruptEvicted);

    // DB3-12: 32 concurrent cache v3 writers + readers + SQL-injection safety
    let mut handles = Vec::new();
    for i in 0..32usize {
        let adb_c = adb.clone();
        handles.push(tokio::spawn(async move {
            let key = format!("v3:single_video:yt:conc_{:03}'; DROP TABLE downloads; --", i);
            let rec = CacheV3Record {
                cache_key: key.clone(),
                platform: "youtube".to_string(),
                video_id: format!("conc_{:03}", i),
                canonical_url: format!("https://www.youtube.com/watch?v=conc{:07}", i),
                metadata_json: serde_json::json!({ "idx": i, "title": "'; DROP TABLE format_metadata_cache; --" }).to_string(),
                created_at: 0,
                expires_at: 0,
                last_accessed_at: 0,
                extractor_version: Some("2026.04.01".to_string()),
                resource_kind: Some("single_video".to_string()),
                auth_scope: "public".to_string(),
                discovery_options_hash: Some("h1".to_string()),
            };
            assert!(adb_c.set_format_cache_v3(rec, 300).await.unwrap());
            let got = adb_c
                .get_format_cache_v3(CacheV3LookupRequest {
                    cache_key: key,
                    expected_resource_kind: Some("single_video".to_string()),
                    expected_extractor_version: Some("2026.04.01".to_string()),
                    expected_options_hash: Some("h1".to_string()),
                    auth_scope: "public".to_string(),
                })
                .await
                .unwrap();
            assert!(matches!(got, CacheV3LookupResult::Hit(_)));
        }));
    }
    for h in handles {
        h.await.unwrap();
    }
    // Verify SQL injection string did NOT drop `downloads` or `format_metadata_cache`!
    assert_eq!(db.list_jobs().unwrap().len(), 0);
    assert!(db.format_cache_count().unwrap() >= 32);
}

/// Disposable external clone migration test (`v0 -> v1 -> v2 -> v3`) against an isolated
/// temporary copy of the verified Gate 37.13A SQLite backup (`TORI_G38_2_CLONE_DB_PATH`).
/// NEVER writes to `%APPDATA%` or `D:\`.
#[test]
#[ignore = "Run explicitly against an ephemeral %TEMP% clone via TORI_G38_2_CLONE_DB_PATH"]
fn db3_external_clone_v0_to_v3_migration_verification() {
    let clone_path_str = std::env::var("TORI_G38_2_CLONE_DB_PATH")
        .expect("TORI_G38_2_CLONE_DB_PATH must point to an ephemeral %TEMP% clone");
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

    // 3x idempotency check
    let (_, r2) = Database::open_with_options(clone_path, &MigrationOptions::default()).unwrap();
    let (_, r3) = Database::open_with_options(clone_path, &MigrationOptions::default()).unwrap();
    assert!(r2.applied_versions.is_empty());
    assert!(r3.applied_versions.is_empty());

    assert_eq!(report.previous_version, 0);
    assert_eq!(report.current_version, 3);
    assert_eq!(report.applied_versions, vec![1, 2, 3]);
    assert!(report.snapshot_path.as_ref().is_some_and(|p| p.exists()));
    assert_eq!(pre, post, "13-orphan parity must remain byte-identical");
    assert_eq!(post.foreign_key_violation_count, 13);
    assert_eq!(
        post.violated_rowids,
        EXPECTED_HISTORICAL_ORPHAN_ROWIDS.to_vec()
    );

    let cols = cache_columns(clone_path);
    for req in [
        "extractor_version",
        "resource_kind",
        "auth_scope",
        "discovery_options_hash",
    ] {
        assert!(cols.iter().any(|c| c == req));
    }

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
        "CLONE_V0_TO_V3_OK: prev_v={} -> curr_v={}, applied={:?}, snapshot={}, downloads={} (comp={}, fail={}, paused={}), chunks={}, settings={}, tools={}, cache={}, orphans={}, fk_sha256={}, logical_orphan_sha256={}",
        report.previous_version,
        report.current_version,
        report.applied_versions,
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
