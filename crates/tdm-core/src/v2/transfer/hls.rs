//! HLS Segmented Transfer Coordinator (Gate 38.5 Phase 13).
//!
//! Provides HLS VOD playlist resolution, selected variant preservation,
//! ordered segment fetching with bounded concurrency, SSRF validation for every segment,
//! DRM rejection, per-segment checkpoints, and safe live classification.

use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::io::SeekFrom;
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use tokio::sync::{Mutex, Semaphore};
use tokio_util::sync::CancellationToken;

use crate::hls::parser::{parse_playlist, resolve_url, HlsKeyMethod, HlsSegment, ParsedPlaylist};
use crate::v2::error::V2Error;
use crate::v2::security::{validate_url_with_policy, UrlSecurityPolicy};
use crate::v2::transfer::retry::{classify_http_status, compute_backoff, interruptible_sleep};

/// Maximum bounded concurrent segment fetches for an HLS stream.
pub const MAX_HLS_CONCURRENT_SEGMENTS: usize = 4;

/// Download progress and checkpoint for an HLS segmented transfer.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HlsCheckpoint {
    pub playlist_url: String,
    pub total_segments: usize,
    pub completed_segments: Vec<usize>,
    pub total_downloaded_bytes: u64,
}

impl HlsCheckpoint {
    pub fn load_and_reconcile(cp_path: &Path, part_path: &Path) -> Self {
        if !cp_path.is_file() || !part_path.is_file() {
            return Self::default();
        }
        let Ok(raw) = std::fs::read(cp_path) else {
            return Self::default();
        };
        let Ok(cp) = serde_json::from_slice::<Self>(&raw) else {
            return Self::default();
        };
        let phys_len = std::fs::metadata(part_path).map(|m| m.len()).unwrap_or(0);
        if phys_len < cp.total_downloaded_bytes {
            return Self::default();
        }
        cp
    }

    pub fn save_atomic(&self, cp_path: &Path) -> Result<(), V2Error> {
        if let Some(parent) = cp_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let tmp = cp_path.with_extension("hls.cp.tmp");
        let bytes = serde_json::to_vec(self)
            .map_err(|e| V2Error::DatabasePersistence(e.to_string()))?;
        std::fs::write(&tmp, bytes).map_err(|e| V2Error::DatabasePersistence(e.to_string()))?;
        std::fs::rename(&tmp, cp_path).map_err(|e| V2Error::DatabasePersistence(e.to_string()))?;
        Ok(())
    }
}

/// HLS segmented transfer coordinator.
pub struct HlsTransferCoordinator {
    client: Client,
    security_policy: UrlSecurityPolicy,
    pub max_concurrency: usize,
}

impl HlsTransferCoordinator {
    pub fn new(client: Client, security_policy: UrlSecurityPolicy, max_concurrency: usize) -> Self {
        Self {
            client,
            security_policy,
            max_concurrency: max_concurrency.clamp(1, MAX_HLS_CONCURRENT_SEGMENTS),
        }
    }

    /// Fetches and parses an HLS manifest, resolving variants and media segments.
    pub async fn resolve_vod_segments(
        &self,
        manifest_url: &str,
        selected_variant_uri: Option<&str>,
    ) -> Result<(String, Vec<HlsSegment>, bool), V2Error> {
        // Validate URL against SSRF policy
        validate_url_with_policy(manifest_url, self.security_policy).await?;

        let resp =
            self.client.get(manifest_url).send().await.map_err(|e| {
                V2Error::TransferError(format!("Failed to fetch HLS manifest: {}", e))
            })?;

        let status = resp.status();
        if !status.is_success() {
            return Err(V2Error::TransferError(format!(
                "HLS manifest request failed with HTTP {}",
                status
            )));
        }

        let body = resp
            .text()
            .await
            .map_err(|e| V2Error::TransferError(format!("Failed to read HLS manifest: {}", e)))?;

        let parsed = parse_playlist(&body, manifest_url)
            .map_err(|e| V2Error::TransferError(format!("Failed to parse HLS manifest: {}", e)))?;

        match parsed {
            ParsedPlaylist::Master(master) => {
                // If master playlist, select specified variant or highest bandwidth
                let chosen_uri = if let Some(v_uri) = selected_variant_uri {
                    v_uri.to_string()
                } else {
                    let best = master
                        .variants
                        .iter()
                        .max_by_key(|v| v.bandwidth)
                        .ok_or_else(|| {
                            V2Error::UnsupportedResource(
                                "Master playlist has no variants".to_string(),
                            )
                        })?;
                    best.uri.clone()
                };

                let resolved_media_url = resolve_url(manifest_url, &chosen_uri).map_err(|e| {
                    V2Error::TransferError(format!("Failed to resolve media playlist URL: {}", e))
                })?;

                // Recursively fetch the media playlist
                Box::pin(self.resolve_vod_segments(&resolved_media_url, None)).await
            }
            ParsedPlaylist::Media(media) => {
                let is_live = !media.is_vod;
                if is_live {
                    return Err(V2Error::UnsupportedResource(
                        "Live HLS streams are not supported for byte-exact VOD download"
                            .to_string(),
                    ));
                }

                // Check for unsupported DRM encryption
                for seg in &media.segments {
                    if let Some(key) = &seg.key {
                        if let HlsKeyMethod::Unsupported(scheme) = &key.method {
                            return Err(V2Error::UnsupportedResource(format!(
                                "Unsupported DRM encryption scheme in HLS: {}",
                                scheme
                            )));
                        }
                    }
                }

                Ok((manifest_url.to_string(), media.segments, false))
            }
        }
    }

    /// Downloads segments of an HLS media playlist into a destination part file or directory.
    pub async fn download_segments<F>(
        &self,
        base_playlist_url: &str,
        segments: &[HlsSegment],
        output_part_path: &Path,
        checkpoint: &Arc<Mutex<HlsCheckpoint>>,
        cancel_token: &CancellationToken,
        on_progress: F,
    ) -> Result<u64, V2Error>
    where
        F: FnMut(u64, usize, usize) + Send + 'static,
    {
        self.download_segments_with_checkpoint(
            base_playlist_url,
            segments,
            output_part_path,
            checkpoint,
            None,
            cancel_token,
            on_progress,
        )
        .await
    }

    /// Downloads HLS segments with optional durable sidecar checkpoint persistence.
    #[allow(clippy::too_many_arguments)]
    pub async fn download_segments_with_checkpoint<F>(
        &self,
        base_playlist_url: &str,
        segments: &[HlsSegment],
        output_part_path: &Path,
        checkpoint: &Arc<Mutex<HlsCheckpoint>>,
        checkpoint_file: Option<&Path>,
        cancel_token: &CancellationToken,
        mut on_progress: F,
    ) -> Result<u64, V2Error>
    where
        F: FnMut(u64, usize, usize) + Send + 'static,
    {
        let sem = Arc::new(Semaphore::new(self.max_concurrency));

        if let Some(parent) = output_part_path.parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }

        #[allow(clippy::suspicious_open_options)]
        let mut raw_file = tokio::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(output_part_path)
            .await
            .map_err(|e| V2Error::InvalidDestinationPath(e.to_string()))?;

        let (mut completed_indices, initial_bytes) = {
            let mut cp = checkpoint.lock().await;
            let phys_len = raw_file.metadata().await.map(|m| m.len()).unwrap_or(0);
            if !cp.completed_segments.is_empty() && phys_len >= cp.total_downloaded_bytes {
                (cp.completed_segments.clone(), cp.total_downloaded_bytes)
            } else {
                cp.completed_segments.clear();
                cp.total_downloaded_bytes = 0;
                (Vec::new(), 0)
            }
        };

        raw_file
            .set_len(initial_bytes)
            .await
            .map_err(|e| V2Error::TransferError(format!("Failed preparing HLS part file: {}", e)))?;
        raw_file
            .seek(SeekFrom::Start(initial_bytes))
            .await
            .map_err(|e| V2Error::TransferError(format!("Failed seeking HLS part file: {}", e)))?;

        let out_file = Arc::new(Mutex::new(raw_file));
        let total_downloaded = Arc::new(AtomicU64::new(initial_bytes));
        let completed_count = Arc::new(AtomicUsize::new(0));

        for seg in segments {
            if cancel_token.is_cancelled() {
                return Err(V2Error::TransferCancelled);
            }

            if completed_indices.contains(&seg.index) {
                completed_count.fetch_add(1, Ordering::SeqCst);
                continue;
            }

            let absolute_seg_url = resolve_url(base_playlist_url, &seg.uri).map_err(|e| {
                V2Error::TransferError(format!("Failed to resolve segment URL: {}", e))
            })?;

            validate_url_with_policy(&absolute_seg_url, self.security_policy).await?;

            let _permit = tokio::select! {
                _ = cancel_token.cancelled() => return Err(V2Error::TransferCancelled),
                res = sem.clone().acquire_owned() => res.map_err(|_| V2Error::TransferCancelled)?,
            };

            let client = self.client.clone();
            let seg_url = absolute_seg_url.clone();
            let mut retries = 0u32;
            let max_retries = 3u32;

            let bytes = loop {
                if cancel_token.is_cancelled() {
                    return Err(V2Error::TransferCancelled);
                }

                let send_res = tokio::select! {
                    _ = cancel_token.cancelled() => return Err(V2Error::TransferCancelled),
                    res = client.get(&seg_url).send() => res,
                };
                match send_res {
                    Ok(resp) if resp.status().is_success() => {
                        let data = tokio::select! {
                            _ = cancel_token.cancelled() => return Err(V2Error::TransferCancelled),
                            res = resp.bytes() => res.map_err(|e| {
                                V2Error::TransferError(format!("Failed to read segment body: {}", e))
                            })?,
                        };
                        break data;
                    }
                    Ok(resp) => {
                        let status = resp.status().as_u16();
                        let classification = classify_http_status(status, Some(resp.headers()));
                        if classification.is_transient() && retries < max_retries {
                            retries += 1;
                            let backoff = compute_backoff(retries, 500, 5000, None);
                            interruptible_sleep(backoff, cancel_token).await?;
                            continue;
                        }
                        return Err(V2Error::TransferError(format!(
                            "Failed to fetch segment {}: HTTP {}",
                            seg.index, status
                        )));
                    }
                    Err(e) => {
                        if cancel_token.is_cancelled() {
                            return Err(V2Error::TransferCancelled);
                        }
                        if retries < max_retries {
                            retries += 1;
                            let backoff = compute_backoff(retries, 500, 5000, None);
                            interruptible_sleep(backoff, cancel_token).await?;
                            continue;
                        }
                        return Err(V2Error::TransferError(format!(
                            "Failed to fetch segment {}: {}",
                            seg.index, e
                        )));
                    }
                }
            };

            let seg_len = bytes.len() as u64;
            {
                let mut guard = out_file.lock().await;
                guard.write_all(&bytes).await.map_err(|e| {
                    V2Error::TransferError(format!("Failed to write segment: {}", e))
                })?;
                guard.flush().await.map_err(|e| {
                    V2Error::TransferError(format!("Failed to flush segment: {}", e))
                })?;
                guard.sync_data().await.map_err(|e| {
                    V2Error::TransferError(format!("Failed to sync segment: {}", e))
                })?;
            }

            let new_tot = total_downloaded.fetch_add(seg_len, Ordering::SeqCst) + seg_len;
            let current_comp = completed_count.fetch_add(1, Ordering::SeqCst) + 1;
            completed_indices.push(seg.index);

            {
                let mut cp = checkpoint.lock().await;
                cp.playlist_url = base_playlist_url.to_string();
                cp.total_segments = segments.len();
                cp.completed_segments.push(seg.index);
                cp.total_downloaded_bytes = new_tot;
                if let Some(cp_path) = checkpoint_file {
                    cp.save_atomic(cp_path)?;
                }
            }

            on_progress(new_tot, current_comp, segments.len());
        }

        if let Some(cp_path) = checkpoint_file {
            let _ = std::fs::remove_file(cp_path);
        }

        Ok(total_downloaded.load(Ordering::SeqCst))
    }
}
