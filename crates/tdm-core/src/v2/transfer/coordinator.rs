//! Top-level V2 Transfer Coordinator (Gate 38.5 Phases 15 & 16).
//!
//! Orchestrates direct HTTP, HLS VOD, and DASH static transfers, enforcing
//! the 14-stage task state machine, generation fencing with `RunId`, atomic Windows
//! final publication, and honest capability gating for media requiring Gate 38.6 muxing.

use futures_util::StreamExt;
use reqwest::Client;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::db::Database;
use crate::types::ChunkRecord;
use crate::v2::capabilities::{CollisionPolicy, TransferStrategy};
use crate::v2::error::V2Error;
use crate::v2::plan::TaskPlan;
use crate::v2::security::UrlSecurityPolicy;
use crate::v2::state::{RunId, TaskStage};
use crate::v2::transfer::adaptive::{AdaptiveConnectionConfig, AdaptiveConnectionController};
use crate::v2::transfer::checkpoint::{
    clamp_chunks_to_physical_len, SidecarChunkCheckpoint, TransferCheckpoint,
};
use crate::v2::transfer::chunk::ChunkScheduler;
use crate::v2::transfer::limiter::CompositeBandwidthLimiter;
use crate::v2::transfer::range::{Range416Resolution, RangeValidator};
use crate::v2::transfer::retry::{
    classify_http_status, classify_transfer_error, compute_backoff, interruptible_sleep,
};
use crate::v2::transfer::session::TransferSession;
use crate::v2::transfer::validator::EntityValidators;
use crate::v2::transfer::writer::DurableFileWriter;

const PERIODIC_CHECKPOINT_INTERVAL: Duration = Duration::from_secs(1);
const PERIODIC_CHECKPOINT_BYTES: u64 = 1024 * 1024;
const PROGRESS_TICK_INTERVAL: Duration = Duration::from_millis(250);
const MAX_WORKER_RETRIES: u32 = 3;
const MAX_PROGRESS_RECONNECTS: u32 = 16;

#[derive(Clone)]
enum CheckpointTarget {
    Database { db: Arc<Database>, task_id: String },
    Sidecar { cp_path: PathBuf, task_id: String },
}

struct ChunkWorkerParams {
    client: Client,
    url: String,
    writer: DurableFileWriter,
    scheduler: Arc<ChunkScheduler>,
    worker_cancel: CancellationToken,
    parent_cancel: CancellationToken,
    fallback_cancel: CancellationToken,
    in_flight_bytes: Arc<AtomicU64>,
    validators_slot: Arc<Mutex<EntityValidators>>,
    checkpoint_target: CheckpointTarget,
    total_bytes: Option<u64>,
    referer: Option<String>,
    user_agent: Option<String>,
    chunk_rec: ChunkRecord,
    multi_chunk_start: bool,
    is_resuming: bool,
}

async fn persist_durable_checkpoint(
    target: &CheckpointTarget,
    writer: &DurableFileWriter,
    scheduler: &ChunkScheduler,
    part_path: &Path,
    total_bytes: Option<u64>,
    validators: &EntityValidators,
    run_id: RunId,
) -> Result<u64, V2Error> {
    let writer_sync = writer.clone();
    tokio::task::spawn_blocking(move || writer_sync.sync())
        .await
        .map_err(|e| V2Error::TransferError(format!("Disk sync task failed: {}", e)))??;

    let mut snapshot = scheduler.snapshot_chunks().await;
    let physical_len = fs::metadata(part_path).map(|m| m.len()).unwrap_or(0);
    clamp_chunks_to_physical_len(&mut snapshot, physical_len);
    let committed: u64 = snapshot.iter().map(|c| c.written_bytes).sum();

    let target_clone = target.clone();
    let validators_clone = validators.clone();
    tokio::task::spawn_blocking(move || match target_clone {
        CheckpointTarget::Database { db, task_id } => {
            TransferCheckpoint::persist_checkpoint(&db, &task_id, &snapshot, committed, run_id)
        }
        CheckpointTarget::Sidecar { cp_path, task_id } => SidecarChunkCheckpoint {
            task_id,
            total_bytes,
            downloaded_bytes: committed,
            chunks: snapshot,
            validators: validators_clone,
        }
        .save_atomic(&cp_path),
    })
    .await
    .map_err(|e| V2Error::DatabasePersistence(format!("Checkpoint task failed: {}", e)))??;

    Ok(committed)
}

async fn download_chunk_worker(mut p: ChunkWorkerParams) -> Result<(), V2Error> {
    if p.chunk_rec.is_complete {
        return Ok(());
    }
    let chunk_bound = p.chunk_rec.end_byte;
    if chunk_bound < (i64::MAX as u64)
        && p.chunk_rec.start_byte.saturating_add(p.chunk_rec.written_bytes) > chunk_bound
    {
        p.scheduler
            .update_progress(p.chunk_rec.chunk_index, p.chunk_rec.written_bytes, true)
            .await;
        return Ok(());
    }

    let mut retries = 0u32;
    let mut progress_reconnects = 0u32;

    loop {
        if p.worker_cancel.is_cancelled() {
            return if p.parent_cancel.is_cancelled() {
                Err(V2Error::TransferCancelled)
            } else {
                Ok(())
            };
        }

        let fetch_start = p.chunk_rec.start_byte + p.chunk_rec.written_bytes;
        let fetch_end = p.chunk_rec.end_byte;
        if fetch_end < (i64::MAX as u64) && fetch_start > fetch_end {
            p.scheduler
                .update_progress(p.chunk_rec.chunk_index, p.chunk_rec.written_bytes, true)
                .await;
            return Ok(());
        }

        let mut req = p.client.get(&p.url);
        if let Some(ref r) = p.referer {
            req = req.header(reqwest::header::REFERER, r);
        }
        if let Some(ref ua) = p.user_agent {
            req = req.header(reqwest::header::USER_AGENT, ua);
        }
        req = RangeValidator::apply_range_headers(req, fetch_start, fetch_end);
        if fetch_start > 0 {
            let val = p.validators_slot.lock().unwrap().clone();
            req = val.apply_if_range(req);
        }

        let resp_res = tokio::select! {
            _ = p.worker_cancel.cancelled() => {
                return if p.parent_cancel.is_cancelled() {
                    Err(V2Error::TransferCancelled)
                } else {
                    Ok(())
                };
            }
            res = req.send() => res,
        };

        let resp = match resp_res {
            Ok(r) => r,
            Err(e) => {
                if p.worker_cancel.is_cancelled() {
                    return if p.parent_cancel.is_cancelled() {
                        Err(V2Error::TransferCancelled)
                    } else {
                        Ok(())
                    };
                }
                let err = V2Error::TransferError(e.to_string());
                if classify_transfer_error(&err).is_transient() && retries < MAX_WORKER_RETRIES {
                    retries += 1;
                    let backoff = compute_backoff(retries, 300, 3000, None);
                    interruptible_sleep(backoff, &p.worker_cancel).await?;
                    continue;
                }
                return Err(err);
            }
        };

        let status = resp.status();
        if status == reqwest::StatusCode::PARTIAL_CONTENT {
            {
                let mut val = p.validators_slot.lock().unwrap();
                val.validate_response(resp.headers())?;
                if !val.has_validator() {
                    let captured = EntityValidators::from_headers(resp.headers(), p.total_bytes);
                    if captured.has_validator() {
                        if let CheckpointTarget::Database { ref db, ref task_id } = p.checkpoint_target {
                            let _ = db.update_entity_validators(
                                task_id,
                                captured.etag.as_ref().map(|e| e.raw()),
                                captured.last_modified.as_deref(),
                            );
                        }
                        *val = captured;
                    }
                }
            }

            let validated_cr = RangeValidator::validate_206_response(
                resp.headers(),
                fetch_start,
                fetch_end,
                p.total_bytes,
            )?;

            let mut bytes_in_attempt = 0u64;
            let mut stream = resp.bytes_stream();
            let mut stream_err: Option<V2Error> = None;

            loop {
                let item = tokio::select! {
                    _ = p.worker_cancel.cancelled() => {
                        return if p.parent_cancel.is_cancelled() {
                            Err(V2Error::TransferCancelled)
                        } else {
                            Ok(())
                        };
                    }
                    next = stream.next() => next,
                };

                let Some(next_res) = item else {
                    break;
                };

                match next_res {
                    Ok(data) => {
                        let offset = p.chunk_rec.start_byte + p.chunk_rec.written_bytes;
                        let effective_end = validated_cr.end.min(fetch_end);
                        if offset > effective_end {
                            break;
                        }
                        let max_allowed = (effective_end - offset + 1) as usize;
                        let slice = if data.len() > max_allowed {
                            &data[..max_allowed]
                        } else {
                            &data[..]
                        };
                        if !slice.is_empty() {
                            p.writer.write_at(offset, slice)?;
                            let len = slice.len() as u64;
                            p.chunk_rec.written_bytes += len;
                            bytes_in_attempt += len;
                            p.in_flight_bytes.fetch_add(len, Ordering::Relaxed);
                            p.scheduler
                                .update_progress(
                                    p.chunk_rec.chunk_index,
                                    p.chunk_rec.written_bytes,
                                    false,
                                )
                                .await;
                        }
                        if p.chunk_rec.start_byte + p.chunk_rec.written_bytes > effective_end {
                            break;
                        }
                    }
                    Err(e) => {
                        if p.worker_cancel.is_cancelled() {
                            return if p.parent_cancel.is_cancelled() {
                                Err(V2Error::TransferCancelled)
                            } else {
                                Ok(())
                            };
                        }
                        stream_err = Some(V2Error::TransferError(e.to_string()));
                        break;
                    }
                }
            }

            let target_end = validated_cr.end.min(fetch_end);
            if p.chunk_rec.start_byte + p.chunk_rec.written_bytes > target_end {
                p.chunk_rec.is_complete = true;
                p.scheduler
                    .update_progress(p.chunk_rec.chunk_index, p.chunk_rec.written_bytes, true)
                    .await;
                return Ok(());
            }

            let err = stream_err.unwrap_or_else(|| {
                V2Error::TransferError("HTTP 206 stream ended before expected range end".to_string())
            });
            if bytes_in_attempt > 0 && progress_reconnects < MAX_PROGRESS_RECONNECTS {
                progress_reconnects += 1;
                retries = 0;
                continue;
            }
            if retries < MAX_WORKER_RETRIES {
                retries += 1;
                let backoff = compute_backoff(retries, 300, 3000, None);
                interruptible_sleep(backoff, &p.worker_cancel).await?;
                continue;
            }
            return Err(err);
        } else if status == reqwest::StatusCode::OK {
            {
                let val = p.validators_slot.lock().unwrap();
                val.validate_response(resp.headers())?;
            }
            if p.chunk_rec.chunk_index > 0 && !p.is_resuming && p.chunk_rec.written_bytes == 0 {
                // Fresh transfer where server ignored Range: let chunk 0 handle single-stream fallback.
                return Ok(());
            }
            if fetch_start > 0 {
                return Err(RangeValidator::evaluate_200_fallback(
                    fetch_start,
                    fetch_end,
                    p.total_bytes,
                    resp.headers(),
                )
                .unwrap_err());
            }

            if p.multi_chunk_start {
                p.fallback_cancel.cancel();
            }
            p.chunk_rec.written_bytes = 0;
            p.in_flight_bytes.store(0, Ordering::SeqCst);
            p.scheduler.handle_200_full_stream(0, false).await;
            let _ = p.writer.truncate_to(p.total_bytes.unwrap_or(0));

            let mut stream = resp.bytes_stream();
            loop {
                let item = tokio::select! {
                    _ = p.worker_cancel.cancelled() => {
                        return if p.parent_cancel.is_cancelled() {
                            Err(V2Error::TransferCancelled)
                        } else {
                            Ok(())
                        };
                    }
                    next = stream.next() => next,
                };
                let Some(next_res) = item else {
                    break;
                };
                match next_res {
                    Ok(data) => {
                        if !data.is_empty() {
                            let offset = p.chunk_rec.written_bytes;
                            p.writer.write_at(offset, &data)?;
                            let len = data.len() as u64;
                            p.chunk_rec.written_bytes += len;
                            p.in_flight_bytes.fetch_add(len, Ordering::Relaxed);
                            p.scheduler
                                .handle_200_full_stream(p.chunk_rec.written_bytes, false)
                                .await;
                        }
                    }
                    Err(e) => {
                        if p.worker_cancel.is_cancelled() {
                            return if p.parent_cancel.is_cancelled() {
                                Err(V2Error::TransferCancelled)
                            } else {
                                Ok(())
                            };
                        }
                        return Err(V2Error::TransferError(e.to_string()));
                    }
                }
            }

            if let Some(expected) = p.total_bytes {
                if p.chunk_rec.written_bytes != expected {
                    return Err(V2Error::TransferError(format!(
                        "Full stream ended early: expected {} bytes, wrote {}",
                        expected, p.chunk_rec.written_bytes
                    )));
                }
            } else {
                p.writer.truncate_to(p.chunk_rec.written_bytes)?;
            }

            p.chunk_rec.is_complete = true;
            p.scheduler
                .handle_200_full_stream(p.chunk_rec.written_bytes, true)
                .await;
            return Ok(());
        } else if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            match RangeValidator::evaluate_416_response(fetch_start, p.total_bytes, resp.headers()) {
                Range416Resolution::AlreadyComplete { .. }
                    if p.chunk_rec.end_byte < (i64::MAX as u64)
                        && fetch_start > p.chunk_rec.end_byte =>
                {
                    p.chunk_rec.is_complete = true;
                    p.scheduler
                        .update_progress(p.chunk_rec.chunk_index, p.chunk_rec.written_bytes, true)
                        .await;
                    return Ok(());
                }
                _ => {
                    return Err(V2Error::InvalidRange(
                        "Server returned HTTP 416 Range Not Satisfiable".to_string(),
                    ));
                }
            }
        } else {
            let code = status.as_u16();
            let class = classify_http_status(code, Some(resp.headers()));
            if let super::retry::ErrorClassification::Transient { suggested_delay } = class {
                if retries < MAX_WORKER_RETRIES {
                    retries += 1;
                    let backoff = compute_backoff(retries, 300, 3000, suggested_delay);
                    interruptible_sleep(backoff, &p.worker_cancel).await?;
                    continue;
                }
            }
            return Err(V2Error::TransferError(format!("Server returned HTTP {}", status)));
        }
    }
}

/// Top-level coordinator for Download System V2 transfers.
pub struct TransferCoordinator {
    client: Client,
    db: Arc<Database>,
    #[allow(dead_code)]
    security_policy: UrlSecurityPolicy,
    #[allow(dead_code)]
    limiter: CompositeBandwidthLimiter,
}

impl TransferCoordinator {
    pub fn new(
        client: Client,
        db: Arc<Database>,
        security_policy: UrlSecurityPolicy,
        limiter: CompositeBandwidthLimiter,
    ) -> Self {
        Self {
            client,
            db,
            security_policy,
            limiter,
        }
    }

    /// Evaluates whether a `TaskPlan` can be executed by the V2 Transfer & Processing Engine.
    /// Direct HTTP, HLS/DASH segmented, and FFmpeg media processing plans are fully executable.
    pub fn can_execute_plan(&self, plan: &TaskPlan) -> Result<(), V2Error> {
        match plan.transfer_strategy() {
            TransferStrategy::HttpMultiChunk
            | TransferStrategy::HttpSingleStream
            | TransferStrategy::HlsSegmented
            | TransferStrategy::DashSegmented
            | TransferStrategy::YtDlpManaged => Ok(()),
            other => Err(V2Error::UnsupportedResource(format!(
                "Transfer strategy {:?} requires future engine processing (Gate 38.7)",
                other
            ))),
        }
    }

    /// Executes a Direct HTTP transfer according to the validated `TaskPlan`,
    /// persisting checkpoints in SQLite (`downloads` / `download_chunks`).
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_direct_transfer<P: AsRef<Path>, F>(
        &self,
        session: &Arc<TransferSession>,
        url: &str,
        part_path: P,
        target_path: P,
        total_bytes: Option<u64>,
        max_connections: usize,
        collision_policy: CollisionPolicy,
        on_progress: F,
    ) -> Result<PathBuf, V2Error>
    where
        F: FnMut(u64, Option<u64>) + Send + 'static,
    {
        let target = CheckpointTarget::Database {
            db: Arc::clone(&self.db),
            task_id: session.task_id().to_string(),
        };
        self.execute_direct_transfer_inner(
            session,
            url,
            part_path.as_ref(),
            target_path.as_ref(),
            total_bytes,
            max_connections,
            collision_policy,
            target,
            on_progress,
        )
        .await
    }

    /// Executes a Direct HTTP sub-stream transfer backed by an isolated sidecar checkpoint file,
    /// preventing dual-stream video/audio raw staging parts from colliding in `download_chunks`.
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_direct_transfer_with_sidecar<P1: AsRef<Path>, P2: AsRef<Path>, F>(
        &self,
        session: &Arc<TransferSession>,
        url: &str,
        part_path: P1,
        target_path: P1,
        sidecar_cp_path: P2,
        total_bytes: Option<u64>,
        max_connections: usize,
        collision_policy: CollisionPolicy,
        on_progress: F,
    ) -> Result<PathBuf, V2Error>
    where
        F: FnMut(u64, Option<u64>) + Send + 'static,
    {
        let target = CheckpointTarget::Sidecar {
            cp_path: sidecar_cp_path.as_ref().to_path_buf(),
            task_id: session.task_id().to_string(),
        };
        self.execute_direct_transfer_inner(
            session,
            url,
            part_path.as_ref(),
            target_path.as_ref(),
            total_bytes,
            max_connections,
            collision_policy,
            target,
            on_progress,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_direct_transfer_inner<F>(
        &self,
        session: &Arc<TransferSession>,
        url: &str,
        part_path: &Path,
        target_path: &Path,
        total_bytes: Option<u64>,
        max_connections: usize,
        collision_policy: CollisionPolicy,
        checkpoint_target: CheckpointTarget,
        mut on_progress: F,
    ) -> Result<PathBuf, V2Error>
    where
        F: FnMut(u64, Option<u64>) + Send + 'static,
    {
        let current_run = session.active_run_id();
        let cancel_token = session.current_cancel_token().await;

        if cancel_token.is_cancelled() {
            return Err(V2Error::TransferCancelled);
        }

        // 1. Reconcile any existing durable checkpoint BEFORE touching part_path length.
        let (resumed_chunks, mut expected_validators, is_resuming) = match &checkpoint_target {
            CheckpointTarget::Database { db, task_id } => {
                if let Some(cp) = TransferCheckpoint::load_and_reconcile(db, task_id, part_path)? {
                    if cp.can_resume_chunks(total_bytes, part_path) {
                        (Some(cp.chunks), cp.validators, true)
                    } else {
                        (None, cp.validators, false)
                    }
                } else {
                    (None, EntityValidators::default(), false)
                }
            }
            CheckpointTarget::Sidecar { cp_path, .. } => {
                if let Some(cp) = SidecarChunkCheckpoint::load_and_reconcile(cp_path, part_path)? {
                    let valid = !cp.chunks.is_empty()
                        && cp.total_bytes == total_bytes
                        && total_bytes.is_some()
                        && ChunkScheduler::validate_chunk_invariants(&cp.chunks, total_bytes).is_ok();
                    if valid {
                        (Some(cp.chunks), cp.validators, true)
                    } else {
                        (None, cp.validators, false)
                    }
                } else {
                    (None, EntityValidators::default(), false)
                }
            }
        };

        // 2. Enter DOWNLOADING stage
        session.transition_to(TaskStage::Downloading).await;

        // 3. Open durable file writer (reset unverified stale file when starting fresh)
        let had_stale_part = !is_resuming && part_path.is_file();
        let writer = DurableFileWriter::open_or_create(part_path, target_path, total_bytes)?;
        if had_stale_part {
            writer.truncate_to(total_bytes.unwrap_or(0))?;
        }

        // 4. Initialize chunk scheduler from verified checkpoint or fresh split
        let is_range_supported = total_bytes.is_some();
        let adaptive_config = AdaptiveConnectionConfig {
            user_max_connections: max_connections,
            ..Default::default()
        };
        let controller = Arc::new(AdaptiveConnectionController::new(
            adaptive_config,
            is_range_supported,
            total_bytes,
        ));
        let target_concurrency = controller.target_connections();

        let chunk_scheduler = match resumed_chunks {
            Some(chunks) => Arc::new(ChunkScheduler::from_existing(
                session.task_id(),
                total_bytes,
                chunks,
            )?),
            None => Arc::new(ChunkScheduler::new(
                session.task_id(),
                total_bytes,
                target_concurrency,
            )),
        };

        let initial_chunks = chunk_scheduler.snapshot_chunks().await;
        let initial_committed: u64 = initial_chunks.iter().map(|c| c.written_bytes).sum();
        if expected_validators.total_bytes.is_none() {
            expected_validators.total_bytes = total_bytes;
        }

        // Persist reconciled baseline so DB & partial file stay strictly aligned from step 0.
        match &checkpoint_target {
            CheckpointTarget::Database { db, task_id } => {
                TransferCheckpoint::persist_checkpoint(
                    db,
                    task_id,
                    &initial_chunks,
                    initial_committed,
                    current_run,
                )?;
            }
            CheckpointTarget::Sidecar { cp_path, task_id } => {
                SidecarChunkCheckpoint {
                    task_id: task_id.clone(),
                    total_bytes,
                    downloaded_bytes: initial_committed,
                    chunks: initial_chunks.clone(),
                    validators: expected_validators.clone(),
                }
                .save_atomic(cp_path)?;
            }
        }
        on_progress(initial_committed, total_bytes);

        let (job_referer, job_user_agent) =
            if let Ok(Some(j)) = self.db.get_job(session.task_id()) {
                (j.referer, j.user_agent)
            } else {
                (None, None)
            };

        // 5. Spawn concurrent workers for incomplete chunks only
        let worker_cancel = cancel_token.child_token();
        let fallback_cancel = worker_cancel.child_token();
        let validators_slot = Arc::new(Mutex::new(expected_validators));
        let in_flight_atomic = Arc::new(AtomicU64::new(initial_committed));
        let multi_chunk_start = initial_chunks.len() > 1;
        let mut join_set: JoinSet<Result<(), V2Error>> = JoinSet::new();

        for chunk in initial_chunks {
            if chunk.is_complete {
                continue;
            }
            if chunk.end_byte < (i64::MAX as u64)
                && chunk.start_byte.saturating_add(chunk.written_bytes) > chunk.end_byte
            {
                chunk_scheduler
                    .update_progress(chunk.chunk_index, chunk.written_bytes, true)
                    .await;
                continue;
            }
            if cancel_token.is_cancelled() {
                worker_cancel.cancel();
                while join_set.join_next().await.is_some() {}
                let val = validators_slot.lock().unwrap().clone();
                let _ = persist_durable_checkpoint(
                    &checkpoint_target,
                    &writer,
                    &chunk_scheduler,
                    part_path,
                    total_bytes,
                    &val,
                    current_run,
                )
                .await;
                return Err(V2Error::TransferCancelled);
            }

            let guard = session.enter_worker(current_run)?;
            let params = ChunkWorkerParams {
                client: self.client.clone(),
                url: url.to_string(),
                writer: writer.clone(),
                scheduler: Arc::clone(&chunk_scheduler),
                worker_cancel: if chunk.chunk_index == 0 {
                    worker_cancel.child_token()
                } else {
                    fallback_cancel.child_token()
                },
                parent_cancel: cancel_token.clone(),
                fallback_cancel: fallback_cancel.clone(),
                in_flight_bytes: Arc::clone(&in_flight_atomic),
                validators_slot: Arc::clone(&validators_slot),
                checkpoint_target: checkpoint_target.clone(),
                total_bytes,
                referer: job_referer.clone(),
                user_agent: job_user_agent.clone(),
                chunk_rec: chunk,
                multi_chunk_start,
                is_resuming,
            };

            join_set.spawn(async move {
                let _guard = guard;
                download_chunk_worker(params).await
            });
        }

        // 6. Supervise workers with live progress emission & bounded durable checkpoints
        let mut last_cp_bytes = initial_committed;
        let mut last_cp_at = Instant::now();
        let mut first_error: Option<V2Error> = None;
        let mut ticker = tokio::time::interval(PROGRESS_TICK_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        while !join_set.is_empty() {
            tokio::select! {
                _ = cancel_token.cancelled() => {
                    worker_cancel.cancel();
                    break;
                }
                maybe_res = join_set.join_next() => {
                    match maybe_res {
                        Some(Ok(Ok(()))) => {
                            let cur = in_flight_atomic.load(Ordering::Relaxed);
                            on_progress(cur, total_bytes);
                            if cur > last_cp_bytes && !cancel_token.is_cancelled() {
                                let val = validators_slot.lock().unwrap().clone();
                                if let Ok(committed) = persist_durable_checkpoint(
                                    &checkpoint_target,
                                    &writer,
                                    &chunk_scheduler,
                                    part_path,
                                    total_bytes,
                                    &val,
                                    current_run,
                                ).await {
                                    last_cp_bytes = committed;
                                    last_cp_at = Instant::now();
                                }
                            }
                        }
                        Some(Ok(Err(V2Error::TransferCancelled))) => {
                            worker_cancel.cancel();
                            if !cancel_token.is_cancelled() && first_error.is_none() {
                                first_error = Some(V2Error::TransferCancelled);
                            }
                            break;
                        }
                        Some(Ok(Err(e))) => {
                            if first_error.is_none() {
                                first_error = Some(e);
                            }
                            worker_cancel.cancel();
                            break;
                        }
                        Some(Err(join_err)) => {
                            if first_error.is_none() {
                                first_error = Some(V2Error::TransferError(format!("Worker panicked: {}", join_err)));
                            }
                            worker_cancel.cancel();
                            break;
                        }
                        None => break,
                    }
                }
                _ = ticker.tick() => {
                    let cur = in_flight_atomic.load(Ordering::Relaxed);
                    on_progress(cur, total_bytes);
                    let delta = cur.saturating_sub(last_cp_bytes);
                    if delta > 0
                        && (delta >= PERIODIC_CHECKPOINT_BYTES || last_cp_at.elapsed() >= PERIODIC_CHECKPOINT_INTERVAL)
                        && !cancel_token.is_cancelled()
                    {
                        let val = validators_slot.lock().unwrap().clone();
                        if let Ok(committed) = persist_durable_checkpoint(
                            &checkpoint_target,
                            &writer,
                            &chunk_scheduler,
                            part_path,
                            total_bytes,
                            &val,
                            current_run,
                        ).await {
                            last_cp_bytes = committed;
                            last_cp_at = Instant::now();
                        }
                    }
                }
            }
        }

        // 7. Quiesce EVERY remaining worker before touching writer/checkpoint state
        while let Some(res) = join_set.join_next().await {
            if first_error.is_none() {
                if let Ok(Err(e)) = res {
                    if !matches!(e, V2Error::TransferCancelled) {
                        first_error = Some(e);
                    }
                }
            }
        }

        if cancel_token.is_cancelled() || matches!(first_error, Some(V2Error::TransferCancelled)) {
            let val = validators_slot.lock().unwrap().clone();
            let committed = persist_durable_checkpoint(
                &checkpoint_target,
                &writer,
                &chunk_scheduler,
                part_path,
                total_bytes,
                &val,
                current_run,
            )
            .await?;
            on_progress(committed, total_bytes);
            return Err(V2Error::TransferCancelled);
        }

        if let Some(err) = first_error {
            // Do not mark invalid/mismatched data as resumable when resource representation changed.
            if !matches!(
                err,
                V2Error::ResourceChanged { .. }
                    | V2Error::InvalidRange(_)
                    | V2Error::ProgressInvariant(_)
            ) {
                let val = validators_slot.lock().unwrap().clone();
                let _ = persist_durable_checkpoint(
                    &checkpoint_target,
                    &writer,
                    &chunk_scheduler,
                    part_path,
                    total_bytes,
                    &val,
                    current_run,
                )
                .await;
            }
            session.transition_to(TaskStage::Failed).await;
            return Err(err);
        }

        // 8. Transition to VERIFYING stage
        session.transition_to(TaskStage::Verifying).await;
        let final_chunks = chunk_scheduler.snapshot_chunks().await;
        ChunkScheduler::validate_chunk_invariants(&final_chunks, total_bytes)?;

        // 9. Transition to FINALIZING stage & atomic Windows publication
        session.transition_to(TaskStage::Finalizing).await;
        let published_dest = writer.publish_atomic(collision_policy)?;

        // 10. Transition to COMPLETED & persist final total
        session.transition_to(TaskStage::Completed).await;
        let total_committed = chunk_scheduler.total_committed_bytes().await;
        match &checkpoint_target {
            CheckpointTarget::Database { db, task_id } => {
                TransferCheckpoint::persist_checkpoint(
                    db,
                    task_id,
                    &final_chunks,
                    total_committed,
                    current_run,
                )?;
            }
            CheckpointTarget::Sidecar { cp_path, .. } => {
                let _ = fs::remove_file(cp_path);
            }
        }

        on_progress(total_committed, total_bytes);

        Ok(published_dest)
    }
}
