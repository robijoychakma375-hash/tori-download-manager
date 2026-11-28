//! Gate 38.1 Phase 11 — Reproducible `v1.0.9` Local Performance Baseline Harness (PERF-01 .. PERF-09).
//!
//! Runs strictly against locally generated synthetic fixtures in ephemeral `TempDir` directories.
//! NEVER touches production downloads, `%APPDATA%`, `D:\`, or external websites.
//!
//! Execute explicitly via:
//! `cargo test -p tdm-core --test gate38_1_perf_baseline_tests -- --ignored --nocapture`

use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use tdm_core::resolver::{parse_single_format, select_compatible_audio_and_container};
use tdm_core::v2::{
    validate_transition, ProgressStreamGuard, ResumeCapability, RunId, StageStatus,
    TaskProgressEventV2, TaskStage, TransitionGuards, TransitionRequest, PROGRESS_EVENT_V2_VERSION,
};
use tdm_core::{
    Database, DownloadEvent, DownloadJob, DownloadManager, EventBus, JobState, JobType, Priority,
};

#[cfg(target_os = "windows")]
fn process_rss_and_peak_mb() -> (f64, f64) {
    use std::mem::MaybeUninit;
    #[repr(C)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, pmc: *mut ProcessMemoryCounters, cb: u32)
            -> i32;
    }
    unsafe {
        let mut pmc = MaybeUninit::<ProcessMemoryCounters>::zeroed();
        if K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            pmc.as_mut_ptr(),
            std::mem::size_of::<ProcessMemoryCounters>() as u32,
        ) != 0
        {
            let info = pmc.assume_init();
            (
                info.working_set_size as f64 / (1024.0 * 1024.0),
                info.peak_working_set_size as f64 / (1024.0 * 1024.0),
            )
        } else {
            (0.0, 0.0)
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn process_rss_and_peak_mb() -> (f64, f64) {
    (0.0, 0.0)
}

#[cfg(target_os = "windows")]
fn process_io_write_bytes() -> u64 {
    use std::mem::MaybeUninit;
    #[repr(C)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn GetProcessIoCounters(h_process: isize, lp_io_counters: *mut IoCounters) -> i32;
    }
    unsafe {
        let mut io = MaybeUninit::<IoCounters>::zeroed();
        if GetProcessIoCounters(GetCurrentProcess(), io.as_mut_ptr()) != 0 {
            io.assume_init().write_transfer_count
        } else {
            0
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn process_io_write_bytes() -> u64 {
    0
}

fn median_f64(vals: &mut [f64]) -> f64 {
    vals.sort_by(|a, b| a.total_cmp(b));
    let n = vals.len();
    if n == 0 {
        return 0.0;
    }
    if n % 2 == 1 {
        vals[n / 2]
    } else {
        (vals[n / 2 - 1] + vals[n / 2]) / 2.0
    }
}

async fn spawn_range_fixture_server(payload: Arc<Vec<u8>>, cancel: CancellationToken) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                res = listener.accept() => {
                    let Ok((mut socket, _)) = res else { break };
                    let data = payload.clone();
                    tokio::spawn(async move {
                        let mut buf = [0u8; 4096];
                        let n = socket.read(&mut buf).await.unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let total = data.len();
                        if req.starts_with("HEAD") {
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nETag: \"g38-1-perf-100m\"\r\nConnection: close\r\n\r\n",
                                total
                            );
                            let _ = socket.write_all(hdr.as_bytes()).await;
                        } else if let Some(rline) = req.lines().find(|l| l.to_ascii_lowercase().starts_with("range:")) {
                            let spec = rline.split(':').nth(1).unwrap_or("").trim().trim_start_matches("bytes=");
                            let parts: Vec<&str> = spec.split('-').collect();
                            let start: usize = parts.first().and_then(|s| s.parse().ok()).unwrap_or(0);
                            let end: usize = parts
                                .get(1)
                                .filter(|s| !s.is_empty())
                                .and_then(|s| s.parse().ok())
                                .unwrap_or(total - 1)
                                .min(total - 1);
                            let slice = &data[start..=end];
                            let hdr = format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nETag: \"g38-1-perf-100m\"\r\nConnection: close\r\n\r\n",
                                start, end, total, slice.len()
                            );
                            if socket.write_all(hdr.as_bytes()).await.is_ok() {
                                for chunk in slice.chunks(256 * 1024) {
                                    if socket.write_all(chunk).await.is_err() {
                                        break;
                                    }
                                }
                            }
                        } else {
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nETag: \"g38-1-perf-100m\"\r\nConnection: close\r\n\r\n",
                                total
                            );
                            if socket.write_all(hdr.as_bytes()).await.is_ok() {
                                for chunk in data.chunks(256 * 1024) {
                                    if socket.write_all(chunk).await.is_err() {
                                        break;
                                    }
                                }
                            }
                        }
                        let _ = socket.shutdown().await;
                    });
                }
            }
        }
    });
    port
}

async fn run_single_http_transfer(port: u16, connections: usize, label: &str) -> (f64, f64, u64) {
    let dir = tempdir().unwrap();
    let db = Database::open(dir.path().join("bench.sqlite")).unwrap();
    let db_check = db.clone();
    let bus = EventBus::new(1024);
    let mut rx = bus.subscribe();
    let mgr = DownloadManager::new(db, bus).unwrap();
    mgr.set_max_connections_per_download(connections);

    let url = format!("http://127.0.0.1:{}/{}.bin", port, label);
    let io_before = process_io_write_bytes();
    let t0 = Instant::now();
    let job = mgr.create_download(&url, dir.path()).await.unwrap();
    mgr.start_download(&job.id).unwrap();

    loop {
        match tokio::time::timeout(Duration::from_secs(60), rx.recv()).await {
            Ok(Ok(DownloadEvent::StateChanged { id, state, error })) if id == job.id => {
                if state == JobState::Completed {
                    break;
                }
                if state == JobState::Failed {
                    panic!("Benchmark download failed: {:?}", error);
                }
            }
            Ok(Ok(_)) => {}
            Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {
                // Poll DB in case terminal event lagged
                if let Some(j) = db_check.get_job(&job.id).unwrap() {
                    if j.state == JobState::Completed {
                        break;
                    }
                }
            }
            Ok(Err(_)) | Err(_) => panic!("Benchmark timed out or bus closed"),
        }
    }

    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let io_written = process_io_write_bytes().saturating_sub(io_before);
    let mb_s = 100.0 / (elapsed_ms / 1000.0);
    (elapsed_ms, mb_s, io_written)
}

#[tokio::test]
#[ignore = "Run explicitly for Gate 38.1 Phase 11 reproducible performance baseline"]
async fn gate38_1_run_reproducible_performance_baseline() {
    let payload_size = 100 * 1024 * 1024usize; // 100 MiB exact
    let payload: Vec<u8> = (0..payload_size)
        .map(|i| ((i.wrapping_mul(31).wrapping_add(17)) & 0xff) as u8)
        .collect();
    let shared_payload = Arc::new(payload);
    let cancel = CancellationToken::new();
    let port = spawn_range_fixture_server(shared_payload.clone(), cancel.clone()).await;

    let runs = 3usize;
    println!("\n=== GATE 38.1 V1.0.9 REPRODUCIBLE PERFORMANCE BASELINE ===");

    // PERF-01 (1 conn), PERF-02 (4 chunks), PERF-03 (8 chunks) — 100 MiB payload x 3 runs
    for (id, conns) in [
        ("PERF-01", 1usize),
        ("PERF-02", 4usize),
        ("PERF-03", 8usize),
    ] {
        let mut ms_samples = Vec::with_capacity(runs);
        let mut mbps_samples = Vec::with_capacity(runs);
        let mut io_samples = Vec::with_capacity(runs);
        for r in 0..runs {
            let (ms, mbps, io_w) =
                run_single_http_transfer(port, conns, &format!("{}_r{}", id, r)).await;
            ms_samples.push(ms);
            mbps_samples.push(mbps);
            io_samples.push(io_w);
        }
        let mut ms_sorted = ms_samples.clone();
        let mut mbps_sorted = mbps_samples.clone();
        let med_ms = median_f64(&mut ms_sorted);
        let med_mbps = median_f64(&mut mbps_sorted);
        let min_ms = ms_sorted[0];
        let max_ms = *ms_sorted.last().unwrap();
        let (rss, peak) = process_rss_and_peak_mb();
        println!(
            "{} (100 MiB, {} conns, {} runs): median={:.1} ms ({:.1} MiB/s), range=[{:.1}..{:.1}] ms, io_write_last={} B, rss={:.1} MiB, peak_ws={:.1} MiB",
            id,
            conns,
            runs,
            med_ms,
            med_mbps,
            min_ms,
            max_ms,
            io_samples.last().copied().unwrap_or(0),
            rss,
            peak
        );
    }

    // PERF-04: Metadata parsing & ranking latency (150 synthetic formats x 50 iterations)
    let heights = [2160u32, 1440, 1080, 720, 480, 360];
    let widths = [3840u32, 2560, 1920, 1280, 854, 640];
    let raw_formats: Vec<serde_json::Value> = (0..150)
        .map(|i| {
            let h = heights[i % 6];
            let w = widths[i % 6];
            serde_json::json!({
                "format_id": format!("fmt_{}", i),
                "ext": if i % 2 == 0 { "mp4" } else { "webm" },
                "vcodec": if i % 3 == 0 { "none" } else if i % 2 == 0 { "avc1.640028" } else { "vp9" },
                "acodec": if i % 3 == 0 { "mp4a.40.2" } else { "none" },
                "height": h,
                "width": w,
                "fps": if i % 2 == 0 { 60.0 } else { 30.0 },
                "tbr": 500.0 + (i as f64) * 25.0,
                "filesize": 1_000_000u64 + (i as u64) * 250_000
            })
        })
        .collect();
    let mut meta_us = Vec::with_capacity(50);
    for _ in 0..50 {
        let t0 = Instant::now();
        let parsed: Vec<_> = raw_formats
            .iter()
            .filter_map(|v| parse_single_format(v, Some(180.0)))
            .collect();
        let audios: Vec<_> = parsed
            .iter()
            .filter(|p| !p.has_video && p.has_audio)
            .cloned()
            .collect();
        let mut paired = 0usize;
        for vid in parsed.iter().filter(|p| p.has_video) {
            let (chosen, _) = select_compatible_audio_and_container(vid, &audios);
            if chosen.is_some() {
                paired += 1;
            }
        }
        assert!(paired > 0);
        meta_us.push(t0.elapsed().as_secs_f64() * 1_000_000.0);
    }
    let med_meta_us = median_f64(&mut meta_us);
    println!(
        "PERF-04 (150-format parse+rank, 50 runs): median={:.1} us, min={:.1} us, max={:.1} us",
        med_meta_us,
        meta_us[0],
        meta_us.last().unwrap()
    );

    // PERF-05: Task state transition validation overhead (10,000 full 9-stage lifecycles)
    let t0 = Instant::now();
    let mut ok_transitions = 0u64;
    for _ in 0..10_000 {
        let seq = [
            (TaskStage::Created, TaskStage::Discovering, false),
            (TaskStage::Discovering, TaskStage::Ready, false),
            (TaskStage::Ready, TaskStage::Queued, false),
            (TaskStage::Queued, TaskStage::Resolving, false),
            (TaskStage::Resolving, TaskStage::Downloading, false),
            (TaskStage::Downloading, TaskStage::Processing, false),
            (TaskStage::Processing, TaskStage::Verifying, false),
            (TaskStage::Verifying, TaskStage::Finalizing, false),
            (TaskStage::Finalizing, TaskStage::Completed, true),
        ];
        for (from, to, done) in seq {
            validate_transition(TransitionRequest {
                from,
                to,
                active_run_id: RunId::INITIAL,
                incoming_run_id: RunId::INITIAL,
                guards: TransitionGuards {
                    resume_capability: Some(ResumeCapability::ByteExactRange),
                    verification_passed: done,
                    output_published: done,
                    explicit_user_action: false,
                    requires_processing: true,
                },
            })
            .unwrap();
            ok_transitions += 1;
        }
    }
    let st_ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "PERF-05 (90,000 validated state transitions): total={:.2} ms ({:.2} ns/transition)",
        st_ms,
        (st_ms * 1_000_000.0) / (ok_transitions as f64)
    );

    // PERF-06: SQLite task persistence (insert + 100 state updates + list_jobs on isolated WAL DB)
    let db_dir = tempdir().unwrap();
    let db = Database::open(db_dir.path().join("perf_sqlite.sqlite")).unwrap();
    let t0 = Instant::now();
    let now = Utc::now();
    for i in 0..100 {
        db.insert_job(&DownloadJob {
            id: format!("perf-job-{:03}", i),
            url: format!("https://fixtures.invalid/p_{}.bin", i),
            resolved_url: None,
            filename: format!("p_{}.bin", i),
            target_path: db_dir
                .path()
                .join(format!("p_{}.bin", i))
                .to_string_lossy()
                .to_string(),
            temp_path: db_dir
                .path()
                .join(format!("p_{}.bin.tdm-part", i))
                .to_string_lossy()
                .to_string(),
            total_bytes: Some(1_048_576),
            downloaded_bytes: 0,
            state: JobState::Queued,
            job_type: JobType::HttpFile,
            priority: Priority::Normal,
            etag: None,
            last_modified: None,
            is_resumable: true,
            chunk_count: 4,
            error_message: None,
            created_at: now,
            updated_at: now,
            thumbnail_url: None,
            referer: None,
            user_agent: None,
            scheduled_at: None,
        })
        .unwrap();
    }
    let insert_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let t1 = Instant::now();
    for i in 0..100 {
        db.update_downloaded_bytes(&format!("perf-job-{:03}", i), 524_288)
            .unwrap();
    }
    let update_ms = t1.elapsed().as_secs_f64() * 1000.0;
    let t2 = Instant::now();
    let listed = db.list_jobs().unwrap();
    assert_eq!(listed.len(), 100);
    let list_ms = t2.elapsed().as_secs_f64() * 1000.0;
    println!(
        "PERF-06 (SQLite WAL isolated DB): 100 inserts={:.2} ms ({:.2} ms/op), 100 updates={:.2} ms, list_jobs(100)={:.2} ms",
        insert_ms,
        insert_ms / 100.0,
        update_ms,
        list_ms
    );

    // PERF-07: 4 concurrent 25 MiB local downloads (100 MiB aggregate) — RSS & wall time
    let small_payload = Arc::new(shared_payload[..25 * 1024 * 1024].to_vec());
    let port25 = spawn_range_fixture_server(small_payload, cancel.clone()).await;
    let conc_dir = tempdir().unwrap();
    let conc_db = Database::open(conc_dir.path().join("conc.sqlite")).unwrap();
    let conc_db_check = conc_db.clone();
    let conc_bus = EventBus::new(1024);
    let conc_mgr = Arc::new(DownloadManager::new(conc_db, conc_bus).unwrap());
    conc_mgr.set_max_connections_per_download(4);
    let io_before_c = process_io_write_bytes();
    let tc = Instant::now();
    let mut ids = Vec::new();
    for i in 0..4 {
        let u = format!("http://127.0.0.1:{}/conc_{}.bin", port25, i);
        let j = conc_mgr.create_download(&u, conc_dir.path()).await.unwrap();
        conc_mgr.start_download(&j.id).unwrap();
        ids.push(j.id);
    }
    loop {
        let done = ids
            .iter()
            .filter(|id| {
                conc_db_check
                    .get_job(id)
                    .unwrap()
                    .map(|j| j.state == JobState::Completed)
                    .unwrap_or(false)
            })
            .count();
        if done == 4 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let conc_ms = tc.elapsed().as_secs_f64() * 1000.0;
    let conc_io = process_io_write_bytes().saturating_sub(io_before_c);
    let (rss_c, peak_c) = process_rss_and_peak_mb();
    println!(
        "PERF-07 (4 concurrent x 25 MiB = 100 MiB): wall={:.1} ms ({:.1} MiB/s agg), io_write={} B, rss={:.1} MiB, peak_ws={:.1} MiB",
        conc_ms,
        100.0 / (conc_ms / 1000.0),
        conc_io,
        rss_c,
        peak_c
    );

    // PERF-08: Engine cold initialization + startup reconciliation on 100-row isolated DB
    let mut init_ms_samples = Vec::with_capacity(5);
    for _ in 0..5 {
        let t0 = Instant::now();
        let d = Database::open(db_dir.path().join("perf_sqlite.sqlite")).unwrap();
        d.reconcile_on_startup().unwrap();
        let _m = DownloadManager::new(d, EventBus::default()).unwrap();
        init_ms_samples.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    let med_init_ms = median_f64(&mut init_ms_samples);
    println!(
        "PERF-08 (Core cold DB open + reconcile(100) + DownloadManager init, 5 runs): median={:.2} ms, range=[{:.2}..{:.2}] ms",
        med_init_ms,
        init_ms_samples[0],
        init_ms_samples.last().unwrap()
    );

    // PERF-09: EventBus broadcast lag behavior (capacity=256 burst of 1000 events) + V2 ProgressStreamGuard throughput
    let bus = EventBus::default(); // capacity 256
    let mut slow_rx = bus.subscribe();
    let tb = Instant::now();
    for i in 0..1000u64 {
        bus.emit(DownloadEvent::Progress(tdm_core::DownloadProgress {
            id: "burst-1".to_string(),
            downloaded_bytes: i * 1024,
            total_bytes: Some(1_024_000),
            speed_bps: 500_000,
            eta_seconds: Some(2),
            state: JobState::Downloading,
            error_message: None,
        }));
    }
    let emit_us = tb.elapsed().as_secs_f64() * 1_000_000.0;
    let lagged_count = match slow_rx.recv().await {
        Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => skipped,
        _ => 0,
    };
    let mut guard = ProgressStreamGuard::new("burst-1", RunId::INITIAL);
    let tg = Instant::now();
    for seq in 1..=10_000u64 {
        let ev = TaskProgressEventV2 {
            event_version: PROGRESS_EVENT_V2_VERSION,
            task_id: "burst-1".to_string(),
            run_id: RunId::INITIAL,
            seq,
            stage: TaskStage::Downloading,
            stage_status: StageStatus::Active,
            stage_label: "Downloading".to_string(),
            timestamp_ms: 1000 + seq,
            downloaded_bytes: seq * 1024,
            total_bytes: Some(20_000_000),
            instantaneous_bps: 1_000_000,
            smoothed_bps: 1_000_000,
            eta_seconds: Some(10),
            completed_units: None,
            total_units: None,
            retry_count: 0,
            max_retries: 5,
            processing_percent: None,
            overall_percent: Some(50.0),
            error: None,
        };
        guard.accept(&ev).unwrap();
    }
    let guard_ms = tg.elapsed().as_secs_f64() * 1000.0;
    println!(
        "PERF-09 (EventBus cap=256 burst 1000): emit={:.1} us, lagged_skipped={} (reproduces v1.0.9 lag-death condition); ProgressStreamGuard 10,000 events={:.2} ms ({:.0} ns/event)",
        emit_us,
        lagged_count,
        guard_ms,
        (guard_ms * 1_000_000.0) / 10_000.0
    );

    cancel.cancel();
}
