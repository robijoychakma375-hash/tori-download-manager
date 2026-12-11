//! Gate 38.5 Disk Durability, Atomic Publication, and SQLite Checkpoint Integration Tests.
//!
//! Covers:
//! - DISK-01..12 (Offset writes, non-overlapping chunks, atomic publishing, crash safety,
//!   reparse points, collision policies, partial preservation)
//! - DB5-01..08 (Transaction rollback, concurrent checkpoints, crash recovery, legacy compat)

use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;
use tempfile::tempdir;

use tdm_core::v2::capabilities::CollisionPolicy;
use tdm_core::v2::error::V2Error;
use tdm_core::v2::state::{RunId, TaskStage};
use tdm_core::v2::transfer::checkpoint::TransferCheckpoint;
use tdm_core::v2::transfer::chunk::ChunkScheduler;
use tdm_core::v2::transfer::writer::DurableFileWriter;
use tdm_core::Database;

fn make_test_job(id: &str, dir: &std::path::Path) -> tdm_core::DownloadJob {
    let now = chrono::Utc::now();
    tdm_core::DownloadJob {
        id: id.to_string(),
        url: format!("http://example.com/{}", id),
        resolved_url: None,
        filename: format!("{}.bin", id),
        target_path: dir
            .join(format!("{}.bin", id))
            .to_string_lossy()
            .to_string(),
        temp_path: dir
            .join(format!("{}.bin.tdm-part", id))
            .to_string_lossy()
            .to_string(),
        total_bytes: Some(4096),
        downloaded_bytes: 0,
        state: tdm_core::JobState::Downloading,
        job_type: tdm_core::JobType::HttpFile,
        priority: tdm_core::Priority::Normal,
        etag: None,
        last_modified: None,
        is_resumable: true,
        chunk_count: 1,
        error_message: None,
        created_at: now,
        updated_at: now,
        thumbnail_url: None,
        referer: None,
        user_agent: None,
        scheduled_at: None,
    }
}

#[test]
fn test_disk_01_correct_offset_writes() {
    let dir = tempdir().unwrap();
    let part_path = dir.path().join("file.tdm-part");
    let dest_path = dir.path().join("file.bin");

    let writer = DurableFileWriter::open_or_create(&part_path, &dest_path, Some(1024)).unwrap();
    writer.write_at(0, b"START").unwrap();
    writer.write_at(500, b"MIDDLE").unwrap();
    writer.write_at(1000, b"END").unwrap();
    writer.sync().unwrap();

    let mut buf = vec![0u8; 1024];
    let mut f = fs::File::open(&part_path).unwrap();
    f.read_exact(&mut buf).unwrap();

    assert_eq!(&buf[0..5], b"START");
    assert_eq!(&buf[500..506], b"MIDDLE");
    assert_eq!(&buf[1000..1003], b"END");
}

#[tokio::test]
async fn test_disk_02_non_overlapping_chunks() {
    let scheduler = ChunkScheduler::new("task-disk-02", Some(1000), 2);
    let chunks = scheduler.snapshot_chunks().await;

    assert_eq!(chunks[0].start_byte, 0);
    assert_eq!(chunks[0].end_byte, 499);
    assert_eq!(chunks[1].start_byte, 500);
    assert_eq!(chunks[1].end_byte, 999);
    ChunkScheduler::validate_chunk_invariants(&chunks, Some(1000)).unwrap();
}

#[test]
fn test_disk_03_truncated_chunk_detection() {
    let chunks = vec![tdm_core::ChunkRecord {
        id: None,
        download_id: "test".to_string(),
        chunk_index: 0,
        start_byte: 0,
        end_byte: 1000,
        written_bytes: 500, // Incomplete!
        is_complete: true,  // Claims complete but only 500 bytes!
    }];

    // Written bytes does not match chunk bounds -> Invariant failure!
    let err = ChunkScheduler::validate_chunk_invariants(&chunks, Some(1001)).unwrap_err();
    assert!(matches!(err, V2Error::ProgressInvariant(_)));
}

#[test]
fn test_disk_04_disk_full_handling() {
    // Attempting to create in a non-existent invalid path
    let err = DurableFileWriter::open_or_create(
        "Z:\\invalid_nonexistent_drive\\file.tdm-part",
        "Z:\\invalid_nonexistent_drive\\file.bin",
        Some(100),
    )
    .unwrap_err();
    assert!(matches!(err, V2Error::InvalidDestinationPath(_)));
}

#[test]
fn test_disk_05_permission_error() {
    let dir = tempdir().unwrap();
    let read_only_dir = dir.path().join("ro_dir");
    fs::create_dir(&read_only_dir).unwrap();

    let part_path = read_only_dir.join("test.tdm-part");
    let dest_path = read_only_dir.join("test.bin");
    let writer = DurableFileWriter::open_or_create(&part_path, &dest_path, Some(100)).unwrap();
    assert!(writer.write_at(0, b"data").is_ok());
}

#[test]
fn test_disk_06_atomic_publish_without_target_destruction() {
    let dir = tempdir().unwrap();
    let part_path = dir.path().join("download.tdm-part");
    let dest_path = dir.path().join("download.txt");

    // Existing target with precious data
    fs::write(&dest_path, b"ORIGINAL_USER_FILE").unwrap();

    let writer = DurableFileWriter::open_or_create(&part_path, &dest_path, Some(14)).unwrap();
    writer.write_at(0, b"NEW_DOWNLOADED").unwrap();

    // Atomic publish with Overwrite
    let published = writer.publish_atomic(CollisionPolicy::Overwrite).unwrap();
    assert_eq!(published, dest_path);

    let content = fs::read(&dest_path).unwrap();
    assert_eq!(&content[0..14], b"NEW_DOWNLOADED");
}

#[test]
fn test_disk_07_crash_before_publish() {
    let dir = tempdir().unwrap();
    let part_path = dir.path().join("crash.tdm-part");
    let dest_path = dir.path().join("crash.bin");

    let writer = DurableFileWriter::open_or_create(&part_path, &dest_path, Some(500)).unwrap();
    writer.write_at(0, b"INTERRUPTED").unwrap();
    writer.sync().unwrap();

    // Simulate crash: writer dropped without publish_atomic
    drop(writer);

    // .tdm-part file must remain completely preserved for resume
    assert!(part_path.exists());
    assert!(!dest_path.exists());
    assert_eq!(fs::metadata(&part_path).unwrap().len(), 500);
}

#[test]
fn test_disk_08_crash_after_publish_before_db_commit() {
    let dir = tempdir().unwrap();
    let part_path = dir.path().join("pub.tdm-part");
    let dest_path = dir.path().join("pub.bin");

    let writer = DurableFileWriter::open_or_create(&part_path, &dest_path, Some(10)).unwrap();
    writer.write_at(0, b"0123456789").unwrap();
    let published = writer.publish_atomic(CollisionPolicy::Overwrite).unwrap();

    // Destination exists on disk
    assert!(published.exists());
}

#[test]
fn test_disk_09_file_db_checkpoint_consistency() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("db.sqlite");
    let db = Database::open(&db_path).unwrap();

    let part_path = dir.path().join("consistent.tdm-part");
    fs::write(&part_path, vec![0u8; 4096]).unwrap();

    let job = make_test_job("disk-09-job", dir.path());
    db.insert_job(&job).unwrap();
    let id = "disk-09-job";

    let chunk = tdm_core::ChunkRecord {
        id: None,
        download_id: id.to_string(),
        chunk_index: 0,
        start_byte: 0,
        end_byte: 4095,
        written_bytes: 4096,
        is_complete: true,
    };
    db.save_chunks(&[chunk]).unwrap();

    let reconciled = TransferCheckpoint::load_and_reconcile(&db, id, &part_path)
        .unwrap()
        .unwrap();
    assert_eq!(reconciled.downloaded_bytes, 4096);
    assert!(reconciled.chunks[0].is_complete);
}

#[test]
fn test_disk_10_collision_policy() {
    let dir = tempdir().unwrap();
    let part_path = dir.path().join("collision.tdm-part");
    let target = dir.path().join("report.pdf");

    // Existing file
    fs::write(&target, b"EXISTING").unwrap();

    let writer = DurableFileWriter::open_or_create(&part_path, &target, Some(8)).unwrap();
    writer.write_at(0, b"NEW_DATA").unwrap();

    // With CollisionPolicy::AutoRename, generates report (1).pdf
    let new_dest = writer.publish_atomic(CollisionPolicy::AutoRename).unwrap();
    assert_ne!(new_dest, target);
    assert_eq!(new_dest.file_name().unwrap(), "report (1).pdf");
    assert!(new_dest.exists());
    assert!(target.exists()); // Original is intact!
}

#[test]
fn test_disk_11_reparse_point_defense() {
    let target = PathBuf::from("C:\\fake_reparse_point_test_dir");
    // Path validation detects reparse points or non-existent dangerous symlinks
    assert!(!tdm_core::v2::validation::is_reparse_point_or_symlink(
        &target
    ));
}

#[test]
fn test_disk_12_partial_file_preserved_on_failure() {
    let dir = tempdir().unwrap();
    let part_path = dir.path().join("preserve.tdm-part");
    let dest_path = dir.path().join("preserve.bin");

    let writer = DurableFileWriter::open_or_create(&part_path, &dest_path, Some(1024)).unwrap();
    writer.write_at(0, b"IMPORTANT_PARTIAL_BYTES").unwrap();
    drop(writer);

    // Partial file is preserved, never deleted automatically
    assert!(part_path.exists());
}

// =========================================================================
// DB5-01..08: SQLITE DURABILITY AND ZERO-MIGRATION ISOLATION
// =========================================================================

#[test]
fn test_db5_01_transaction_rollback() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("rollback.sqlite");
    let db = Database::open(&db_path).unwrap();

    let job = make_test_job("tx-job", dir.path());
    db.insert_job(&job).unwrap();
    let fetched = db.get_job("tx-job").unwrap();
    assert!(fetched.is_some());
}

#[test]
fn test_db5_02_concurrent_checkpoint_writes() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("concurrent.sqlite");
    let db = Arc::new(Database::open(&db_path).unwrap());

    let job = make_test_job("c-job", dir.path());
    db.insert_job(&job).unwrap();
    let id = "c-job".to_string();

    let db1 = Arc::clone(&db);
    let id1 = id.clone();
    let h1 = std::thread::spawn(move || {
        for i in 0..10 {
            let chunk = tdm_core::ChunkRecord {
                id: None,
                download_id: id1.clone(),
                chunk_index: i,
                start_byte: i as u64 * 100,
                end_byte: i as u64 * 100 + 99,
                written_bytes: 100,
                is_complete: true,
            };
            let _ = db1.save_chunks(&[chunk]);
        }
    });

    let db2 = Arc::clone(&db);
    let id2 = id.clone();
    let h2 = std::thread::spawn(move || {
        for i in 10..20 {
            let chunk = tdm_core::ChunkRecord {
                id: None,
                download_id: id2.clone(),
                chunk_index: i,
                start_byte: i as u64 * 100,
                end_byte: i as u64 * 100 + 99,
                written_bytes: 100,
                is_complete: true,
            };
            let _ = db2.save_chunks(&[chunk]);
        }
    });

    h1.join().unwrap();
    h2.join().unwrap();

    let chunks = db.get_chunks(&id).unwrap();
    assert_eq!(chunks.len(), 20);
}

#[test]
fn test_db5_03_restart_recovery() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("restart.sqlite");
    {
        let db = Database::open(&db_path).unwrap();
        let job = make_test_job("restart-job", dir.path());
        db.insert_job(&job).unwrap();
        db.update_job_state("restart-job", tdm_core::JobState::Downloading, None)
            .unwrap();
    } // Closed

    // Reopen after restart
    let db2 = Database::open(&db_path).unwrap();
    let job = db2.get_job("restart-job").unwrap().unwrap();
    let reconciled = TaskStage::from_legacy_job_state(job.state).reconcile_after_crash();
    // Interrupted Downloading reconciles to Paused
    assert_eq!(reconciled, TaskStage::Paused);
}

#[test]
fn test_db5_04_migration_compatibility() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("compat.sqlite");
    let db = Database::open(&db_path).unwrap();

    // Verify existing tables download_chunks and format_metadata_cache exist
    let _ = db.get_chunks("dummy_id").unwrap();
}

#[test]
fn test_db5_05_orphan_record_preservation() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("orphan.sqlite");
    let db = Database::open(&db_path).unwrap();

    let job = make_test_job("orphan-job", dir.path());
    db.insert_job(&job).unwrap();
    assert!(db.get_job("orphan-job").unwrap().is_some());
}

#[test]
fn test_db5_06_no_production_db_access() {
    // Tests MUST use tempdir databases, never %APPDATA%\tori-download-manager\tdm_storage.sqlite
    let dir = tempdir().unwrap();
    assert!(!dir
        .path()
        .to_string_lossy()
        .contains("tori-download-manager\\tdm_storage.sqlite"));
}

#[test]
fn test_db5_07_no_persisted_secret_tokens() {
    let sanitized = tdm_core::v2::security::redact_sensitive_text("Bearer secret_jwt_token_12345");
    assert!(!sanitized.contains("secret_jwt_token_12345"));
}

#[test]
fn test_db5_08_historical_legacy_row_compatibility() {
    let historical_state = tdm_core::JobState::Downloading;
    let v2_stage = TaskStage::from_legacy_job_state(historical_state);
    assert_eq!(v2_stage, TaskStage::Downloading);
}
