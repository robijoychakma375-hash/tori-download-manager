//! HLS Segmented Transfer Coordinator (Gate 38.5 Phase 13).
//!
//! Provides HLS VOD playlist resolution, selected variant preservation,
//! ordered segment fetching with bounded concurrency, SSRF validation for every segment,
//! DRM rejection, per-segment checkpoints, and safe live classification.

use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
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
                        match &key.method {
                            HlsKeyMethod::Unsupported(scheme) => {
                                return Err(V2Error::UnsupportedResource(format!(
                                    "Unsupported DRM encryption scheme in HLS: {}",
                                    scheme
                                )));
                            }
                            _ => {}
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
        mut on_progress: F,
    ) -> Result<u64, V2Error>
    where
        F: FnMut(u64, usize, usize) + Send + 'static,
    {
        let sem = Arc::new(Semaphore::new(self.max_concurrency));
        let total_downloaded = Arc::new(AtomicU64::new(0));
        let completed_count = Arc::new(AtomicUsize::new(0));

        let completed_indices: Vec<usize> = {
            let cp = checkpoint.lock().await;
            cp.completed_segments.clone()
        };

        // Open or create output file
        if let Some(parent) = output_part_path.parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }

        let out_file = Arc::new(Mutex::new(
            tokio::fs::OpenOptions::new()
                .create(true)
                .read(true)
                .write(true)
                .open(output_part_path)
                .await
                .map_err(|e| V2Error::InvalidDestinationPath(e.to_string()))?,
        ));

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

            // Validate segment URL against SSRF policy
            validate_url_with_policy(&absolute_seg_url, self.security_policy).await?;

            let _permit = sem
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| V2Error::TransferCancelled)?;

            let client = self.client.clone();
            let seg_url = absolute_seg_url.clone();
            let mut retries = 0u32;
            let max_retries = 3u32;

            let bytes = loop {
                if cancel_token.is_cancelled() {
                    return Err(V2Error::TransferCancelled);
                }

                let req = client.get(&seg_url);
                match req.send().await {
                    Ok(resp) if resp.status().is_success() => {
                        let data = resp.bytes().await.map_err(|e| {
                            V2Error::TransferError(format!("Failed to read segment body: {}", e))
                        })?;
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
                use tokio::io::AsyncWriteExt;
                let mut guard = out_file.lock().await;
                guard.write_all(&bytes).await.map_err(|e| {
                    V2Error::TransferError(format!("Failed to write segment: {}", e))
                })?;
                guard.flush().await.map_err(|e| {
                    V2Error::TransferError(format!("Failed to flush segment: {}", e))
                })?;
            }

            let new_tot = total_downloaded.fetch_add(seg_len, Ordering::SeqCst) + seg_len;
            let current_comp = completed_count.fetch_add(1, Ordering::SeqCst) + 1;

            {
                let mut cp = checkpoint.lock().await;
                cp.completed_segments.push(seg.index);
                cp.total_downloaded_bytes = new_tot;
            }

            on_progress(new_tot, current_comp, segments.len());
        }

        Ok(total_downloaded.load(Ordering::SeqCst))
    }
}
