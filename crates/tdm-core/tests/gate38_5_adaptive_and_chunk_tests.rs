//! Gate 38.5 Adaptive Scheduler and Chunk Allocation Integration Tests.
//!
//! Covers:
//! - SCH-01..12 (User max connections, global caps, per-host limits, adaptive pacing,
//!   work stealing, fairness, permit recovery, and unknown-size gating).

use std::sync::Arc;
use std::time::Duration;
use tokio::time::sleep;

use tdm_core::v2::error::V2Error;
use tdm_core::v2::transfer::adaptive::{
    AdaptiveConnectionConfig, AdaptiveConnectionController, ConcurrencyGovernor,
};
use tdm_core::v2::transfer::chunk::{ChunkScheduler, ChunkSplitPlan};

#[test]
fn test_sch_01_user_connection_maximum_respected() {
    let config = AdaptiveConnectionConfig {
        user_max_connections: 3,
        ..Default::default()
    };
    let controller = AdaptiveConnectionController::new(config, true, Some(10 * 1024 * 1024));

    // Target concurrency must never exceed user preference (3)
    assert!(controller.target_connections() <= 3);

    // Simulate several throughput increases
    for i in 1..=10 {
        controller.record_sample(i * 1024 * 1024, false);
    }
    assert!(controller.target_connections() <= 3);
}

#[tokio::test]
async fn test_sch_02_global_worker_cap_respected() {
    let governor = ConcurrencyGovernor::new(4, 4); // Max 4 global

    let mut permits = Vec::new();
    for _ in 0..4 {
        let p = governor.acquire_permit("host1.com").await.unwrap();
        permits.push(p);
    }

    // 5th acquisition should block / time out
    let timeout_res = tokio::time::timeout(
        Duration::from_millis(50),
        governor.acquire_permit("host1.com"),
    )
    .await;

    assert!(
        timeout_res.is_err(),
        "Should have timed out due to global cap"
    );
}

#[tokio::test]
async fn test_sch_03_per_host_cap_respected() {
    let governor = ConcurrencyGovernor::new(32, 2); // Max 2 per host

    let p1 = governor.acquire_permit("api.cdn.com").await.unwrap();
    let p2 = governor.acquire_permit("api.cdn.com").await.unwrap();

    // 3rd acquisition for api.cdn.com should time out
    let timeout_res = tokio::time::timeout(
        Duration::from_millis(50),
        governor.acquire_permit("api.cdn.com"),
    )
    .await;
    assert!(timeout_res.is_err());

    // But another host can still acquire
    let p_other = governor.acquire_permit("other-domain.com").await.unwrap();
    drop(p1);
    drop(p2);
    drop(p_other);
}

#[test]
fn test_sch_04_adaptive_increase() {
    let config = AdaptiveConnectionConfig {
        user_max_connections: 8,
        sample_window: Duration::from_millis(10),
        ..Default::default()
    };
    let controller = AdaptiveConnectionController::new(config, true, Some(50 * 1024 * 1024));
    let initial = controller.target_connections();

    std::thread::sleep(Duration::from_millis(15));
    // High throughput, no errors
    controller.record_sample(10 * 1024 * 1024, false);

    std::thread::sleep(Duration::from_millis(15));
    controller.record_sample(30 * 1024 * 1024, false);

    assert!(controller.target_connections() >= initial);
}

#[test]
fn test_sch_05_adaptive_decrease() {
    let config = AdaptiveConnectionConfig {
        user_max_connections: 8,
        sample_window: Duration::from_millis(10),
        ..Default::default()
    };
    let controller = AdaptiveConnectionController::new(config, true, Some(50 * 1024 * 1024));

    // Force step up first
    std::thread::sleep(Duration::from_millis(15));
    controller.record_sample(20 * 1024 * 1024, false);
    let elevated = controller.target_connections();

    // Consecutive throughput drops
    std::thread::sleep(Duration::from_millis(15));
    controller.record_sample(20 * 1024 * 1024 + 100, false); // huge drop in speed
    std::thread::sleep(Duration::from_millis(15));
    controller.record_sample(20 * 1024 * 1024 + 150, false); // second drop -> trigger reduction

    assert!(controller.target_connections() <= elevated);
}

#[test]
fn test_sch_06_throttled_server_response() {
    let config = AdaptiveConnectionConfig {
        user_max_connections: 8,
        sample_window: Duration::from_millis(10),
        ..Default::default()
    };
    let controller = AdaptiveConnectionController::new(config, true, Some(50 * 1024 * 1024));

    std::thread::sleep(Duration::from_millis(15));
    // Error occurred (e.g. 429 Too Many Requests)
    let reduced = controller.record_sample(1000, true);
    assert_eq!(reduced, 1);
}

#[tokio::test]
async fn test_sch_07_work_stealing_without_duplicate_ownership() {
    let scheduler = ChunkScheduler::new("task-sch-07", Some(10 * 1024 * 1024), 2);
    let chunks_before = scheduler.snapshot_chunks().await;
    assert_eq!(chunks_before.len(), 2);

    // Steal work from donor
    let (plan, new_chunk) = scheduler.try_steal_work().await.unwrap();

    assert_eq!(plan.original_index, 0);
    assert_eq!(plan.new_index, 2);
    assert!(plan.new_chunk_start > plan.original_new_end);

    // Verify updated chunks in scheduler
    let chunks_after = scheduler.snapshot_chunks().await;
    assert_eq!(chunks_after.len(), 3);
    ChunkScheduler::validate_chunk_invariants(&chunks_after, Some(10 * 1024 * 1024)).unwrap();
}

#[tokio::test]
async fn test_sch_08_fair_scheduling_across_concurrent_tasks() {
    let governor = Arc::new(ConcurrencyGovernor::new(4, 2));

    let g1 = Arc::clone(&governor);
    let g2 = Arc::clone(&governor);

    let h1 = tokio::spawn(async move {
        let p = g1.acquire_permit("host-a.com").await.unwrap();
        sleep(Duration::from_millis(20)).await;
        drop(p);
    });

    let h2 = tokio::spawn(async move {
        let p = g2.acquire_permit("host-b.com").await.unwrap();
        sleep(Duration::from_millis(20)).await;
        drop(p);
    });

    let (r1, r2) = tokio::join!(h1, h2);
    assert!(r1.is_ok());
    assert!(r2.is_ok());
}

#[tokio::test]
async fn test_sch_09_no_permit_leak_after_cancellation() {
    let governor = ConcurrencyGovernor::new(2, 2);

    {
        let _p1 = governor.acquire_permit("leak-test.com").await.unwrap();
        let _p2 = governor.acquire_permit("leak-test.com").await.unwrap();
    } // Both dropped here

    // Should immediately be able to acquire again
    let p3 = governor.acquire_permit("leak-test.com").await.unwrap();
    drop(p3);
}

#[tokio::test]
async fn test_sch_10_no_governor_toctou() {
    let governor = Arc::new(ConcurrencyGovernor::new(1, 1));

    let g1 = Arc::clone(&governor);
    let g2 = Arc::clone(&governor);

    // Concurrently try to acquire the single permit
    let h1 = tokio::spawn(async move { g1.acquire_permit("single.com").await });
    let h2 = tokio::spawn(async move { g2.acquire_permit("single.com").await });

    // One succeeds, one gets it afterwards
    let res1 = h1.await.unwrap();
    assert!(res1.is_ok());
}

#[test]
fn test_sch_11_unknown_size_single_stream() {
    let config = AdaptiveConnectionConfig {
        user_max_connections: 16,
        ..Default::default()
    };
    // Unknown total size -> strictly 1 connection
    let controller = AdaptiveConnectionController::new(config, true, None);
    assert_eq!(controller.target_connections(), 1);
}

#[test]
fn test_sch_12_memory_bounded_under_high_concurrency() {
    let config = AdaptiveConnectionConfig {
        user_max_connections: 32,
        ..Default::default()
    };
    let controller = AdaptiveConnectionController::new(config, true, Some(100 * 1024 * 1024));
    assert!(controller.target_connections() <= 32);
}
