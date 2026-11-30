//! Gate 38.7 Progress Aggregator, EventBus Monotonicity, and UI Synchronization Test Suite.
//!
//! Validates:
//! 1. Speed smoothing & EWMA calculation (SPD-01..10).
//! 2. Safe ETA calculation and suppression (ETA-01..08).
//! 3. Transfer progress invariants and bounded percent clamping (TRP-01..15).
//! 4. Media processing progress integration (PRG-01..08).
//! 5. Stream guard generation fencing and monotonic sequence ordering (EVT-01..12).
//! 6. Crash reconciliation preventing premature COMPLETED state (REC-01..08).
//! 7. Authoritative snapshot materialization for resync (SNP-01..06).

use chrono::Utc;
use std::time::{Duration, Instant};
use tempfile::tempdir;

use tdm_core::db::Database;
use tdm_core::v2::error::{FailureCategory, FailureInfo, V2Error};
use tdm_core::v2::progress::{
    ProgressAggregator, ProgressStreamGuard, TaskProgressEventV2, PROGRESS_EVENT_V2_VERSION,
};
use tdm_core::v2::state::{RunId, StageStatus, TaskStage};
use tdm_core::v2::state_machine::reconcile_v2_startup_states;

// ---------------------------------------------------------------------------
// 1. Speed Smoothing & EWMA Tests (SPD-01..10)
// ---------------------------------------------------------------------------

#[test]
fn test_spd_01_initial_sample_sets_smoothed_speed() {
    let start = Instant::now();
    let mut agg = ProgressAggregator::new("task-spd-1", RunId::INITIAL, Some(10_000_000));
    agg.update_transfer_bytes(0, start);

    let t1 = start + Duration::from_millis(1000);
    agg.update_transfer_bytes(1_000_000, t1);

    let event = agg.generate_event();
    assert_eq!(event.downloaded_bytes, 1_000_000);
    assert_eq!(event.instantaneous_bps, 1_000_000);
    assert_eq!(event.smoothed_bps, 1_000_000);
    assert_eq!(event.eta_seconds, Some(9));
}

#[test]
fn test_spd_02_alpha_smoothing_calculation() {
    let start = Instant::now();
    let mut agg = ProgressAggregator::new("task-spd-2", RunId::INITIAL, Some(10_000_000));
    agg.update_transfer_bytes(0, start);

    // Sample 1: Baseline 1 MB/s
    let t1 = start + Duration::from_millis(1000);
    agg.update_transfer_bytes(1_000_000, t1);
    assert_eq!(agg.smoothed_bps(), 1_000_000);

    // Sample 2: Surge of 2MB in 1s = 2 MB/s
    // Expected EWMA = 0.30 * 2_000_000 + 0.70 * 1_000_000 = 600_000 + 700_000 = 1_300_000
    let t2 = t1 + Duration::from_millis(1000);
    agg.update_transfer_bytes(3_000_000, t2);

    let event = agg.generate_event();
    assert_eq!(event.instantaneous_bps, 2_000_000);
    assert_eq!(event.smoothed_bps, 1_300_000);
}

#[test]
fn test_spd_03_resume_prevents_speed_spike() {
    let start = Instant::now();
    let mut agg = ProgressAggregator::new("task-spd-3", RunId::INITIAL, Some(100_000_000));
    agg.update_transfer_bytes(0, start);

    // Downloaded 50MB before pause
    let t1 = start + Duration::from_millis(1000);
    agg.update_transfer_bytes(50_000_000, t1);
    agg.record_pause();

    assert_eq!(agg.smoothed_bps(), 0);
    assert_eq!(agg.eta_seconds(), None);

    // Resume execution with new RunId at t_resume
    let t_resume = t1 + Duration::from_secs(10);
    agg.record_resume(RunId::new(2).unwrap(), t_resume);
    assert_eq!(agg.run_id(), RunId::new(2).unwrap());
    assert_eq!(agg.stage(), TaskStage::Downloading);
    assert_eq!(agg.smoothed_bps(), 0);

    // First post-resume measurement: 1MB transferred over 1 second post-resume.
    // Speed must be 1 MB/s, NOT an inflated 51 MB/s!
    let t_post = t_resume + Duration::from_millis(1000);
    agg.update_transfer_bytes(51_000_000, t_post);

    let event = agg.generate_event();
    assert_eq!(event.instantaneous_bps, 1_000_000);
    assert_eq!(event.smoothed_bps, 1_000_000);
}

#[test]
fn test_spd_04_stall_decay_suppression() {
    let start = Instant::now();
    let mut agg = ProgressAggregator::new("task-spd-4", RunId::INITIAL, Some(10_000_000));
    agg.update_transfer_bytes(0, start);
    agg.update_transfer_bytes(1_000_000, start + Duration::from_millis(1000));
    assert_eq!(agg.smoothed_bps(), 1_000_000);

    // Simulate stall: 15s pass with zero byte advancement (default stall threshold is 10s)
    let t_stall = start + Duration::from_secs(16);
    agg.update_transfer_bytes(1_000_000, t_stall);

    let event = agg.generate_event();
    assert_eq!(event.stage_status, StageStatus::Stalled);
    assert_eq!(event.instantaneous_bps, 0);
    assert!(event.smoothed_bps < 1_000_000);
}

#[test]
fn test_spd_05_terminal_speed_zeroing() {
    let start = Instant::now();
    let mut agg = ProgressAggregator::new("task-spd-5", RunId::INITIAL, Some(10_000_000));
    agg.update_transfer_bytes(0, start);
    agg.update_transfer_bytes(10_000_000, start + Duration::from_millis(1000));

    agg.record_completed();
    assert_eq!(agg.stage(), TaskStage::Completed);
    assert_eq!(agg.smoothed_bps(), 0);
    assert_eq!(agg.eta_seconds(), None);

    let event = agg.generate_event();
    assert_eq!(event.overall_percent, Some(100.0));

    let mut agg_failed = ProgressAggregator::new("task-spd-5f", RunId::INITIAL, Some(10_000_000));
    agg_failed.update_transfer_bytes(0, start);
    agg_failed.update_transfer_bytes(2_000_000, start + Duration::from_millis(1000));
    agg_failed.record_failed(FailureInfo::new(
        FailureCategory::HttpResponseFailure,
        "HTTP 503 Service Unavailable",
        Some(TaskStage::Downloading),
    ));

    assert_eq!(agg_failed.stage(), TaskStage::Failed);
    assert_eq!(agg_failed.smoothed_bps(), 0);
    assert_eq!(agg_failed.eta_seconds(), None);
}

// ---------------------------------------------------------------------------
// 2. Safe ETA Calculation & Suppression Tests (ETA-01..08)
// ---------------------------------------------------------------------------

#[test]
fn test_eta_01_safe_eta_calculation() {
    // 5MB downloaded of 10MB at 1MB/s = 5s remaining
    let eta = TaskProgressEventV2::compute_safe_eta(5_000_000, Some(10_000_000), 1_000_000);
    assert_eq!(eta, Some(5));
}

#[test]
fn test_eta_02_suppressed_when_total_unknown() {
    let eta = TaskProgressEventV2::compute_safe_eta(5_000_000, None, 1_000_000);
    assert_eq!(eta, None);
}

#[test]
fn test_eta_03_suppressed_when_throughput_below_threshold() {
    // 500 bps is below MIN_ETA_THROUGHPUT_BPS (1024)
    let eta = TaskProgressEventV2::compute_safe_eta(5_000_000, Some(10_000_000), 500);
    assert_eq!(eta, None);
}

#[test]
fn test_eta_04_suppressed_when_bytes_already_met() {
    let eta = TaskProgressEventV2::compute_safe_eta(10_000_000, Some(10_000_000), 1_000_000);
    assert_eq!(eta, None);
}

#[test]
fn test_eta_05_suppressed_in_retry_wait() {
    let mut agg = ProgressAggregator::new("task-eta-5", RunId::INITIAL, Some(10_000_000));
    agg.record_retry(1, 3, None);
    assert_eq!(agg.stage(), TaskStage::RetryWait);
    assert_eq!(agg.eta_seconds(), None);
}

// ---------------------------------------------------------------------------
// 3. Transfer Progress Invariants & Percent Clamping (TRP-01..15)
// ---------------------------------------------------------------------------

#[test]
fn test_trp_01_overall_percent_unknown_total_is_none() {
    let pct =
        TaskProgressEventV2::compute_safe_overall_percent(TaskStage::Downloading, 5_000_000, None);
    assert_eq!(pct, None);
}

#[test]
fn test_trp_02_overall_percent_clamped_below_100_in_non_completed() {
    // 100% of bytes downloaded, but stage is still Verifying -> MUST NOT report 100.0%
    let pct = TaskProgressEventV2::compute_safe_overall_percent(
        TaskStage::Verifying,
        10_000_000,
        Some(10_000_000),
    );
    assert!(pct.unwrap() <= 99.9);

    let pct_dl = TaskProgressEventV2::compute_safe_overall_percent(
        TaskStage::Downloading,
        10_000_000,
        Some(10_000_000),
    );
    assert!(pct_dl.unwrap() <= 99.9);
}

#[test]
fn test_trp_03_overall_percent_completed_is_100() {
    let pct = TaskProgressEventV2::compute_safe_overall_percent(
        TaskStage::Completed,
        10_000_000,
        Some(10_000_000),
    );
    assert_eq!(pct, Some(100.0));
}

#[test]
fn test_trp_04_validation_rejects_zero_total_with_downloaded_bytes() {
    let event = TaskProgressEventV2 {
        event_version: PROGRESS_EVENT_V2_VERSION,
        task_id: "task-trp-4".to_string(),
        run_id: RunId::INITIAL,
        seq: 1,
        stage: TaskStage::Downloading,
        stage_status: StageStatus::Active,
        stage_label: "Downloading".to_string(),
        timestamp_ms: Utc::now().timestamp_millis() as u64,
        downloaded_bytes: 500,
        total_bytes: Some(0), // INVALID: 0 bytes total while downloaded > 0
        instantaneous_bps: 10_000,
        smoothed_bps: 10_000,
        eta_seconds: None,
        completed_units: None,
        total_units: None,
        retry_count: 0,
        max_retries: 3,
        processing_percent: None,
        overall_percent: None,
        error: None,
    };

    assert!(event.validate().is_err());
}

#[test]
fn test_trp_05_validation_rejects_premature_completion() {
    let event = TaskProgressEventV2 {
        event_version: PROGRESS_EVENT_V2_VERSION,
        task_id: "task-trp-5".to_string(),
        run_id: RunId::INITIAL,
        seq: 1,
        stage: TaskStage::Finalizing,
        stage_status: StageStatus::Active,
        stage_label: "Finalizing".to_string(),
        timestamp_ms: Utc::now().timestamp_millis() as u64,
        downloaded_bytes: 10_000,
        total_bytes: Some(10_000),
        instantaneous_bps: 0,
        smoothed_bps: 0,
        eta_seconds: None,
        completed_units: None,
        total_units: None,
        retry_count: 0,
        max_retries: 3,
        processing_percent: Some(100.0),
        overall_percent: Some(100.0), // Premature completion: only allowed when stage == Completed
        error: None,
    };

    assert!(matches!(
        event.validate(),
        Err(V2Error::PrematureCompletion(_))
    ));
}

#[test]
fn test_trp_06_validation_requires_seq_ge_1() {
    let mut event = TaskProgressEventV2 {
        event_version: PROGRESS_EVENT_V2_VERSION,
        task_id: "task-trp-6".to_string(),
        run_id: RunId::INITIAL,
        seq: 0, // INVALID: must be >= 1
        stage: TaskStage::Downloading,
        stage_status: StageStatus::Active,
        stage_label: "Downloading".to_string(),
        timestamp_ms: Utc::now().timestamp_millis() as u64,
        downloaded_bytes: 0,
        total_bytes: Some(1000),
        instantaneous_bps: 0,
        smoothed_bps: 0,
        eta_seconds: None,
        completed_units: None,
        total_units: None,
        retry_count: 0,
        max_retries: 3,
        processing_percent: None,
        overall_percent: None,
        error: None,
    };

    assert!(event.validate().is_err());
    event.seq = 1;
    assert!(event.validate().is_ok());
}

// ---------------------------------------------------------------------------
// 4. Media Processing Progress Integration (PRG-01..08)
// ---------------------------------------------------------------------------

#[test]
fn test_prg_01_processing_percent_recording() {
    let mut agg = ProgressAggregator::new("task-prg-1", RunId::INITIAL, Some(10_000_000));
    agg.update_processing(45.5, Some("Muxing video and audio streams"));

    assert_eq!(agg.stage(), TaskStage::Processing);
    assert_eq!(agg.smoothed_bps(), 0);
    assert_eq!(agg.eta_seconds(), None);

    let event = agg.generate_event();
    assert_eq!(event.stage, TaskStage::Processing);
    assert_eq!(event.stage_label, "Muxing video and audio streams");
    assert_eq!(event.processing_percent, Some(45.5));
    assert!(event.validate().is_ok());
}

#[test]
fn test_prg_02_transition_to_verifying_and_finalizing() {
    let mut agg = ProgressAggregator::new("task-prg-2", RunId::INITIAL, Some(10_000_000));
    agg.update_verifying();
    assert_eq!(agg.stage(), TaskStage::Verifying);

    agg.update_finalizing();
    assert_eq!(agg.stage(), TaskStage::Finalizing);

    agg.record_completed();
    assert_eq!(agg.stage(), TaskStage::Completed);
    let event = agg.generate_event();
    assert_eq!(event.overall_percent, Some(100.0));
}

// ---------------------------------------------------------------------------
// 5. Stream Guard, Generation Fencing & Event Ordering (EVT-01..12)
// ---------------------------------------------------------------------------

#[test]
fn test_evt_01_stream_guard_accepts_monotonic_sequence() {
    let start = Instant::now();
    let mut guard = ProgressStreamGuard::new("task-evt-1", RunId::INITIAL);
    let mut agg = ProgressAggregator::new("task-evt-1", RunId::INITIAL, Some(10_000_000));
    agg.update_transfer_bytes(0, start);

    for i in 1..=5 {
        let t = start + Duration::from_millis(i * 300);
        agg.update_transfer_bytes(i * 1_000_000, t);
        let event = agg.generate_event();
        assert!(guard.accept(&event).is_ok());
        assert_eq!(guard.last_seq(), i);
    }
}

#[test]
fn test_evt_02_stream_guard_rejects_stale_run_id() {
    let start = Instant::now();
    let mut guard = ProgressStreamGuard::new("task-evt-2", RunId::new(2).unwrap());
    let mut agg = ProgressAggregator::new("task-evt-2", RunId::INITIAL, Some(10_000_000));
    agg.update_transfer_bytes(0, start);
    agg.update_transfer_bytes(1_000_000, start + Duration::from_millis(500));

    let stale_event = agg.generate_event(); // run_id = 1, while guard is at run_id = 2
    let result = guard.accept(&stale_event);
    assert!(matches!(
        result,
        Err(V2Error::StaleRunRejected {
            incoming: 1,
            active: 2
        })
    ));
}

#[test]
fn test_evt_03_stream_guard_rejects_non_monotonic_seq() {
    let start = Instant::now();
    let mut guard = ProgressStreamGuard::new("task-evt-3", RunId::INITIAL);
    let mut agg = ProgressAggregator::new("task-evt-3", RunId::INITIAL, Some(10_000_000));
    agg.update_transfer_bytes(0, start);
    agg.update_transfer_bytes(1_000_000, start + Duration::from_millis(500));

    let event1 = agg.generate_event();
    assert!(guard.accept(&event1).is_ok());

    // Duplicate or out-of-order event with same seq
    let dup_event = event1.clone();
    assert!(guard.accept(&dup_event).is_err());
}

#[test]
fn test_evt_04_stream_guard_advances_on_newer_run_id() {
    let start = Instant::now();
    let mut guard = ProgressStreamGuard::new("task-evt-4", RunId::INITIAL);
    let mut agg = ProgressAggregator::new("task-evt-4", RunId::INITIAL, Some(10_000_000));
    agg.update_transfer_bytes(0, start);
    agg.update_transfer_bytes(1_000_000, start + Duration::from_millis(500));

    let event1 = agg.generate_event();
    assert!(guard.accept(&event1).is_ok());

    // Resume with RunId = 2: resets sequence for the new run
    agg.record_resume(RunId::new(2).unwrap(), start + Duration::from_millis(1000));
    let event2 = agg.generate_event();
    assert_eq!(event2.run_id, RunId::new(2).unwrap());

    // Guard should accept higher RunId
    assert!(guard.accept(&event2).is_ok());
    assert_eq!(guard.active_run_id(), RunId::new(2).unwrap());
}

#[test]
fn test_evt_05_guard_rejects_mismatched_task_id() {
    let start = Instant::now();
    let mut guard = ProgressStreamGuard::new("task-evt-5-a", RunId::INITIAL);
    let mut agg = ProgressAggregator::new("task-evt-5-b", RunId::INITIAL, Some(10_000_000));
    agg.update_transfer_bytes(0, start);
    let event = agg.generate_event();
    let err = guard.accept(&event).unwrap_err();
    assert!(matches!(err, V2Error::ProgressInvariant(_)));
}

#[test]
fn test_evt_06_guard_rejects_backwards_timestamp() {
    let start = Instant::now();
    let mut guard = ProgressStreamGuard::new("task-evt-6", RunId::INITIAL);
    let mut agg = ProgressAggregator::new("task-evt-6", RunId::INITIAL, Some(10_000_000));
    agg.update_transfer_bytes(0, start + Duration::from_millis(1000));
    let event1 = agg.generate_event();
    assert!(guard.accept(&event1).is_ok());

    // Artificially construct an event with earlier timestamp
    let mut event2 = event1.clone();
    event2.seq = event1.seq + 1;
    event2.timestamp_ms = event1.timestamp_ms.saturating_sub(500);
    let err = guard.accept(&event2).unwrap_err();
    assert!(matches!(err, V2Error::ProgressInvariant(_)));
}

#[test]
fn test_evt_07_multiple_sequential_updates_increment_seq() {
    let start = Instant::now();
    let mut guard = ProgressStreamGuard::new("task-evt-7", RunId::INITIAL);
    let mut agg = ProgressAggregator::new("task-evt-7", RunId::INITIAL, Some(10_000_000));
    agg.update_transfer_bytes(0, start);

    for i in 1..=10 {
        agg.update_transfer_bytes(i * 500_000, start + Duration::from_millis(i * 100));
        let event = agg.generate_event();
        assert!(guard.accept(&event).is_ok());
        assert_eq!(guard.last_seq(), i as u64);
    }
    assert_eq!(guard.last_seq(), 10);
}

#[test]
fn test_evt_08_run_id_advance_manual_validation() {
    let mut guard = ProgressStreamGuard::new("task-evt-8", RunId::new(2).unwrap());
    // Stale RunId 1 is rejected
    let err = guard.advance_run(RunId::new(1).unwrap()).unwrap_err();
    assert!(matches!(err, V2Error::StaleRunRejected { .. }));

    // Advance to RunId 3 succeeds
    assert!(guard.advance_run(RunId::new(3).unwrap()).is_ok());
    assert_eq!(guard.active_run_id(), RunId::new(3).unwrap());
}

#[test]
fn test_evt_09_state_transitions_monotonic() {
    let start = Instant::now();
    let mut guard = ProgressStreamGuard::new("task-evt-9", RunId::INITIAL);
    let mut agg = ProgressAggregator::new("task-evt-9", RunId::INITIAL, Some(1_000_000));
    agg.update_transfer_bytes(0, start);
    let e0 = agg.generate_event();
    assert!(guard.accept(&e0).is_ok());

    agg.update_transfer_bytes(500_000, start + Duration::from_millis(100));
    let e1 = agg.generate_event();
    assert!(guard.accept(&e1).is_ok());

    agg.update_processing(50.0, Some("Transcoding"));
    let e2 = agg.generate_event();
    assert!(guard.accept(&e2).is_ok());

    agg.record_completed();
    let e3 = agg.generate_event();
    assert!(guard.accept(&e3).is_ok());
    assert_eq!(e3.stage, TaskStage::Completed);
    assert_eq!(guard.last_seq(), 4);
}

#[test]
fn test_evt_10_segmented_units_monotonic_tracking() {
    let start = Instant::now();
    let mut guard = ProgressStreamGuard::new("task-evt-10", RunId::INITIAL);
    let mut agg = ProgressAggregator::new("task-evt-10", RunId::INITIAL, None);
    agg.update_transfer_bytes(0, start);

    agg.update_segmented_units(0, Some(10));
    let e1 = agg.generate_event();
    assert!(guard.accept(&e1).is_ok());

    agg.update_segmented_units(5, Some(10));
    let e2 = agg.generate_event();
    assert!(guard.accept(&e2).is_ok());
    assert_eq!(e2.completed_units, Some(5));
    assert_eq!(e2.total_units, Some(10));

    agg.update_segmented_units(10, Some(10));
    let e3 = agg.generate_event();
    assert!(guard.accept(&e3).is_ok());
    assert_eq!(e3.completed_units, Some(10));
    assert_eq!(e3.total_units, Some(10));
}

#[test]
fn test_evt_11_processing_percent_clamping_and_monotonicity() {
    let mut agg = ProgressAggregator::new("task-evt-11", RunId::INITIAL, None);
    agg.update_processing(150.0, Some("Overclamped"));
    let e = agg.generate_event();
    assert_eq!(e.processing_percent, Some(99.9));

    agg.update_processing(-25.0, Some("Underclamped"));
    let e2 = agg.generate_event();
    assert_eq!(e2.processing_percent, Some(0.0));
}

#[test]
fn test_evt_12_record_failed_transitions_to_failed_state() {
    let mut agg = ProgressAggregator::new("task-evt-12", RunId::INITIAL, None);
    let fail = FailureInfo::new(
        FailureCategory::NetworkTimeout,
        "Test error",
        Some(TaskStage::Downloading),
    );
    agg.record_failed(fail);
    let e = agg.generate_event();
    assert_eq!(e.stage, TaskStage::Failed);
    assert!(e.error.is_some());
    assert_eq!(e.error.unwrap().user_message, "Test error");
}

#[test]
fn test_evt_13_record_paused_transitions_to_paused_state() {
    let mut agg = ProgressAggregator::new("task-evt-13", RunId::INITIAL, None);
    agg.record_pause();
    let e = agg.generate_event();
    assert_eq!(e.stage, TaskStage::Paused);
}

#[test]
fn test_evt_14_record_canceled_transitions_to_canceled_state() {
    let mut agg = ProgressAggregator::new("task-evt-14", RunId::INITIAL, None);
    agg.record_canceled();
    let e = agg.generate_event();
    assert_eq!(e.stage, TaskStage::Canceled);
}

#[test]
fn test_evt_15_end_to_end_eventbus_emission_and_listener_reception() {
    use tdm_core::engine::events::{DownloadEvent, EventBus};
    let bus = EventBus::default();
    let mut rx = bus.subscribe();

    let mut agg = ProgressAggregator::new("task-evt-15", RunId::INITIAL, Some(1_000_000));
    agg.update_transfer_bytes(500_000, Instant::now());
    let event = agg.generate_event();

    bus.emit(DownloadEvent::V2Progress(event));

    let received = rx.try_recv().expect("EventBus failed to receive event");
    match received {
        DownloadEvent::V2Progress(v2_evt) => {
            assert_eq!(v2_evt.task_id, "task-evt-15");
            assert_eq!(v2_evt.downloaded_bytes, 500_000);
            assert_eq!(v2_evt.seq, 1);
        }
        other => panic!("Unexpected event received: {:?}", other),
    }
}

// ---------------------------------------------------------------------------
// 6. Startup Crash Reconciliation (REC-01..08)
// ---------------------------------------------------------------------------

#[test]
fn test_rec_01_reconciles_network_stages_to_paused() {
    let temp = tempdir().unwrap();
    let db_path = temp.path().join("rec_test1.db");
    let _db = Database::open(&db_path).unwrap();
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    // Insert tasks in active network stages
    conn.execute(
        "INSERT INTO downloads (id, url, filename, target_path, temp_path, state, v2_stage, downloaded_bytes, total_bytes, created_at, updated_at)
         VALUES ('t-net-1', 'https://example.com/1', 'file1.bin', 'C:\\f1.bin', 'C:\\f1.part', 'downloading', 'DOWNLOADING', 500, 1000, '2026-11-28T00:00:00Z', '2026-11-28T00:00:00Z')",
        [],
    ).unwrap();
    conn.execute(
        "INSERT INTO downloads (id, url, filename, target_path, temp_path, state, v2_stage, downloaded_bytes, total_bytes, created_at, updated_at)
         VALUES ('t-net-2', 'https://example.com/2', 'file2.bin', 'C:\\f2.bin', 'C:\\f2.part', 'probing', 'RESOLVING', 0, 1000, '2026-11-28T00:00:00Z', '2026-11-28T00:00:00Z')",
        [],
    ).unwrap();

    let reconciled = reconcile_v2_startup_states(&conn).unwrap();
    assert_eq!(reconciled, 2);

    let (state1, v2_stage1): (String, String) = conn
        .query_row(
            "SELECT state, v2_stage FROM downloads WHERE id = 't-net-1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(state1, "paused");
    assert_eq!(v2_stage1, "PAUSED");

    let (state2, v2_stage2): (String, String) = conn
        .query_row(
            "SELECT state, v2_stage FROM downloads WHERE id = 't-net-2'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(state2, "paused");
    assert_eq!(v2_stage2, "PAUSED");
}

#[test]
fn test_rec_02_reconciles_interrupted_processing_to_failed_recoverable() {
    let temp = tempdir().unwrap();
    let db_path = temp.path().join("rec_test2.db");
    let _db = Database::open(&db_path).unwrap();
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    // Insert task interrupted in PROCESSING
    conn.execute(
        "INSERT INTO downloads (id, url, filename, target_path, temp_path, state, v2_stage, downloaded_bytes, total_bytes, created_at, updated_at)
         VALUES ('t-proc-1', 'https://example.com/m', 'video.mp4', 'C:\\v.mp4', 'C:\\v.part', 'verifying', 'PROCESSING', 1000, 1000, '2026-11-28T00:00:00Z', '2026-11-28T00:00:00Z')",
        [],
    ).unwrap();

    // Insert task interrupted in VERIFYING
    conn.execute(
        "INSERT INTO downloads (id, url, filename, target_path, temp_path, state, v2_stage, downloaded_bytes, total_bytes, created_at, updated_at)
         VALUES ('t-ver-1', 'https://example.com/v', 'video2.mp4', 'C:\\v2.mp4', 'C:\\v2.part', 'verifying', 'VERIFYING', 1000, 1000, '2026-11-28T00:00:00Z', '2026-11-28T00:00:00Z')",
        [],
    ).unwrap();

    let reconciled = reconcile_v2_startup_states(&conn).unwrap();
    assert_eq!(reconciled, 2);

    let (state, v2_stage, failure_json): (String, String, Option<String>) = conn
        .query_row(
            "SELECT state, v2_stage, failure_info_json FROM downloads WHERE id = 't-proc-1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();

    assert_eq!(state, "failed");
    assert_eq!(v2_stage, "FAILED");
    assert!(failure_json.is_some());

    let failure_info: FailureInfo = serde_json::from_str(&failure_json.unwrap()).unwrap();
    assert_eq!(failure_info.category, FailureCategory::ProcessingFailure);
    assert_eq!(failure_info.code, "E_V2_PROCESSING_INTERRUPTED");
    assert!(failure_info.retryable);
}

#[test]
fn test_rec_03_crash_reconciliation_never_produces_completed() {
    let temp = tempdir().unwrap();
    let db_path = temp.path().join("rec_test3.db");
    let _db = Database::open(&db_path).unwrap();
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    // Task was finalizing when power was lost
    conn.execute(
        "INSERT INTO downloads (id, url, filename, target_path, temp_path, state, v2_stage, downloaded_bytes, total_bytes, created_at, updated_at)
         VALUES ('t-fin-1', 'https://example.com/f', 'final.mp4', 'C:\\f.mp4', 'C:\\f.part', 'verifying', 'FINALIZING', 1000, 1000, '2026-11-28T00:00:00Z', '2026-11-28T00:00:00Z')",
        [],
    ).unwrap();

    reconcile_v2_startup_states(&conn).unwrap();

    let (state, v2_stage): (String, String) = conn
        .query_row(
            "SELECT state, v2_stage FROM downloads WHERE id = 't-fin-1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();

    // MUST NOT reconcile to completed!
    assert_ne!(state, "completed");
    assert_ne!(v2_stage, "COMPLETED");
    assert_eq!(state, "failed");
    assert_eq!(v2_stage, "FAILED");
}

#[test]
fn test_rec_04_terminal_and_queued_states_untouched() {
    let temp = tempdir().unwrap();
    let db_path = temp.path().join("rec_test4.db");
    let _db = Database::open(&db_path).unwrap();
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute(
        "INSERT INTO downloads (id, url, filename, target_path, temp_path, state, v2_stage, downloaded_bytes, total_bytes, created_at, updated_at)
         VALUES ('t-comp', 'https://example.com/c', 'c.mp4', 'C:\\c.mp4', 'C:\\c.part', 'completed', 'COMPLETED', 1000, 1000, '2026-11-28T00:00:00Z', '2026-11-28T00:00:00Z')",
        [],
    ).unwrap();
    conn.execute(
        "INSERT INTO downloads (id, url, filename, target_path, temp_path, state, v2_stage, downloaded_bytes, total_bytes, created_at, updated_at)
         VALUES ('t-queue', 'https://example.com/q', 'q.mp4', 'C:\\q.mp4', 'C:\\q.part', 'queued', 'QUEUED', 0, 1000, '2026-11-28T00:00:00Z', '2026-11-28T00:00:00Z')",
        [],
    ).unwrap();

    let reconciled = reconcile_v2_startup_states(&conn).unwrap();
    assert_eq!(reconciled, 0);

    let (comp_st, comp_v2): (String, String) = conn
        .query_row(
            "SELECT state, v2_stage FROM downloads WHERE id = 't-comp'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(comp_st, "completed");
    assert_eq!(comp_v2, "COMPLETED");

    let (q_st, q_v2): (String, String) = conn
        .query_row(
            "SELECT state, v2_stage FROM downloads WHERE id = 't-queue'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(q_st, "queued");
    assert_eq!(q_v2, "QUEUED");
}

// ---------------------------------------------------------------------------
// 7. Authoritative Snapshot Materialization (SNP-01..06)
// ---------------------------------------------------------------------------

#[test]
fn test_snp_01_snapshot_materialization() {
    let start = Instant::now();
    let mut agg = ProgressAggregator::new("task-snp-1", RunId::new(3).unwrap(), Some(20_000_000));
    agg.update_transfer_bytes(0, start);
    agg.update_transfer_bytes(5_000_000, start + Duration::from_millis(1000));

    let snap = agg.snapshot("video.mp4".to_string(), true);
    assert_eq!(snap.task_id, "task-snp-1");
    assert_eq!(snap.filename, "video.mp4");
    assert_eq!(snap.run_id, 3);
    assert_eq!(snap.downloaded_bytes, 5_000_000);
    assert_eq!(snap.total_bytes, Some(20_000_000));
    assert_eq!(snap.speed_bps, 5_000_000);
    assert_eq!(snap.eta_seconds, Some(3));
    assert_eq!(snap.stage, TaskStage::Downloading);
    assert!(snap.is_resumable);
    assert_eq!(snap.overall_percent, Some(25.0));
}

#[test]
fn test_snp_02_db_get_task_snapshots_v2() {
    let temp = tempdir().unwrap();
    let db_path = temp.path().join("snap_test.db");
    let db = Database::open(&db_path).unwrap();
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute(
        "INSERT INTO downloads (id, url, filename, target_path, temp_path, state, v2_stage, run_id, progress_seq, downloaded_bytes, total_bytes, is_resumable, created_at, updated_at)
         VALUES ('t-snap-1', 'https://example.com/snap', 'test_snap.mp4', 'C:\\s.mp4', 'C:\\s.part', 'downloading', 'DOWNLOADING', 5, 42, 500, 1000, 1, '2026-11-28T00:00:00Z', '2026-11-28T00:00:00Z')",
        [],
    ).unwrap();
    drop(conn);

    let snapshots = db.get_task_snapshots_v2().unwrap();
    assert_eq!(snapshots.len(), 1);
    let s = &snapshots[0];
    assert_eq!(s.task_id, "t-snap-1");
    assert_eq!(s.filename, "test_snap.mp4");
    assert_eq!(s.stage, TaskStage::Downloading);
    assert_eq!(s.run_id, 5);
    assert_eq!(s.seq, 42);
    assert_eq!(s.downloaded_bytes, 500);
    assert_eq!(s.total_bytes, Some(1000));
    assert_eq!(s.overall_percent, Some(50.0));
    assert!(s.is_resumable);
}
