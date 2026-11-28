//! Gate 38.5 HTTP Range, Entity Validation, Retry, and Pause/Resume Integration Tests.
//!
//! Covers:
//! - HTTP-01..10 (Range protocol compliance, Content-Range, 200 fallback, 416, encoding)
//! - VAL-01..06 (Strong/Weak ETags, Last-Modified, If-Range, Resource Changed)
//! - RET-01..07 (Retry-After seconds/date, backoff, cancellation, reset recovery)
//! - RES-01..12 (Pause/resume lifecycle, RunId generation fencing, crash reconciliation)

#[path = "support/http_test_server.rs"]
mod http_test_server;

use http_test_server::{ContentRangeMode, HttpTestServer, ServerBehavior};
use reqwest::header::{
    HeaderMap, ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_RANGE, ETAG,
    LAST_MODIFIED,
};
use reqwest::Client;
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tempfile::tempdir;
use tokio_util::sync::CancellationToken;

use tdm_core::v2::capabilities::CollisionPolicy;
use tdm_core::v2::error::V2Error;
use tdm_core::v2::state::{RunId, TaskStage};
use tdm_core::v2::transfer::checkpoint::TransferCheckpoint;
use tdm_core::v2::transfer::chunk::ChunkScheduler;
use tdm_core::v2::transfer::range::{
    Range416Resolution, RangeFallbackAction, RangeValidator, ValidatedContentRange,
};
use tdm_core::v2::transfer::retry::{
    classify_http_status, classify_transfer_error, compute_backoff, interruptible_sleep,
    ErrorClassification, RetryAfterSpec,
};
use tdm_core::v2::transfer::session::TransferSession;
use tdm_core::v2::transfer::validator::{EntityTag, EntityValidators};
use tdm_core::v2::transfer::writer::DurableFileWriter;
use tdm_core::Database;

fn make_synthetic_payload(size: usize) -> Vec<u8> {
    (0..size).map(|i| (i % 251) as u8).collect()
}

// =========================================================================
// HTTP-01..10: HTTP RANGE PROTOCOL COMPLIANCE
// =========================================================================

#[tokio::test]
async fn test_http_01_single_stream_download() {
    let payload = make_synthetic_payload(64 * 1024); // 64 KiB
    let server = HttpTestServer::start(payload.clone(), ServerBehavior::default()).await;
    let client = Client::new();

    let resp = client.get(&server.url()).send().await.unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    let bytes = resp.bytes().await.unwrap();
    assert_eq!(bytes.as_ref(), &payload[..]);
}

#[tokio::test]
async fn test_http_02_four_range_download() {
    let total_size = 1024 * 1024; // 1 MiB
    let payload = make_synthetic_payload(total_size);
    let server = HttpTestServer::start(payload.clone(), ServerBehavior::default()).await;
    let client = Client::new();

    let scheduler = ChunkScheduler::new("task-http-02", Some(total_size as u64), 4);
    let chunks = scheduler.snapshot_chunks().await;
    assert_eq!(chunks.len(), 4);

    let mut reassembled = vec![0u8; total_size];

    for c in chunks {
        let req = client.get(&server.url());
        let req = RangeValidator::apply_range_headers(req, c.start_byte, c.end_byte);
        let resp = req.send().await.unwrap();
        assert_eq!(resp.status(), reqwest::StatusCode::PARTIAL_CONTENT);

        let validated_cr = RangeValidator::validate_206_response(
            resp.headers(),
            c.start_byte,
            c.end_byte,
            Some(total_size as u64),
        )
        .unwrap();

        assert_eq!(validated_cr.start, c.start_byte);
        assert_eq!(validated_cr.end, c.end_byte);

        let data = resp.bytes().await.unwrap();
        let s = c.start_byte as usize;
        let e = (c.end_byte as usize) + 1;
        reassembled[s..e].copy_from_slice(&data);
    }

    assert_eq!(reassembled, payload);
}

#[tokio::test]
async fn test_http_03_eight_range_download() {
    let total_size = 2 * 1024 * 1024; // 2 MiB
    let payload = make_synthetic_payload(total_size);
    let server = HttpTestServer::start(payload.clone(), ServerBehavior::default()).await;
    let client = Client::new();

    let scheduler = ChunkScheduler::new("task-http-03", Some(total_size as u64), 8);
    let chunks = scheduler.snapshot_chunks().await;
    assert_eq!(chunks.len(), 8);

    let mut reassembled = vec![0u8; total_size];
    for c in chunks {
        let req = client.get(&server.url());
        let req = RangeValidator::apply_range_headers(req, c.start_byte, c.end_byte);
        let resp = req.send().await.unwrap();
        assert_eq!(resp.status(), reqwest::StatusCode::PARTIAL_CONTENT);

        let data = resp.bytes().await.unwrap();
        let s = c.start_byte as usize;
        let e = (c.end_byte as usize) + 1;
        reassembled[s..e].copy_from_slice(&data);
    }

    assert_eq!(reassembled, payload);
}

#[tokio::test]
async fn test_http_04_correct_content_range() {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_RANGE, "bytes 0-1023/4096".parse().unwrap());
    headers.insert(CONTENT_LENGTH, "1024".parse().unwrap());

    let res = RangeValidator::validate_206_response(&headers, 0, 1023, Some(4096)).unwrap();
    assert_eq!(res.start, 0);
    assert_eq!(res.end, 1023);
    assert_eq!(res.total, Some(4096));
}

#[tokio::test]
async fn test_http_05_incorrect_content_range() {
    let mut headers = HeaderMap::new();
    // Server claims range starts at 500 when client asked for 0
    headers.insert(CONTENT_RANGE, "bytes 500-1023/4096".parse().unwrap());
    headers.insert(CONTENT_LENGTH, "524".parse().unwrap());

    let err = RangeValidator::validate_206_response(&headers, 0, 1023, Some(4096)).unwrap_err();
    assert!(matches!(err, V2Error::InvalidRange(_)));
}

#[tokio::test]
async fn test_http_06_server_ignores_range_and_returns_200() {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_LENGTH, "10000".parse().unwrap());

    // Requested byte 2000 to 5000, but server returned 200 with full content
    let err = RangeValidator::evaluate_200_fallback(2000, 5000, Some(10000), &headers).unwrap_err();
    assert!(matches!(err, V2Error::InvalidRange(_)));
}

#[tokio::test]
async fn test_http_07_http_416_with_complete_file() {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_RANGE, "bytes */5000".parse().unwrap());

    // Local file already has 5000 bytes; server returns 416 -> AlreadyComplete!
    let res = RangeValidator::evaluate_416_response(5000, Some(5000), &headers);
    assert_eq!(
        res,
        Range416Resolution::AlreadyComplete { total_bytes: 5000 }
    );
}

#[tokio::test]
async fn test_http_08_http_416_with_incomplete_file() {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_RANGE, "bytes */5000".parse().unwrap());

    // Local file only has 3000 bytes, but requested range was beyond EOF -> Stale!
    let res = RangeValidator::evaluate_416_response(3000, Some(5000), &headers);
    assert_eq!(
        res,
        Range416Resolution::StaleRangeRequested {
            requested_offset: 3000,
            server_total: Some(5000),
        }
    );
}

#[tokio::test]
async fn test_http_09_unknown_content_length() {
    let scheduler = ChunkScheduler::new("task-unknown", None, 4);
    let chunks = scheduler.snapshot_chunks().await;
    // Unknown total length must plan exactly 1 open-ended chunk (single stream)
    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks[0].start_byte, 0);
}

#[tokio::test]
async fn test_http_10_changed_representation_encoding() {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_RANGE, "bytes 0-1023/4096".parse().unwrap());
    headers.insert(CONTENT_ENCODING, "gzip".parse().unwrap());

    // Expecting byte-exact identity; unexpected gzip encoding must be rejected!
    let err = RangeValidator::validate_206_response(&headers, 0, 1023, Some(4096)).unwrap_err();
    assert!(matches!(err, V2Error::InvalidRange(_)));
}

// =========================================================================
// VAL-01..06: ENTITY VALIDATORS AND CONDITIONAL REQUESTS
// =========================================================================

#[test]
fn test_val_01_strong_etag_resume() {
    let strong = EntityTag::parse("\"strong-hash-12345\"").unwrap();
    assert!(strong.is_strong());
    assert!(!strong.is_weak());
    assert_eq!(strong.opaque_tag(), "strong-hash-12345");

    let val = EntityValidators {
        etag: Some(strong),
        last_modified: None,
        total_bytes: Some(1000),
    };
    assert!(val.has_strong_validator());
}

#[test]
fn test_val_02_weak_etag_rejection() {
    let weak = EntityTag::parse("W/\"weak-hash-67890\"").unwrap();
    assert!(weak.is_weak());
    assert!(!weak.is_strong());

    let val = EntityValidators {
        etag: Some(weak),
        last_modified: None,
        total_bytes: Some(1000),
    };
    // Weak ETag alone does not provide a strong validator guarantee for byte-exact If-Range
    assert!(!val.has_strong_validator());
}

#[test]
fn test_val_03_last_modified_resume() {
    let val = EntityValidators {
        etag: None,
        last_modified: Some("Sun, 28 Nov 2026 12:00:00 GMT".to_string()),
        total_bytes: Some(5000),
    };
    assert!(val.has_strong_validator());
}

#[test]
fn test_val_04_if_range_mismatch() {
    let val = EntityValidators {
        etag: Some(EntityTag::parse("\"expected-tag\"").unwrap()),
        last_modified: None,
        total_bytes: Some(5000),
    };

    let mut headers = HeaderMap::new();
    headers.insert(ETAG, "\"different-server-tag\"".parse().unwrap());

    let err = val.validate_response(&headers).unwrap_err();
    assert!(matches!(err, V2Error::ResourceChanged { .. }));
}

#[test]
fn test_val_05_resource_changes_during_transfer() {
    let val = EntityValidators {
        etag: Some(EntityTag::parse("\"tag-v1\"").unwrap()),
        last_modified: Some("Sun, 28 Nov 2026 12:00:00 GMT".to_string()),
        total_bytes: Some(5000),
    };

    let mut headers = HeaderMap::new();
    headers.insert(
        LAST_MODIFIED,
        "Sun, 28 Nov 2026 13:00:00 GMT".parse().unwrap(),
    );

    let err = val.validate_response(&headers).unwrap_err();
    assert!(matches!(err, V2Error::ResourceChanged { .. }));
}

#[test]
fn test_val_06_no_reliable_validator() {
    let val = EntityValidators::default();
    assert!(!val.has_validator());
    assert!(!val.has_strong_validator());
}

// =========================================================================
// RET-01..07: RETRY-AFTER, BACKOFF AND ERROR CLASSIFICATION
// =========================================================================

#[test]
fn test_ret_01_http_429_retry_after_seconds() {
    let mut headers = HeaderMap::new();
    headers.insert("Retry-After", "120".parse().unwrap());

    let spec = RetryAfterSpec::from_headers(&headers).unwrap();
    assert_eq!(spec.requested_delay, Duration::from_secs(120));

    let classification = classify_http_status(429, Some(&headers));
    assert!(classification.is_transient());
}

#[test]
fn test_ret_02_http_503_retry_after_date() {
    let mut headers = HeaderMap::new();
    // HTTP-date 60 seconds into future
    let future_date = (chrono::Utc::now() + chrono::Duration::seconds(60)).to_rfc2822();
    headers.insert("Retry-After", future_date.parse().unwrap());

    let spec = RetryAfterSpec::from_headers(&headers).unwrap();
    assert!(spec.requested_delay.as_secs() >= 55 && spec.requested_delay.as_secs() <= 65);

    let classification = classify_http_status(503, Some(&headers));
    assert!(classification.is_transient());
}

#[test]
fn test_ret_03_exponential_backoff() {
    let b0 = compute_backoff(0, 1000, 30000, None);
    let b1 = compute_backoff(1, 1000, 30000, None);
    let b2 = compute_backoff(2, 1000, 30000, None);

    assert!(b1 >= b0);
    assert!(b2 >= b1);
    assert!(b2 <= Duration::from_millis(30000));
}

#[test]
fn test_ret_04_maximum_retry_limit() {
    let capped = compute_backoff(15, 1000, 10000, None);
    assert_eq!(capped, Duration::from_millis(10000));
}

#[tokio::test]
async fn test_ret_05_cancel_during_backoff() {
    let cancel = CancellationToken::new();
    let cancel_c = cancel.clone();

    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        cancel_c.cancel();
    });

    let start = std::time::Instant::now();
    let res = interruptible_sleep(Duration::from_secs(10), &cancel).await;
    assert!(res.is_err());
    assert_eq!(res.unwrap_err(), V2Error::TransferCancelled);
    assert!(start.elapsed() < Duration::from_millis(500));
}

#[test]
fn test_ret_06_permanent_error_no_retry() {
    let c404 = classify_http_status(404, None);
    assert!(c404.is_permanent());

    let c401 = classify_http_status(401, None);
    assert!(c401.is_permanent());
}

#[tokio::test]
async fn test_ret_07_connection_reset_and_recovery() {
    let payload = make_synthetic_payload(1024);
    let server = HttpTestServer::start(
        payload.clone(),
        ServerBehavior {
            connection_reset: true,
            ..Default::default()
        },
    )
    .await;

    let client = Client::new();
    let res = client.get(&server.url()).send().await;
    assert!(res.is_err()); // Connection was reset

    // Now update server behavior to recover
    server.update_behavior(ServerBehavior::default()).await;
    let ok_resp = client.get(&server.url()).send().await.unwrap();
    assert_eq!(ok_resp.status(), reqwest::StatusCode::OK);
}

// =========================================================================
// RES-01..12: PAUSE / RESUME / CANCELLATION / CRASH RECONCILIATION
// =========================================================================

#[tokio::test]
async fn test_res_01_pause_single_stream() {
    let session = Arc::new(TransferSession::new("task-res-01", RunId::INITIAL));
    assert_eq!(session.stage().await, TaskStage::Ready);

    session.transition_to(TaskStage::Downloading).await;
    session.initiate_pause().await.unwrap();
    assert_eq!(session.stage().await, TaskStage::Paused);
}

#[tokio::test]
async fn test_res_02_resume_single_stream() {
    let session = Arc::new(TransferSession::new("task-res-02", RunId::INITIAL));
    session.transition_to(TaskStage::Paused).await;

    let next_run = session.initiate_resume().await.unwrap();
    assert_eq!(next_run.value(), 2);
    assert_eq!(session.stage().await, TaskStage::Downloading);
}

#[tokio::test]
async fn test_res_03_pause_multichunk() {
    let session = Arc::new(TransferSession::new("task-res-03", RunId::INITIAL));
    let run = session.active_run_id();

    // Spawn 4 mock workers
    let g1 = session.enter_worker(run).unwrap();
    let g2 = session.enter_worker(run).unwrap();
    assert_eq!(session.active_worker_count(), 2);

    let session_c = Arc::clone(&session);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        drop(g1);
        drop(g2);
    });

    session_c.initiate_pause().await.unwrap();
    assert_eq!(session_c.stage().await, TaskStage::Paused);
    assert_eq!(session_c.active_worker_count(), 0);
}

#[tokio::test]
async fn test_res_04_resume_multichunk() {
    let session = Arc::new(TransferSession::new("task-res-04", RunId::INITIAL));
    session.initiate_pause().await.unwrap();

    let new_run = session.initiate_resume().await.unwrap();
    assert_eq!(new_run.value(), 2);

    // New workers enter under new RunId
    let g = session.enter_worker(new_run).unwrap();
    assert_eq!(session.active_worker_count(), 1);
    drop(g);
}

#[tokio::test]
async fn test_res_05_pause_resume_race() {
    let session = Arc::new(TransferSession::new("task-res-05", RunId::INITIAL));
    session.transition_to(TaskStage::Downloading).await;

    // Concurrently pause and resume
    let s1 = Arc::clone(&session);
    let s2 = Arc::clone(&session);

    let h1 = tokio::spawn(async move { s1.initiate_pause().await });
    let h2 = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(10)).await;
        s2.initiate_resume().await
    });

    let _ = tokio::join!(h1, h2);
    // Session state remains valid and consistent
    let stage = session.stage().await;
    assert!(stage == TaskStage::Paused || stage == TaskStage::Downloading);
}

#[tokio::test]
async fn test_res_06_cancel_while_writing() {
    let session = Arc::new(TransferSession::new("task-res-06", RunId::INITIAL));
    session.transition_to(TaskStage::Downloading).await;

    let cancel = session.current_cancel_token().await;
    assert!(!cancel.is_cancelled());

    session.initiate_cancel().await.unwrap();
    assert!(cancel.is_cancelled());
    assert_eq!(session.stage().await, TaskStage::Canceled);
}

#[test]
fn test_res_07_old_run_id_rejected() {
    let session = Arc::new(TransferSession::new("task-res-07", RunId::new(5).unwrap()));
    let stale_run = RunId::new(4).unwrap();

    let err = session.validate_worker_generation(stale_run).unwrap_err();
    assert!(matches!(
        err,
        V2Error::StaleRunRejected {
            incoming: 4,
            active: 5
        }
    ));
}

#[test]
fn test_res_08_crash_and_resume() {
    assert_eq!(
        TaskStage::Downloading.reconcile_after_crash(),
        TaskStage::Paused
    );
    assert_eq!(
        TaskStage::Processing.reconcile_after_crash(),
        TaskStage::Failed
    );
    assert_eq!(
        TaskStage::Verifying.reconcile_after_crash(),
        TaskStage::Failed
    );
    assert_eq!(
        TaskStage::Finalizing.reconcile_after_crash(),
        TaskStage::Failed
    );
    assert_eq!(
        TaskStage::Completed.reconcile_after_crash(),
        TaskStage::Completed
    );
}

#[tokio::test]
async fn test_res_09_checkpoint_file_reconciliation() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("test.sqlite");
    let db = Database::open(&db_path).unwrap();

    let part_path = dir.path().join("file.tdm-part");
    // Physical file is 2048 bytes
    fs::write(&part_path, vec![0u8; 2048]).unwrap();

    let now = chrono::Utc::now();
    let job_id = "reconcile-job-01";
    let dummy_job = tdm_core::DownloadJob {
        id: job_id.to_string(),
        url: "http://example.com/test".to_string(),
        resolved_url: None,
        filename: "file.bin".to_string(),
        target_path: dir.path().join("file.bin").to_string_lossy().to_string(),
        temp_path: part_path.to_string_lossy().to_string(),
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
    };
    db.insert_job(&dummy_job).unwrap();

    // Save a chunk claiming 4096 bytes written (more than physical file!)
    let chunk = tdm_core::ChunkRecord {
        id: None,
        download_id: job_id.to_string(),
        chunk_index: 0,
        start_byte: 0,
        end_byte: 4095,
        written_bytes: 4096,
        is_complete: true,
    };
    db.save_chunks(&[chunk]).unwrap();

    let reconciled = TransferCheckpoint::load_and_reconcile(&db, job_id, &part_path)
        .unwrap()
        .unwrap();

    // Reconciled chunk must clamp written_bytes to physical file len (2048) and mark incomplete!
    assert_eq!(reconciled.chunks[0].written_bytes, 2048);
    assert!(!reconciled.chunks[0].is_complete);
}

#[tokio::test]
async fn test_res_10_no_duplicate_bytes() {
    let scheduler = ChunkScheduler::new("task-res-10", Some(10000), 4);
    scheduler.update_progress(0, 2500, true).await;
    scheduler.update_progress(1, 2500, true).await;

    let committed = scheduler.total_committed_bytes().await;
    assert_eq!(committed, 5000);
}

#[test]
fn test_res_11_resource_changed_while_paused() {
    let val = EntityValidators {
        etag: Some(EntityTag::parse("\"hash-version-1\"").unwrap()),
        last_modified: None,
        total_bytes: Some(1000),
    };

    let mut headers = HeaderMap::new();
    headers.insert(ETAG, "\"hash-version-2\"".parse().unwrap());

    let err = val.validate_response(&headers).unwrap_err();
    assert!(matches!(err, V2Error::ResourceChanged { .. }));
}

#[test]
fn test_res_12_invalid_partial_recovery() {
    let chunks = vec![
        tdm_core::ChunkRecord {
            id: None,
            download_id: "test".to_string(),
            chunk_index: 0,
            start_byte: 0,
            end_byte: 1000,
            written_bytes: 1001,
            is_complete: true,
        },
        tdm_core::ChunkRecord {
            id: None,
            download_id: "test".to_string(),
            chunk_index: 1,
            start_byte: 2000, // GAP between 1000 and 2000!
            end_byte: 3000,
            written_bytes: 1001,
            is_complete: true,
        },
    ];

    let err = ChunkScheduler::validate_chunk_invariants(&chunks, Some(3001)).unwrap_err();
    assert!(matches!(err, V2Error::ProgressInvariant(_)));
}
