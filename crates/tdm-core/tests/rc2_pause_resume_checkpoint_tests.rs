//! Isolated V2 RC1->RC2 Pause / Resume / Cancel / Failure / Checkpoint Regression Tests.
//!
//! Strictly isolated using per-test `tempfile::tempdir()`, `TORI_ALLOW_LOOPBACK=1`,
//! and an in-process Range-recording HTTP loopback server. Zero production state contact.

use sha2::{Digest, Sha256};
use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};
use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Mutex;
use tokio::time::sleep;
use tokio_util::sync::CancellationToken;

use tdm_core::db::Database;
use tdm_core::engine::events::EventBus;
use tdm_core::engine::manager::DownloadManager;
use tdm_core::error::EngineError;
use tdm_core::types::{ChunkRecord, DownloadJob, JobState, Priority};
use tdm_core::v2::error::V2Error;
use tdm_core::v2::state::{RunId, TaskStage};
use tdm_core::v2::transfer::checkpoint::TransferCheckpoint;
use tdm_core::v2::transfer::dash::DashTrackCheckpoint;
use tdm_core::v2::transfer::hls::HlsCheckpoint;

static ALLOW_LOOPBACK: Once = Once::new();

fn enable_loopback_tests() {
    ALLOW_LOOPBACK.call_once(|| {
        std::env::set_var("TORI_ALLOW_LOOPBACK", "1");
    });
}

fn deterministic_payload(len: usize) -> (Vec<u8>, String) {
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        out.push(((i.wrapping_mul(37).wrapping_add(13)) & 0xFF) as u8);
    }
    let mut hasher = Sha256::new();
    hasher.update(&out);
    (out, format!("{:x}", hasher.finalize()))
}

fn file_sha256(path: &Path) -> String {
    let data = fs::read(path).expect("read file for sha256");
    let mut hasher = Sha256::new();
    hasher.update(&data);
    format!("{:x}", hasher.finalize())
}

#[derive(Debug, Clone)]
struct RecordedRequest {
    method: String,
    range: Option<(u64, Option<u64>)>,
    #[allow(dead_code)]
    if_range: Option<String>,
}

#[derive(Debug, Clone)]
struct RangeServerBehavior {
    etag: Option<String>,
    last_modified: Option<String>,
    accept_ranges: bool,
    status_override: Option<u16>,
    stream_chunk_size: usize,
    stream_chunk_delay: Duration,
}

impl Default for RangeServerBehavior {
    fn default() -> Self {
        Self {
            etag: Some("\"rc2-etag-v1\"".to_string()),
            last_modified: Some("Fri, 05 Dec 2026 12:00:00 GMT".to_string()),
            accept_ranges: true,
            status_override: None,
            stream_chunk_size: 16 * 1024,
            stream_chunk_delay: Duration::ZERO,
        }
    }
}

struct ControlledRangeServer {
    addr: SocketAddr,
    behavior: Arc<Mutex<RangeServerBehavior>>,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    wire_bytes_sent: Arc<AtomicU64>,
    cancel_token: CancellationToken,
}

impl ControlledRangeServer {
    async fn start(payload: Vec<u8>, initial: RangeServerBehavior) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback server");
        let addr = listener.local_addr().expect("local addr");
        let behavior = Arc::new(Mutex::new(initial));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let wire_bytes_sent = Arc::new(AtomicU64::new(0));
        let cancel_token = CancellationToken::new();

        let payload = Arc::new(payload);
        let srv_b = Arc::clone(&behavior);
        let srv_reqs = Arc::clone(&requests);
        let srv_wire = Arc::clone(&wire_bytes_sent);
        let srv_cancel = cancel_token.clone();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = srv_cancel.cancelled() => break,
                    accept_res = listener.accept() => {
                        let (mut stream, _) = match accept_res {
                            Ok(pair) => pair,
                            Err(_) => break,
                        };
                        let payload_c = Arc::clone(&payload);
                        let b_c = Arc::clone(&srv_b);
                        let reqs_c = Arc::clone(&srv_reqs);
                        let wire_c = Arc::clone(&srv_wire);
                        let conn_cancel = srv_cancel.clone();

                        tokio::spawn(async move {
                            let mut buf = vec![0u8; 8192];
                            let n = match stream.read(&mut buf).await {
                                Ok(n) if n > 0 => n,
                                _ => return,
                            };
                            let req_str = String::from_utf8_lossy(&buf[..n]);
                            let first_line = req_str.lines().next().unwrap_or("");
                            let method = first_line
                                .split_whitespace()
                                .next()
                                .unwrap_or("GET")
                                .to_ascii_uppercase();

                            let range_hdr = req_str
                                .lines()
                                .find(|l| l.to_ascii_lowercase().starts_with("range:"))
                                .and_then(|l| {
                                    let spec = l.split_once(':')?.1.trim().strip_prefix("bytes=")?;
                                    let (s, e) = spec.split_once('-')?;
                                    let start = s.trim().parse::<u64>().ok()?;
                                    let end = if e.trim().is_empty() {
                                        None
                                    } else {
                                        Some(e.trim().parse::<u64>().ok()?)
                                    };
                                    Some((start, end))
                                });

                            let if_range_hdr = req_str
                                .lines()
                                .find(|l| l.to_ascii_lowercase().starts_with("if-range:"))
                                .and_then(|l| Some(l.split_once(':')?.1.trim().to_string()));

                            reqs_c.lock().await.push(RecordedRequest {
                                method: method.clone(),
                                range: range_hdr,
                                if_range: if_range_hdr.clone(),
                            });

                            let beh = b_c.lock().await.clone();
                            let total_len = payload_c.len() as u64;

                            if let Some(code) = beh.status_override {
                                let hdr = format!(
                                    "HTTP/1.1 {} Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                                    code
                                );
                                let _ = stream.write_all(hdr.as_bytes()).await;
                                let _ = stream.shutdown().await;
                                return;
                            }

                            let (status_line, slice, content_range) =
                                if let Some((start, end_opt)) = range_hdr {
                                    let if_range_mismatch = match (&if_range_hdr, &beh.etag) {
                                        (Some(ir), Some(et)) => ir.trim() != et.trim(),
                                        _ => false,
                                    };
                                    if !beh.accept_ranges || if_range_mismatch {
                                        ("200 OK", &payload_c[..], None)
                                    } else if start >= total_len {
                                        (
                                            "416 Range Not Satisfiable",
                                            &payload_c[0..0],
                                            Some(format!("bytes */{}", total_len)),
                                        )
                                    } else {
                                        let end = end_opt
                                            .unwrap_or(total_len.saturating_sub(1))
                                            .min(total_len.saturating_sub(1));
                                        let s = start as usize;
                                        let e = (end as usize) + 1;
                                        (
                                            "206 Partial Content",
                                            &payload_c[s..e],
                                            Some(format!("bytes {}-{}/{}", start, end, total_len)),
                                        )
                                    }
                                } else {
                                    ("200 OK", &payload_c[..], None)
                                };

                            let mut headers = Vec::new();
                            headers.push(format!("HTTP/1.1 {}", status_line));
                            if method == "HEAD" && status_line.starts_with("200") {
                                headers.push(format!("Content-Length: {}", total_len));
                            } else {
                                headers.push(format!("Content-Length: {}", slice.len()));
                            }
                            if beh.accept_ranges {
                                headers.push("Accept-Ranges: bytes".to_string());
                            }
                            if let Some(ref et) = beh.etag {
                                headers.push(format!("ETag: {}", et));
                            }
                            if let Some(ref lm) = beh.last_modified {
                                headers.push(format!("Last-Modified: {}", lm));
                            }
                            if let Some(cr) = content_range {
                                headers.push(format!("Content-Range: {}", cr));
                            }
                            headers.push("Connection: close\r\n\r\n".to_string());

                            if stream.write_all(headers.join("\r\n").as_bytes()).await.is_err() {
                                return;
                            }
                            if method == "HEAD" || slice.is_empty() {
                                let _ = stream.flush().await;
                                return;
                            }

                            let chunk_sz = beh.stream_chunk_size.max(1024);
                            for part in slice.chunks(chunk_sz) {
                                let delay = b_c.lock().await.stream_chunk_delay;
                                if !delay.is_zero() {
                                    tokio::select! {
                                        _ = conn_cancel.cancelled() => return,
                                        _ = sleep(delay) => {}
                                    }
                                }
                                if stream.write_all(part).await.is_err() {
                                    return;
                                }
                                wire_c.fetch_add(part.len() as u64, Ordering::SeqCst);
                            }
                            let _ = stream.flush().await;
                        });
                    }
                }
            }
        });

        Self {
            addr,
            behavior,
            requests,
            wire_bytes_sent,
            cancel_token,
        }
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/payload.bin", self.addr.port())
    }

    async fn update_behavior(&self, next: RangeServerBehavior) {
        *self.behavior.lock().await = next;
    }

    async fn recorded_requests(&self) -> Vec<RecordedRequest> {
        self.requests.lock().await.clone()
    }

    fn wire_bytes_sent(&self) -> u64 {
        self.wire_bytes_sent.load(Ordering::SeqCst)
    }
}

impl Drop for ControlledRangeServer {
    fn drop(&mut self) {
        self.cancel_token.cancel();
    }
}

async fn wait_for_settled_state(
    manager: &DownloadManager,
    id: &str,
    expected_state: JobState,
    timeout: Duration,
) -> DownloadJob {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(job) = manager.get_download(id).expect("get_download") {
            if job.state == expected_state {
                return job;
            }
            if job.state == JobState::Failed && expected_state != JobState::Failed {
                panic!(
                    "Job {} settled unexpectedly into Failed: {:?}",
                    id, job.error_message
                );
            }
        }
        assert!(
            Instant::now() < deadline,
            "Timed out waiting for job {} to reach {:?}",
            id,
            expected_state
        );
        sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn test_v2_pause_persists_checkpoint_and_resume_uses_nonzero_range() {
    enable_loopback_tests();
    let tmp = tempdir().unwrap();
    let db = Database::open(tmp.path().join("db.sqlite")).unwrap();
    let manager = DownloadManager::new(db.clone(), EventBus::default()).unwrap();
    let dest_dir = tmp.path().join("downloads");
    fs::create_dir_all(&dest_dir).unwrap();

    let (payload, expected_sha) = deterministic_payload(512 * 1024);
    let server = ControlledRangeServer::start(
        payload,
        RangeServerBehavior {
            stream_chunk_size: 8 * 1024,
            stream_chunk_delay: Duration::from_millis(25),
            ..Default::default()
        },
    )
    .await;

    let job = manager
        .create_download_v2_direct(
            &server.url(),
            Some(dest_dir.to_str().unwrap()),
            Some("pause_resume_range.bin"),
            Priority::Normal,
            Some(4),
            None,
        )
        .await
        .expect("create_download_v2_direct");

    manager.start_download(&job.id).expect("start_download");

    // Wait until server sent enough bytes across active Range streams, then pause.
    let deadline = Instant::now() + Duration::from_secs(10);
    while server.wire_bytes_sent() < 96 * 1024 {
        assert!(Instant::now() < deadline, "server never reached 96 KiB");
        sleep(Duration::from_millis(20)).await;
    }
    manager.pause_download(&job.id).expect("pause_download");

    // Verify clean Pause settlement (NOT Failed, NOT "Transfer was cancelled") and real DB/chunk checkpoint.
    sleep(Duration::from_millis(250)).await;
    let paused_job = wait_for_settled_state(&manager, &job.id, JobState::Paused, Duration::from_secs(5)).await;
    assert_eq!(paused_job.error_message, None);
    let paused_task = db.get_task_v2(&job.id).unwrap().unwrap();
    assert_eq!(paused_task.stage, TaskStage::Paused);
    assert!(paused_task.failure_info.is_none());

    let chunks = manager.get_chunks(&job.id).expect("get_chunks");
    assert!(!chunks.is_empty(), "checkpoint must persist download_chunks");
    let chunk_sum: u64 = chunks.iter().map(|c| c.written_bytes).sum();
    assert!(
        chunk_sum > 0 && chunk_sum < 512 * 1024,
        "chunk checkpoint must be strictly partial: {}",
        chunk_sum
    );
    assert_eq!(paused_job.downloaded_bytes, chunk_sum);
    assert!(Path::new(&paused_job.temp_path).is_file());

    let reqs_before_resume = server.recorded_requests().await.len();
    let wire_before_resume = server.wire_bytes_sent();
    assert!(wire_before_resume < 512 * 1024);

    // Resume fast and confirm Range resumption from non-zero offsets without restarting from 0.
    server
        .update_behavior(RangeServerBehavior {
            stream_chunk_delay: Duration::ZERO,
            ..Default::default()
        })
        .await;
    manager.resume_download(&job.id).expect("resume_download");

    let done_job =
        wait_for_settled_state(&manager, &job.id, JobState::Completed, Duration::from_secs(10))
            .await;
    assert_eq!(done_job.downloaded_bytes, 512 * 1024);
    assert_eq!(done_job.error_message, None);
    let done_task = db.get_task_v2(&job.id).unwrap().unwrap();
    assert_eq!(done_task.stage, TaskStage::Completed);

    let all_reqs = server.recorded_requests().await;
    let resumed_get_ranges: Vec<(u64, Option<u64>)> = all_reqs[reqs_before_resume..]
        .iter()
        .filter(|r| r.method == "GET")
        .filter_map(|r| r.range)
        .collect();
    assert!(
        !resumed_get_ranges.is_empty(),
        "resume must issue HTTP Range GET requests"
    );
    assert!(
        resumed_get_ranges.iter().any(|(start, _)| *start > 0),
        "at least one resumed chunk must request Range start > 0, got {:?}",
        resumed_get_ranges
    );

    let total_wire = server.wire_bytes_sent();
    assert!(
        total_wire < 640 * 1024,
        "resume restarted instead of continuing cleanly: wire={} vs file=524288",
        total_wire
    );

    let final_path = dest_dir.join("pause_resume_range.bin");
    assert_eq!(file_sha256(&final_path), expected_sha);
}

#[tokio::test]
async fn test_v2_multiple_pause_resume_cycles_preserve_byte_exact_sha256() {
    enable_loopback_tests();
    let tmp = tempdir().unwrap();
    let db = Database::open(tmp.path().join("db.sqlite")).unwrap();
    let manager = DownloadManager::new(db.clone(), EventBus::default()).unwrap();
    let dest_dir = tmp.path().join("downloads");
    fs::create_dir_all(&dest_dir).unwrap();

    let (payload, expected_sha) = deterministic_payload(512 * 1024);
    let server = ControlledRangeServer::start(
        payload,
        RangeServerBehavior {
            stream_chunk_size: 8 * 1024,
            stream_chunk_delay: Duration::from_millis(20),
            ..Default::default()
        },
    )
    .await;

    let job = manager
        .create_download_v2_direct(
            &server.url(),
            Some(dest_dir.to_str().unwrap()),
            Some("multi_cycle.bin"),
            Priority::Normal,
            Some(2),
            None,
        )
        .await
        .unwrap();

    manager.start_download(&job.id).unwrap();

    // Cycle 1
    let deadline1 = Instant::now() + Duration::from_secs(10);
    while server.wire_bytes_sent() < 80 * 1024 {
        assert!(Instant::now() < deadline1);
        sleep(Duration::from_millis(15)).await;
    }
    manager.pause_download(&job.id).unwrap();
    sleep(Duration::from_millis(200)).await;
    let p1 = wait_for_settled_state(&manager, &job.id, JobState::Paused, Duration::from_secs(5)).await;
    assert!(p1.downloaded_bytes > 0 && p1.downloaded_bytes < 512 * 1024);

    // Cycle 2
    manager.resume_download(&job.id).unwrap();
    let target2 = p1.downloaded_bytes + 80 * 1024;
    let deadline2 = Instant::now() + Duration::from_secs(10);
    while server.wire_bytes_sent() < target2 {
        assert!(Instant::now() < deadline2);
        sleep(Duration::from_millis(15)).await;
    }
    manager.pause_download(&job.id).unwrap();
    sleep(Duration::from_millis(200)).await;
    let p2 = wait_for_settled_state(&manager, &job.id, JobState::Paused, Duration::from_secs(5)).await;
    assert!(
        p2.downloaded_bytes > p1.downloaded_bytes,
        "second pause checkpoint {} must exceed first {}",
        p2.downloaded_bytes,
        p1.downloaded_bytes
    );

    // Final resume -> Completed
    server
        .update_behavior(RangeServerBehavior {
            stream_chunk_delay: Duration::ZERO,
            ..Default::default()
        })
        .await;
    manager.resume_download(&job.id).unwrap();
    let done =
        wait_for_settled_state(&manager, &job.id, JobState::Completed, Duration::from_secs(10))
            .await;
    assert_eq!(done.downloaded_bytes, 512 * 1024);
    assert_eq!(file_sha256(&dest_dir.join("multi_cycle.bin")), expected_sha);
}

#[tokio::test]
async fn test_v2_pause_immediately_after_start_and_pause_near_completion() {
    enable_loopback_tests();
    let tmp = tempdir().unwrap();
    let db = Database::open(tmp.path().join("db.sqlite")).unwrap();
    let manager = DownloadManager::new(db.clone(), EventBus::default()).unwrap();
    let dest_dir = tmp.path().join("downloads");
    fs::create_dir_all(&dest_dir).unwrap();

    let (payload, expected_sha) = deterministic_payload(256 * 1024);
    let server = ControlledRangeServer::start(
        payload,
        RangeServerBehavior {
            stream_chunk_size: 8 * 1024,
            stream_chunk_delay: Duration::from_millis(30),
            ..Default::default()
        },
    )
    .await;

    let job = manager
        .create_download_v2_direct(
            &server.url(),
            Some(dest_dir.to_str().unwrap()),
            Some("immediate_and_tail_pause.bin"),
            Priority::Normal,
            Some(2),
            None,
        )
        .await
        .unwrap();

    // Pause immediately at start (0ms)
    manager.start_download(&job.id).unwrap();
    manager.pause_download(&job.id).unwrap();
    sleep(Duration::from_millis(200)).await;
    let p_imm =
        wait_for_settled_state(&manager, &job.id, JobState::Paused, Duration::from_secs(5)).await;
    assert_eq!(p_imm.error_message, None);
    assert_eq!(db.get_task_v2(&job.id).unwrap().unwrap().stage, TaskStage::Paused);

    // Resume and pause near completion (~70% wired, still strictly partial)
    server
        .update_behavior(RangeServerBehavior {
            stream_chunk_size: 4 * 1024,
            stream_chunk_delay: Duration::from_millis(35),
            ..Default::default()
        })
        .await;
    let wire_before_tail = server.wire_bytes_sent();
    manager.resume_download(&job.id).unwrap();
    let deadline_tail = Instant::now() + Duration::from_secs(10);
    while server.wire_bytes_sent() < wire_before_tail + 160 * 1024 {
        assert!(Instant::now() < deadline_tail);
        sleep(Duration::from_millis(15)).await;
    }
    manager.pause_download(&job.id).unwrap();
    sleep(Duration::from_millis(200)).await;
    let p_near =
        wait_for_settled_state(&manager, &job.id, JobState::Paused, Duration::from_secs(5)).await;
    assert!(
        p_near.downloaded_bytes >= 128 * 1024 && p_near.downloaded_bytes < 256 * 1024,
        "expected partial near-end checkpoint in [128 KiB, 256 KiB), got {}",
        p_near.downloaded_bytes
    );

    // Finish cleanly and verify pausing an already-Completed job is a safe no-op
    server
        .update_behavior(RangeServerBehavior {
            stream_chunk_delay: Duration::ZERO,
            ..Default::default()
        })
        .await;
    manager.resume_download(&job.id).unwrap();
    let done =
        wait_for_settled_state(&manager, &job.id, JobState::Completed, Duration::from_secs(10))
            .await;
    assert_eq!(done.downloaded_bytes, 256 * 1024);
    assert_eq!(
        file_sha256(&dest_dir.join("immediate_and_tail_pause.bin")),
        expected_sha
    );
    manager.pause_download(&job.id).unwrap();
    assert_eq!(
        manager.get_download(&job.id).unwrap().unwrap().state,
        JobState::Completed
    );
    assert_eq!(
        db.get_task_v2(&job.id).unwrap().unwrap().stage,
        TaskStage::Completed
    );
}

#[tokio::test]
async fn test_v2_pause_immediate_resume_race_without_settling_completes_byte_exact() {
    enable_loopback_tests();
    let tmp = tempdir().unwrap();
    let db = Database::open(tmp.path().join("db.sqlite")).unwrap();
    let manager = DownloadManager::new(db.clone(), EventBus::default()).unwrap();
    let dest_dir = tmp.path().join("downloads");
    fs::create_dir_all(&dest_dir).unwrap();

    let (payload, expected_sha) = deterministic_payload(256 * 1024);
    let server = ControlledRangeServer::start(
        payload,
        RangeServerBehavior {
            stream_chunk_size: 8 * 1024,
            stream_chunk_delay: Duration::from_millis(25),
            ..Default::default()
        },
    )
    .await;

    let job = manager
        .create_download_v2_direct(
            &server.url(),
            Some(dest_dir.to_str().unwrap()),
            Some("race_resume.bin"),
            Priority::Normal,
            Some(4),
            None,
        )
        .await
        .unwrap();

    manager.start_download(&job.id).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while server.wire_bytes_sent() < 48 * 1024 {
        assert!(Instant::now() < deadline);
        sleep(Duration::from_millis(15)).await;
    }

    // Immediate pause -> 0ms resume without waiting for worker settle
    server
        .update_behavior(RangeServerBehavior {
            stream_chunk_delay: Duration::ZERO,
            ..Default::default()
        })
        .await;
    manager.pause_download(&job.id).unwrap();
    manager.resume_download(&job.id).unwrap();

    let done =
        wait_for_settled_state(&manager, &job.id, JobState::Completed, Duration::from_secs(10))
            .await;
    assert_eq!(done.error_message, None);
    assert_eq!(done.downloaded_bytes, 256 * 1024);
    assert_eq!(file_sha256(&dest_dir.join("race_resume.bin")), expected_sha);
}

#[tokio::test]
async fn test_v2_explicit_cancel_distinct_from_pause_and_cannot_resume() {
    enable_loopback_tests();
    let tmp = tempdir().unwrap();
    let db = Database::open(tmp.path().join("db.sqlite")).unwrap();
    let manager = DownloadManager::new(db.clone(), EventBus::default()).unwrap();
    let dest_dir = tmp.path().join("downloads");
    fs::create_dir_all(&dest_dir).unwrap();

    let (payload, _) = deterministic_payload(256 * 1024);
    let server = ControlledRangeServer::start(
        payload,
        RangeServerBehavior {
            stream_chunk_size: 8 * 1024,
            stream_chunk_delay: Duration::from_millis(25),
            ..Default::default()
        },
    )
    .await;

    let job = manager
        .create_download_v2_direct(
            &server.url(),
            Some(dest_dir.to_str().unwrap()),
            Some("cancel_distinct.bin"),
            Priority::Normal,
            Some(2),
            None,
        )
        .await
        .unwrap();

    manager.start_download(&job.id).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while server.wire_bytes_sent() < 48 * 1024 {
        assert!(Instant::now() < deadline);
        sleep(Duration::from_millis(15)).await;
    }

    manager.cancel_download(&job.id).expect("cancel_download");
    sleep(Duration::from_millis(250)).await;

    let canceled = wait_for_settled_state(
        &manager,
        &job.id,
        JobState::Cancelled,
        Duration::from_secs(5),
    )
    .await;
    assert_eq!(canceled.error_message, None);
    let task_v2 = db.get_task_v2(&job.id).unwrap().unwrap();
    assert_eq!(task_v2.stage, TaskStage::Canceled);
    assert!(task_v2.failure_info.is_none());
    assert!(!dest_dir.join("cancel_distinct.bin").exists());

    // Resuming an explicitly canceled terminal job must NOT revive it.
    let _ = manager.resume_download(&job.id);
    sleep(Duration::from_millis(150)).await;
    assert_eq!(
        manager.get_download(&job.id).unwrap().unwrap().state,
        JobState::Cancelled
    );
}

#[tokio::test]
async fn test_v2_real_http_and_etag_errors_set_failed_with_failure_info_and_retry_recovers() {
    enable_loopback_tests();
    let tmp = tempdir().unwrap();
    let db = Database::open(tmp.path().join("db.sqlite")).unwrap();
    let manager = DownloadManager::new(db.clone(), EventBus::default()).unwrap();
    let dest_dir = tmp.path().join("downloads");
    fs::create_dir_all(&dest_dir).unwrap();

    let (payload, expected_sha) = deterministic_payload(256 * 1024);
    let server = ControlledRangeServer::start(
        payload,
        RangeServerBehavior {
            etag: Some("\"etag-v1\"".to_string()),
            stream_chunk_size: 8 * 1024,
            stream_chunk_delay: Duration::from_millis(20),
            ..Default::default()
        },
    )
    .await;

    // Part A: Genuine HTTP 500 during active transfer -> Failed + retry recovers cleanly
    let job_a = manager
        .create_download_v2_direct(
            &server.url(),
            Some(dest_dir.to_str().unwrap()),
            Some("error_then_retry.bin"),
            Priority::Normal,
            Some(2),
            None,
        )
        .await
        .unwrap();

    server
        .update_behavior(RangeServerBehavior {
            status_override: Some(500),
            ..Default::default()
        })
        .await;
    manager.start_download(&job_a.id).unwrap();

    let failed_a =
        wait_for_settled_state(&manager, &job_a.id, JobState::Failed, Duration::from_secs(15)).await;
    assert!(failed_a.error_message.is_some());
    let task_a = db.get_task_v2(&job_a.id).unwrap().unwrap();
    assert_eq!(task_a.stage, TaskStage::Failed);
    assert!(task_a.failure_info.is_some());

    // Restore server and retry cleanly
    server
        .update_behavior(RangeServerBehavior {
            etag: Some("\"etag-v1\"".to_string()),
            stream_chunk_delay: Duration::ZERO,
            ..Default::default()
        })
        .await;
    manager.retry_download(&job_a.id).expect("retry_download");
    let retried =
        wait_for_settled_state(&manager, &job_a.id, JobState::Completed, Duration::from_secs(10))
            .await;
    assert_eq!(retried.downloaded_bytes, 256 * 1024);
    assert_eq!(
        file_sha256(&dest_dir.join("error_then_retry.bin")),
        expected_sha
    );

    // Part B: ETag mutation across pause -> resume fails closed instead of mixing mismatched bytes
    server
        .update_behavior(RangeServerBehavior {
            etag: Some("\"etag-v1\"".to_string()),
            stream_chunk_size: 4 * 1024,
            stream_chunk_delay: Duration::from_millis(40),
            ..Default::default()
        })
        .await;
    let job_b = manager
        .create_download_v2_direct(
            &server.url(),
            Some(dest_dir.to_str().unwrap()),
            Some("etag_mismatch.bin"),
            Priority::Normal,
            Some(2),
            None,
        )
        .await
        .unwrap();
    let wire_before_b = server.wire_bytes_sent();
    manager.start_download(&job_b.id).unwrap();
    let deadline_b = Instant::now() + Duration::from_secs(10);
    while server.wire_bytes_sent() < wire_before_b + 48 * 1024 {
        assert!(Instant::now() < deadline_b);
        sleep(Duration::from_millis(15)).await;
    }
    manager.pause_download(&job_b.id).unwrap();
    sleep(Duration::from_millis(200)).await;
    let paused_b =
        wait_for_settled_state(&manager, &job_b.id, JobState::Paused, Duration::from_secs(5)).await;
    assert!(
        paused_b.downloaded_bytes > 0 && paused_b.downloaded_bytes < 256 * 1024,
        "expected partial checkpoint before ETag mutation test, got {}",
        paused_b.downloaded_bytes
    );

    server
        .update_behavior(RangeServerBehavior {
            etag: Some("\"etag-v2-mutated\"".to_string()),
            stream_chunk_delay: Duration::ZERO,
            ..Default::default()
        })
        .await;
    manager.resume_download(&job_b.id).unwrap();
    let failed_b =
        wait_for_settled_state(&manager, &job_b.id, JobState::Failed, Duration::from_secs(10)).await;
    assert!(failed_b.error_message.is_some());
    assert_eq!(db.get_task_v2(&job_b.id).unwrap().unwrap().stage, TaskStage::Failed);
    assert!(!dest_dir.join("etag_mismatch.bin").exists());
}

#[tokio::test]
async fn test_v2_resume_across_manager_restart_completes_byte_exact() {
    enable_loopback_tests();
    let tmp = tempdir().unwrap();
    let db_path = tmp.path().join("restart.sqlite");
    let dest_dir = tmp.path().join("downloads");
    fs::create_dir_all(&dest_dir).unwrap();

    let (payload, expected_sha) = deterministic_payload(512 * 1024);
    let server = ControlledRangeServer::start(
        payload,
        RangeServerBehavior {
            stream_chunk_size: 8 * 1024,
            stream_chunk_delay: Duration::from_millis(25),
            ..Default::default()
        },
    )
    .await;

    let job_id = {
        let db1 = Database::open(&db_path).unwrap();
        let mgr1 = DownloadManager::new(db1, EventBus::default()).unwrap();
        let job = mgr1
            .create_download_v2_direct(
                &server.url(),
                Some(dest_dir.to_str().unwrap()),
                Some("restart_resume.bin"),
                Priority::Normal,
                Some(4),
                None,
            )
            .await
            .unwrap();
        mgr1.start_download(&job.id).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while server.wire_bytes_sent() < 64 * 1024 {
            assert!(Instant::now() < deadline);
            sleep(Duration::from_millis(15)).await;
        }
        mgr1.pause_download(&job.id).unwrap();
        sleep(Duration::from_millis(250)).await;
        let paused =
            wait_for_settled_state(&mgr1, &job.id, JobState::Paused, Duration::from_secs(5)).await;
        assert!(paused.downloaded_bytes > 0);
        job.id
    };

    // Simulate fresh process reopening the SQLite database & resuming the paused task.
    server
        .update_behavior(RangeServerBehavior {
            stream_chunk_delay: Duration::ZERO,
            ..Default::default()
        })
        .await;
    let db2 = Database::open(&db_path).unwrap();
    let mgr2 = DownloadManager::new(db2, EventBus::default()).unwrap();
    let reqs_before = server.recorded_requests().await.len();

    mgr2.resume_download(&job_id).expect("resume after restart");
    let done =
        wait_for_settled_state(&mgr2, &job_id, JobState::Completed, Duration::from_secs(10)).await;
    assert_eq!(done.downloaded_bytes, 512 * 1024);
    assert_eq!(
        file_sha256(&dest_dir.join("restart_resume.bin")),
        expected_sha
    );

    let reqs_after = server.recorded_requests().await;
    assert!(
        reqs_after[reqs_before..]
            .iter()
            .filter(|r| r.method == "GET")
            .filter_map(|r| r.range)
            .any(|(s, _)| s > 0),
        "restarted manager must resume from persisted Range offset"
    );
}

#[tokio::test]
async fn test_v2_tampered_progress_without_part_or_chunks_starts_cleanly_from_zero() {
    enable_loopback_tests();
    let tmp = tempdir().unwrap();
    let db = Database::open(tmp.path().join("db.sqlite")).unwrap();
    let manager = DownloadManager::new(db.clone(), EventBus::default()).unwrap();
    let dest_dir = tmp.path().join("downloads");
    fs::create_dir_all(&dest_dir).unwrap();

    let (payload, expected_sha) = deterministic_payload(128 * 1024);
    let server = ControlledRangeServer::start(payload, RangeServerBehavior::default()).await;

    let job = manager
        .create_download_v2_direct(
            &server.url(),
            Some(dest_dir.to_str().unwrap()),
            Some("tampered_cp.bin"),
            Priority::Normal,
            Some(2),
            None,
        )
        .await
        .unwrap();

    // Case 1: Tampered DB counter with NO chunks & NO .tdm-part
    db.update_downloaded_bytes(&job.id, 99_999).unwrap();
    let cp1 = TransferCheckpoint::load_and_reconcile(&db, &job.id, Path::new(&job.temp_path))
        .unwrap()
        .unwrap();
    assert_eq!(cp1.downloaded_bytes, 0);
    assert!(!cp1.can_resume_chunks(Some(128 * 1024), Path::new(&job.temp_path)));

    // Case 2: Valid chunk rows in DB, but .tdm-part deleted on disk -> refuses resume cleanly
    db.persist_transfer_checkpoint(
        &job.id,
        &[ChunkRecord {
            id: None,
            download_id: job.id.clone(),
            chunk_index: 0,
            start_byte: 0,
            end_byte: 128 * 1024 - 1,
            written_bytes: 65_536,
            is_complete: false,
        }],
        65_536,
    )
    .unwrap();
    let cp2 = TransferCheckpoint::load_and_reconcile(&db, &job.id, Path::new(&job.temp_path))
        .unwrap()
        .unwrap();
    assert_eq!(cp2.downloaded_bytes, 0);
    assert!(!cp2.can_resume_chunks(Some(128 * 1024), Path::new(&job.temp_path)));

    // Starting download must reset baseline to 0 and fetch full file cleanly to SHA-256 match!
    manager.start_download(&job.id).unwrap();
    let done =
        wait_for_settled_state(&manager, &job.id, JobState::Completed, Duration::from_secs(10))
            .await;
    assert_eq!(done.downloaded_bytes, 128 * 1024);
    assert_eq!(file_sha256(&dest_dir.join("tampered_cp.bin")), expected_sha);

    let get_starts: Vec<u64> = server
        .recorded_requests()
        .await
        .into_iter()
        .filter(|r| r.method == "GET")
        .filter_map(|r| r.range.map(|(s, _)| s))
        .collect();
    assert!(get_starts.contains(&0));
    let _ = RunId::INITIAL;
}

#[test]
fn test_v2_cancellation_error_mapping_and_segmented_checkpoint_reconciliation() {
    assert!(matches!(
        EngineError::from(V2Error::TransferCancelled),
        EngineError::Cancelled
    ));
    assert!(matches!(
        EngineError::from(V2Error::ProcessingCancelled),
        EngineError::Cancelled
    ));
    assert!(matches!(
        EngineError::from(V2Error::ResourceChanged {
            field: "etag".to_string(),
            expected: "a".to_string(),
            actual: "b".to_string(),
        }),
        EngineError::ETagMismatch { .. }
    ));

    let tmp = tempdir().unwrap();
    let hls_part = tmp.path().join("seg.hls.ts");
    let hls_cp = tmp.path().join("seg.hls.cp.json");
    fs::write(&hls_part, vec![1u8; 4096]).unwrap();
    let cp = HlsCheckpoint {
        playlist_url: "https://example.com/a.m3u8".to_string(),
        total_segments: 4,
        completed_segments: vec![0, 1],
        total_downloaded_bytes: 4096,
    };
    cp.save_atomic(&hls_cp).unwrap();
    let loaded = HlsCheckpoint::load_and_reconcile(&hls_cp, &hls_part);
    assert_eq!(loaded.completed_segments, vec![0, 1]);
    assert_eq!(loaded.total_downloaded_bytes, 4096);

    // Truncated part file invalidates stale HLS checkpoint safely
    fs::write(&hls_part, vec![1u8; 1024]).unwrap();
    let invalidated = HlsCheckpoint::load_and_reconcile(&hls_cp, &hls_part);
    assert!(invalidated.completed_segments.is_empty());
    assert_eq!(invalidated.total_downloaded_bytes, 0);

    let dash_part = tmp.path().join("track.dash.mp4");
    let dash_cp = tmp.path().join("track.dash.cp.json");
    fs::write(&dash_part, vec![2u8; 8192]).unwrap();
    let dcp = DashTrackCheckpoint {
        track_kind: "video".to_string(),
        representation_id: "v0".to_string(),
        total_segments: 10,
        completed_segments: vec![0, 1, 2],
        total_downloaded_bytes: 8192,
    };
    dcp.save_atomic(&dash_cp).unwrap();
    let dloaded = DashTrackCheckpoint::load_and_reconcile(&dash_cp, &dash_part);
    assert_eq!(dloaded.completed_segments, vec![0, 1, 2]);
    assert_eq!(dloaded.total_downloaded_bytes, 8192);
}

#[tokio::test]
async fn test_legacy_create_download_and_pause_resume_never_taint_v2_stage() {
    enable_loopback_tests();
    let tmp = tempdir().unwrap();
    let db = Database::open(tmp.path().join("legacy_cli_path.sqlite")).unwrap();
    let manager = DownloadManager::new(db.clone(), EventBus::default()).unwrap();
    let dest_dir = tmp.path().join("downloads");
    fs::create_dir_all(&dest_dir).unwrap();

    let (payload, expected_sha) = deterministic_payload(512 * 1024);
    let server = ControlledRangeServer::start(
        payload,
        RangeServerBehavior {
            stream_chunk_size: 4 * 1024,
            stream_chunk_delay: Duration::from_millis(30),
            ..Default::default()
        },
    )
    .await;

    // Legacy creation entrypoint (used by CLI/v1 flows) MUST NOT get tainted with v2_stage=Downloading
    let job = manager
        .create_download(&server.url(), &dest_dir)
        .await
        .expect("legacy create_download");

    manager.start_download(&job.id).expect("start legacy download");
    let deadline = Instant::now() + Duration::from_secs(10);
    while server.wire_bytes_sent() < 64 * 1024 {
        assert!(Instant::now() < deadline);
        sleep(Duration::from_millis(15)).await;
    }

    manager.pause_download(&job.id).expect("pause legacy download");
    sleep(Duration::from_millis(200)).await;
    let paused =
        wait_for_settled_state(&manager, &job.id, JobState::Paused, Duration::from_secs(5)).await;
    assert_eq!(paused.error_message, None);

    let is_v2: bool = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT (v2_stage IS NOT NULL OR task_plan_json IS NOT NULL) FROM downloads WHERE id = ?1",
                [&job.id],
                |r| r.get(0),
            )
        })
        .unwrap();
    assert!(!is_v2, "legacy download must never acquire v2_stage during start/pause");

    server
        .update_behavior(RangeServerBehavior {
            stream_chunk_delay: Duration::ZERO,
            ..Default::default()
        })
        .await;
    manager.resume_download(&job.id).expect("resume legacy download");
    let done =
        wait_for_settled_state(&manager, &job.id, JobState::Completed, Duration::from_secs(10))
            .await;
    assert_eq!(done.downloaded_bytes, 512 * 1024);
    assert_eq!(file_sha256(Path::new(&done.target_path)), expected_sha);
}
