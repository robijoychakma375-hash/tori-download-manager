//! Top-level V2 Transfer Coordinator (Gate 38.5 Phases 15 & 16).
//!
//! Orchestrates direct HTTP, HLS VOD, and DASH static transfers, enforcing
//! the 14-stage task state machine, generation fencing with `RunId`, atomic Windows
//! final publication, and honest capability gating for media requiring Gate 38.6 muxing.

use reqwest::Client;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::db::Database;
use crate::v2::capabilities::{CollisionPolicy, TransferStrategy};
use crate::v2::error::V2Error;
use crate::v2::plan::TaskPlan;
use crate::v2::security::UrlSecurityPolicy;
use crate::v2::state::TaskStage;
use crate::v2::transfer::adaptive::{AdaptiveConnectionConfig, AdaptiveConnectionController};
use crate::v2::transfer::checkpoint::TransferCheckpoint;
use crate::v2::transfer::chunk::ChunkScheduler;
use crate::v2::transfer::limiter::CompositeBandwidthLimiter;
use crate::v2::transfer::range::RangeValidator;
use crate::v2::transfer::session::TransferSession;
use crate::v2::transfer::writer::DurableFileWriter;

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

    /// Executes a Direct HTTP transfer according to the validated `TaskPlan`.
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
        mut on_progress: F,
    ) -> Result<PathBuf, V2Error>
    where
        F: FnMut(u64, Option<u64>) + Send + 'static,
    {
        let part_path = part_path.as_ref();
        let target_path = target_path.as_ref();
        let current_run = session.active_run_id();
        let cancel_token = session.current_cancel_token().await;

        // 1. Enter DOWNLOADING stage
        session.transition_to(TaskStage::Downloading).await;

        // 2. Open durable file writer
        let writer = DurableFileWriter::open_or_create(part_path, target_path, total_bytes)?;

        // 3. Initialize chunk scheduler
        let chunk_scheduler = Arc::new(ChunkScheduler::new(
            session.task_id(),
            total_bytes,
            max_connections,
        ));

        // 4. Initialize adaptive connection controller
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

        // Initial checkpoint save
        let initial_chunks = chunk_scheduler.snapshot_chunks().await;
        TransferCheckpoint::persist_checkpoint(
            &self.db,
            session.task_id(),
            &initial_chunks,
            0,
            current_run,
        )?;

        // 5. Worker execution loop
        let initial_concurrency = controller.target_connections();
        let mut worker_handles = Vec::with_capacity(initial_concurrency);

        let (job_referer, job_user_agent) = if let Ok(Some(j)) = self.db.get_job(session.task_id())
        {
            (j.referer, j.user_agent)
        } else {
            (None, None)
        };

        for chunk in initial_chunks {
            if cancel_token.is_cancelled() {
                return Err(V2Error::TransferCancelled);
            }

            let guard = match session.enter_worker(current_run) {
                Ok(g) => g,
                Err(e) => return Err(e),
            };

            let client = self.client.clone();
            let url_c = url.to_string();
            let writer_c = writer.clone();
            let scheduler_c = Arc::clone(&chunk_scheduler);
            let cancel_c = cancel_token.clone();
            let referer_c = job_referer.clone();
            let user_agent_c = job_user_agent.clone();
            let mut chunk_rec = chunk;

            let handle = tokio::spawn(async move {
                let _guard = guard; // Drops on worker exit, decrementing session count
                if cancel_c.is_cancelled() {
                    return Err(V2Error::TransferCancelled);
                }

                let fetch_start = chunk_rec.start_byte + chunk_rec.written_bytes;
                let fetch_end = chunk_rec.end_byte;

                let mut req = client.get(&url_c);
                if let Some(ref r) = referer_c {
                    req = req.header(reqwest::header::REFERER, r);
                }
                if let Some(ref ua) = user_agent_c {
                    req = req.header(reqwest::header::USER_AGENT, ua);
                }
                req = RangeValidator::apply_range_headers(req, fetch_start, fetch_end);

                let resp = req
                    .send()
                    .await
                    .map_err(|e| V2Error::TransferError(e.to_string()))?;

                let status = resp.status();
                if status == reqwest::StatusCode::PARTIAL_CONTENT {
                    let mut stream = resp.bytes_stream();
                    use futures_util::StreamExt;

                    while let Some(item) = stream.next().await {
                        if cancel_c.is_cancelled() {
                            return Err(V2Error::TransferCancelled);
                        }

                        let data = item.map_err(|e| V2Error::TransferError(e.to_string()))?;
                        let offset = chunk_rec.start_byte + chunk_rec.written_bytes;
                        writer_c.write_at(offset, &data)?;
                        chunk_rec.written_bytes += data.len() as u64;

                        scheduler_c
                            .update_progress(chunk_rec.chunk_index, chunk_rec.written_bytes, false)
                            .await;
                    }

                    scheduler_c
                        .update_progress(chunk_rec.chunk_index, chunk_rec.written_bytes, true)
                        .await;
                    Ok::<(), V2Error>(())
                } else if status == reqwest::StatusCode::OK {
                    // Server returned 200 OK: Range header was ignored and full entity stream was sent.
                    if chunk_rec.start_byte > 0 {
                        // Secondary worker received byte 0: do not write to prevent byte-offset corruption!
                        // Chunk 0 worker consumes the full stream.
                        return Ok(());
                    }

                    let mut stream = resp.bytes_stream();
                    use futures_util::StreamExt;

                    while let Some(item) = stream.next().await {
                        if cancel_c.is_cancelled() {
                            return Err(V2Error::TransferCancelled);
                        }

                        let data = item.map_err(|e| V2Error::TransferError(e.to_string()))?;
                        let offset = chunk_rec.written_bytes;
                        writer_c.write_at(offset, &data)?;
                        chunk_rec.written_bytes += data.len() as u64;

                        scheduler_c
                            .handle_200_full_stream(chunk_rec.written_bytes, false)
                            .await;
                    }

                    scheduler_c
                        .handle_200_full_stream(chunk_rec.written_bytes, true)
                        .await;
                    Ok::<(), V2Error>(())
                } else {
                    Err(V2Error::TransferError(format!(
                        "Server returned HTTP {}",
                        status
                    )))
                }
            });

            worker_handles.push(handle);
        }

        // Await worker completions
        for h in worker_handles {
            match h.await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    session.transition_to(TaskStage::Failed).await;
                    return Err(e);
                }
                Err(join_err) => {
                    session.transition_to(TaskStage::Failed).await;
                    return Err(V2Error::TransferError(format!(
                        "Worker panicked: {}",
                        join_err
                    )));
                }
            }
        }

        if cancel_token.is_cancelled() {
            session.transition_to(TaskStage::Canceled).await;
            return Err(V2Error::TransferCancelled);
        }

        // 6. Transition to VERIFYING stage
        session.transition_to(TaskStage::Verifying).await;
        let final_chunks = chunk_scheduler.snapshot_chunks().await;
        ChunkScheduler::validate_chunk_invariants(&final_chunks, total_bytes)?;

        // 7. Transition to FINALIZING stage
        session.transition_to(TaskStage::Finalizing).await;
        let published_dest = writer.publish_atomic(collision_policy)?;

        // 8. Transition to COMPLETED
        session.transition_to(TaskStage::Completed).await;
        let total_committed = chunk_scheduler.total_committed_bytes().await;
        TransferCheckpoint::persist_checkpoint(
            &self.db,
            session.task_id(),
            &final_chunks,
            total_committed,
            current_run,
        )?;

        on_progress(total_committed, total_bytes);

        Ok(published_dest)
    }
}
