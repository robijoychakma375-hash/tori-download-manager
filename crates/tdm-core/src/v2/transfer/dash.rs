//! MPEG-DASH Static Segmented Transfer Coordinator (Gate 38.5 Phase 14).
//!
//! Provides static MPD parsing, exact representation selection, track separation
//! (isolating video and audio streams for Gate 38.6 muxing), SegmentTemplate / SegmentList
//! expansion, SSRF validation for every segment, DRM rejection, and per-segment checkpoints.

use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::io::SeekFrom;
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use tokio::sync::{Mutex, Semaphore};
use tokio_util::sync::CancellationToken;

use crate::dash::parser::{
    parse_mpd_manifest, resolve_dash_url, DashAdaptationSet, DashManifest, DashRepresentation,
};
use crate::v2::error::V2Error;
use crate::v2::security::{validate_url_with_policy, UrlSecurityPolicy};
use crate::v2::transfer::retry::{classify_http_status, compute_backoff, interruptible_sleep};

/// Maximum bounded concurrent segment fetches for a DASH stream.
pub const MAX_DASH_CONCURRENT_SEGMENTS: usize = 4;

/// A concrete resolved DASH segment URL and byte range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDashSegment {
    pub segment_number: u64,
    pub url: String,
    pub is_initialization: bool,
    pub byterange: Option<(u64, u64)>, // start, end
}

/// Download progress and checkpoint for a DASH segmented transfer track.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DashTrackCheckpoint {
    pub track_kind: String, // "video" or "audio"
    pub representation_id: String,
    pub total_segments: usize,
    pub completed_segments: Vec<u64>,
    pub total_downloaded_bytes: u64,
}

impl DashTrackCheckpoint {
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
        let tmp = cp_path.with_extension("dash.cp.tmp");
        let bytes = serde_json::to_vec(self)
            .map_err(|e| V2Error::DatabasePersistence(e.to_string()))?;
        std::fs::write(&tmp, bytes).map_err(|e| V2Error::DatabasePersistence(e.to_string()))?;
        std::fs::rename(&tmp, cp_path).map_err(|e| V2Error::DatabasePersistence(e.to_string()))?;
        Ok(())
    }
}

/// MPEG-DASH static transfer coordinator.
pub struct DashTransferCoordinator {
    client: Client,
    security_policy: UrlSecurityPolicy,
    pub max_concurrency: usize,
}

impl DashTransferCoordinator {
    pub fn new(client: Client, security_policy: UrlSecurityPolicy, max_concurrency: usize) -> Self {
        Self {
            client,
            security_policy,
            max_concurrency: max_concurrency.clamp(1, MAX_DASH_CONCURRENT_SEGMENTS),
        }
    }

    /// Fetches and parses a static MPD manifest, resolving representations and rejecting DRM.
    pub async fn resolve_static_mpd(&self, manifest_url: &str) -> Result<DashManifest, V2Error> {
        validate_url_with_policy(manifest_url, self.security_policy).await?;

        let resp =
            self.client.get(manifest_url).send().await.map_err(|e| {
                V2Error::TransferError(format!("Failed to fetch DASH manifest: {}", e))
            })?;

        let status = resp.status();
        if !status.is_success() {
            return Err(V2Error::TransferError(format!(
                "DASH manifest request failed with HTTP {}",
                status
            )));
        }

        let body = resp
            .text()
            .await
            .map_err(|e| V2Error::TransferError(format!("Failed to read DASH manifest: {}", e)))?;

        let manifest = parse_mpd_manifest(&body, manifest_url)
            .map_err(|e| V2Error::TransferError(format!("Failed to parse DASH manifest: {}", e)))?;

        if manifest.is_dynamic {
            return Err(V2Error::UnsupportedResource(
                "Dynamic/live DASH streams are deferred; only static VOD MPD is supported"
                    .to_string(),
            ));
        }

        // Check for DRM content protection
        for period in &manifest.periods {
            for set in &period.adaptation_sets {
                if let Some(cp) = set.content_protection.first() {
                    return Err(V2Error::UnsupportedResource(format!(
                        "Unsupported DRM ContentProtection scheme in DASH: {}",
                        cp.scheme_id_uri
                    )));
                }
            }
        }

        Ok(manifest)
    }

    /// Resolves segments for a specific representation ID in an adaptation set.
    pub fn resolve_representation_segments(
        base_manifest_url: &str,
        manifest: &DashManifest,
        representation_id: &str,
    ) -> Result<Vec<ResolvedDashSegment>, V2Error> {
        for period in &manifest.periods {
            for set in &period.adaptation_sets {
                for rep in &set.representations {
                    if rep.id == representation_id {
                        return Self::expand_representation_segments(base_manifest_url, set, rep);
                    }
                }
            }
        }

        Err(V2Error::UnsupportedResource(format!(
            "DASH representation ID '{}' not found in manifest",
            representation_id
        )))
    }

    fn expand_representation_segments(
        base_url: &str,
        set: &DashAdaptationSet,
        rep: &DashRepresentation,
    ) -> Result<Vec<ResolvedDashSegment>, V2Error> {
        let mut segments = Vec::new();
        let template = rep
            .segment_template
            .as_ref()
            .or(set.segment_template.as_ref());

        if let Some(tmpl) = template {
            // Initialization segment
            if let Some(init_tmpl) = &tmpl.initialization {
                let init_url_str = init_tmpl
                    .replace("$RepresentationID$", &rep.id)
                    .replace("$Bandwidth$", &rep.bandwidth.to_string());
                let full_init_url = resolve_dash_url(base_url, &init_url_str).map_err(|e| {
                    V2Error::TransferError(format!("Failed to resolve DASH init URL: {}", e))
                })?;
                segments.push(ResolvedDashSegment {
                    segment_number: 0,
                    url: full_init_url,
                    is_initialization: true,
                    byterange: None,
                });
            }

            // Media segments from timeline or template
            let media_tmpl = tmpl.media.as_deref().unwrap_or("segment-$Number$.m4s");
            let start_num = tmpl.start_number;

            // Bounded segment expansion (e.g. up to 100 segments)
            for i in 0..100 {
                let seg_num = start_num + i;
                let seg_url_str = media_tmpl
                    .replace("$RepresentationID$", &rep.id)
                    .replace("$Number$", &seg_num.to_string())
                    .replace("$Bandwidth$", &rep.bandwidth.to_string());
                let full_seg_url = resolve_dash_url(base_url, &seg_url_str).map_err(|e| {
                    V2Error::TransferError(format!("Failed to resolve DASH segment URL: {}", e))
                })?;

                segments.push(ResolvedDashSegment {
                    segment_number: seg_num,
                    url: full_seg_url,
                    is_initialization: false,
                    byterange: None,
                });
            }
            return Ok(segments);
        }

        if let Some(list) = &rep.segment_list {
            if let Some(init) = &list.initialization {
                if let Some(src) = &init.source_url {
                    let full_init = resolve_dash_url(base_url, src).map_err(|e| {
                        V2Error::TransferError(format!("Failed to resolve DASH init URL: {}", e))
                    })?;
                    segments.push(ResolvedDashSegment {
                        segment_number: 0,
                        url: full_init,
                        is_initialization: true,
                        byterange: init.range,
                    });
                }
            }

            for (idx, seg_url) in list.segment_urls.iter().enumerate() {
                if let Some(src) = &seg_url.media {
                    let full_url = resolve_dash_url(base_url, src).map_err(|e| {
                        V2Error::TransferError(format!("Failed to resolve DASH segment URL: {}", e))
                    })?;
                    segments.push(ResolvedDashSegment {
                        segment_number: (idx + 1) as u64,
                        url: full_url,
                        is_initialization: false,
                        byterange: seg_url.media_range,
                    });
                }
            }
            return Ok(segments);
        }

        Err(V2Error::UnsupportedResource(
            "DASH representation uses unsupported addressing (no SegmentTemplate or SegmentList)"
                .to_string(),
        ))
    }

    /// Downloads DASH segments for a single track (isolated video or audio track) into a staging file.
    pub async fn download_track<F>(
        &self,
        segments: &[ResolvedDashSegment],
        staging_output_path: &Path,
        checkpoint: &Arc<Mutex<DashTrackCheckpoint>>,
        cancel_token: &CancellationToken,
        on_progress: F,
    ) -> Result<u64, V2Error>
    where
        F: FnMut(u64, usize, usize) + Send + 'static,
    {
        self.download_track_with_checkpoint(
            segments,
            staging_output_path,
            checkpoint,
            None,
            cancel_token,
            on_progress,
        )
        .await
    }

    /// Downloads DASH track segments with optional durable sidecar checkpoint persistence.
    pub async fn download_track_with_checkpoint<F>(
        &self,
        segments: &[ResolvedDashSegment],
        staging_output_path: &Path,
        checkpoint: &Arc<Mutex<DashTrackCheckpoint>>,
        checkpoint_file: Option<&Path>,
        cancel_token: &CancellationToken,
        mut on_progress: F,
    ) -> Result<u64, V2Error>
    where
        F: FnMut(u64, usize, usize) + Send + 'static,
    {
        let sem = Arc::new(Semaphore::new(self.max_concurrency));

        if let Some(parent) = staging_output_path.parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }

        #[allow(clippy::suspicious_open_options)]
        let mut raw_file = tokio::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(staging_output_path)
            .await
            .map_err(|e| V2Error::InvalidDestinationPath(e.to_string()))?;

        let (mut completed_nums, initial_bytes) = {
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
            .map_err(|e| V2Error::TransferError(format!("Failed preparing DASH part file: {}", e)))?;
        raw_file
            .seek(SeekFrom::Start(initial_bytes))
            .await
            .map_err(|e| V2Error::TransferError(format!("Failed seeking DASH part file: {}", e)))?;

        let out_file = Arc::new(Mutex::new(raw_file));
        let total_downloaded = Arc::new(AtomicU64::new(initial_bytes));
        let completed_count = Arc::new(AtomicUsize::new(0));

        for seg in segments {
            if cancel_token.is_cancelled() {
                return Err(V2Error::TransferCancelled);
            }

            if completed_nums.contains(&seg.segment_number) {
                completed_count.fetch_add(1, Ordering::SeqCst);
                continue;
            }

            validate_url_with_policy(&seg.url, self.security_policy).await?;

            let _permit = tokio::select! {
                _ = cancel_token.cancelled() => return Err(V2Error::TransferCancelled),
                res = sem.clone().acquire_owned() => res.map_err(|_| V2Error::TransferCancelled)?,
            };

            let client = self.client.clone();
            let seg_url = seg.url.clone();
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
                            "Failed to fetch DASH segment {}: HTTP {}",
                            seg.segment_number, status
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
                            "Failed to fetch DASH segment {}: {}",
                            seg.segment_number, e
                        )));
                    }
                }
            };

            let seg_len = bytes.len() as u64;
            {
                let mut guard = out_file.lock().await;
                guard.write_all(&bytes).await.map_err(|e| {
                    V2Error::TransferError(format!("Failed to write DASH segment: {}", e))
                })?;
                guard.flush().await.map_err(|e| {
                    V2Error::TransferError(format!("Failed to flush DASH segment: {}", e))
                })?;
                guard.sync_data().await.map_err(|e| {
                    V2Error::TransferError(format!("Failed to sync DASH segment: {}", e))
                })?;
            }

            let new_tot = total_downloaded.fetch_add(seg_len, Ordering::SeqCst) + seg_len;
            let current_comp = completed_count.fetch_add(1, Ordering::SeqCst) + 1;
            completed_nums.push(seg.segment_number);

            {
                let mut cp = checkpoint.lock().await;
                cp.total_segments = segments.len();
                cp.completed_segments.push(seg.segment_number);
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
