//! End-to-End Media Processing Pipeline Orchestrator (Gate 38.6 Phase 11).
//!
//! Integrates Stream Remuxing, Audio Extraction, FFprobe Verification, SQLite Step Auditing,
//! and Atomic Finalization into a unified, crash-safe, cancellable pipeline.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use crate::db::Database;
use crate::v2::capabilities::CollisionPolicy;
use crate::v2::catalog::{AudioCodecFamily, VideoCodecFamily};
use crate::v2::error::V2Error;
use crate::v2::format::OutputContainer;
use crate::v2::output::AudioExtractionProfile;
use crate::v2::processing::audio::{AudioExtractSpec, AudioExtractor};
use crate::v2::processing::checkpoint::ProcessingAuditRecorder;
use crate::v2::processing::executor::ProcessingProgress;
use crate::v2::processing::finalize::SafeFinalizer;
use crate::v2::processing::mux::{RemuxSpec, StreamMuxer};
use crate::v2::processing::probe::FFprobeVerifier;

/// High-level processing task specification.
#[derive(Debug, Clone)]
pub enum ProcessingJobSpec {
    Remux {
        video_input: PathBuf,
        audio_input: Option<PathBuf>,
        container: OutputContainer,
        video_only: bool,
        expected_vcodec: Option<VideoCodecFamily>,
        expected_acodec: Option<AudioCodecFamily>,
        expected_duration_secs: Option<f64>,
    },
    AudioExtract {
        input: PathBuf,
        profile: AudioExtractionProfile,
        source_codec: Option<AudioCodecFamily>,
        allow_transcode: bool,
        custom_bitrate_kbps: Option<u32>,
        expected_duration_secs: Option<f64>,
    },
}

/// Unified media processing pipeline coordinator.
pub struct MediaProcessingPipeline {
    muxer: StreamMuxer,
    extractor: AudioExtractor,
    verifier: FFprobeVerifier,
    audit: ProcessingAuditRecorder,
}

impl MediaProcessingPipeline {
    pub fn new(
        ffmpeg_bin: impl Into<PathBuf>,
        ffprobe_bin: impl Into<PathBuf>,
        db: Arc<Database>,
    ) -> Self {
        let ffmpeg_bin = ffmpeg_bin.into();
        let ffprobe_bin = ffprobe_bin.into();
        Self {
            muxer: StreamMuxer::new(ffmpeg_bin.clone()),
            extractor: AudioExtractor::new(ffmpeg_bin),
            verifier: FFprobeVerifier::new(ffprobe_bin),
            audit: ProcessingAuditRecorder::new(db),
        }
    }

    /// Executes the complete processing pipeline:
    /// Step 1: Processing (Mux or Audio Extract) -> staging file.
    /// Step 2: Verifying (FFprobe container/stream/codec/duration validation).
    /// Step 3: Finalizing (Hardened atomic publication to destination).
    #[allow(clippy::too_many_arguments)]
    pub async fn execute<F>(
        &self,
        task_id: &str,
        spec: ProcessingJobSpec,
        staging_dir: &Path,
        destination_target: &Path,
        collision_policy: CollisionPolicy,
        cancel_token: &CancellationToken,
        timeout: Option<Duration>,
        mut on_progress: F,
    ) -> Result<PathBuf, V2Error>
    where
        F: FnMut(&ProcessingProgress) + Send,
    {
        if cancel_token.is_cancelled() {
            return Err(V2Error::ProcessingCancelled);
        }

        fs::create_dir_all(staging_dir).map_err(|e| {
            V2Error::ProcessingError(format!(
                "Failed to create staging directory {}: {}",
                staging_dir.display(),
                e
            ))
        })?;

        let (target_container, intermediate_path) = match &spec {
            ProcessingJobSpec::Remux { container, .. } => {
                let ext = container.extension();
                let intermediate = staging_dir.join(format!("{}.proc_mux.{}", task_id, ext));
                (container.clone(), intermediate)
            }
            ProcessingJobSpec::AudioExtract { profile, .. } => {
                let container = profile.target_container();
                let ext = container.extension();
                let intermediate = staging_dir.join(format!("{}.proc_audio.{}", task_id, ext));
                (container, intermediate)
            }
        };

        // ====================================================================
        // STEP 1: PROCESSING (Remuxing or Audio Extraction)
        // ====================================================================
        self.audit.start_step(task_id, 1, "processing")?;

        let process_res = match &spec {
            ProcessingJobSpec::Remux {
                video_input,
                audio_input,
                container,
                video_only,
                ..
            } => {
                let remux_spec = RemuxSpec {
                    video_path: video_input.clone(),
                    audio_path: audio_input.clone(),
                    output_container: container.clone(),
                    output_path: intermediate_path.clone(),
                    video_only: *video_only,
                };
                self.muxer
                    .remux(&remux_spec, cancel_token, timeout, &mut on_progress)
                    .await
            }
            ProcessingJobSpec::AudioExtract {
                input,
                profile,
                source_codec,
                allow_transcode,
                custom_bitrate_kbps,
                ..
            } => {
                let extract_spec = AudioExtractSpec {
                    input_path: input.clone(),
                    profile: profile.clone(),
                    output_path: intermediate_path.clone(),
                    source_codec: source_codec.clone(),
                    allow_transcode: *allow_transcode,
                    custom_bitrate_kbps: *custom_bitrate_kbps,
                };
                self.extractor
                    .extract(&extract_spec, cancel_token, timeout, &mut on_progress)
                    .await
            }
        };

        if let Err(e) = process_res {
            let _ = self.audit.fail_step(task_id, 1, &e.to_string());
            let _ = fs::remove_file(&intermediate_path);
            return Err(e);
        }
        self.audit.complete_step(task_id, 1)?;

        if cancel_token.is_cancelled() {
            let _ = fs::remove_file(&intermediate_path);
            return Err(V2Error::ProcessingCancelled);
        }

        // ====================================================================
        // STEP 2: VERIFYING (FFprobe structural integrity & metadata check)
        // ====================================================================
        self.audit.start_step(task_id, 2, "verifying")?;

        let probe_res = self
            .verifier
            .probe(
                &intermediate_path,
                cancel_token,
                Some(Duration::from_secs(30)),
            )
            .await;

        let probe = match probe_res {
            Ok(p) => p,
            Err(e) => {
                let _ = self.audit.fail_step(task_id, 2, &e.to_string());
                let _ = fs::remove_file(&intermediate_path);
                return Err(e);
            }
        };

        // Assert structural integrity
        if let Err(e) = probe.verify_structural_integrity() {
            let _ = self.audit.fail_step(task_id, 2, &e.to_string());
            let _ = fs::remove_file(&intermediate_path);
            return Err(e);
        }

        // Assert container
        if let Err(e) = probe.verify_container(&target_container) {
            let _ = self.audit.fail_step(task_id, 2, &e.to_string());
            let _ = fs::remove_file(&intermediate_path);
            return Err(e);
        }

        // Assert stream composition & codecs
        match &spec {
            ProcessingJobSpec::Remux {
                video_only,
                expected_vcodec,
                expected_acodec,
                expected_duration_secs,
                ..
            } => {
                if let Err(e) = probe.verify_streams(true, !*video_only) {
                    let _ = self.audit.fail_step(task_id, 2, &e.to_string());
                    let _ = fs::remove_file(&intermediate_path);
                    return Err(e);
                }
                if let Err(e) =
                    probe.verify_codecs(expected_vcodec.clone(), expected_acodec.clone())
                {
                    let _ = self.audit.fail_step(task_id, 2, &e.to_string());
                    let _ = fs::remove_file(&intermediate_path);
                    return Err(e);
                }
                if let Err(e) = probe.verify_duration_tolerance(*expected_duration_secs, 2.5) {
                    warn!("Duration tolerance check note: {}", e);
                }
            }
            ProcessingJobSpec::AudioExtract {
                expected_duration_secs,
                ..
            } => {
                if let Err(e) = probe.verify_streams(false, true) {
                    let _ = self.audit.fail_step(task_id, 2, &e.to_string());
                    let _ = fs::remove_file(&intermediate_path);
                    return Err(e);
                }
                if let Err(e) = probe.verify_duration_tolerance(*expected_duration_secs, 2.5) {
                    warn!("Audio duration tolerance check note: {}", e);
                }
            }
        }

        self.audit.complete_step(task_id, 2)?;

        if cancel_token.is_cancelled() {
            let _ = fs::remove_file(&intermediate_path);
            return Err(V2Error::ProcessingCancelled);
        }

        // ====================================================================
        // STEP 3: FINALIZING (Atomic publication & collision safety)
        // ====================================================================
        self.audit.start_step(task_id, 3, "finalizing")?;

        let publish_res =
            SafeFinalizer::publish(&intermediate_path, destination_target, collision_policy);

        let final_path = match publish_res {
            Ok(p) => p,
            Err(e) => {
                let _ = self.audit.fail_step(task_id, 3, &e.to_string());
                let _ = fs::remove_file(&intermediate_path);
                return Err(e);
            }
        };

        self.audit.complete_step(task_id, 3)?;
        info!(
            "Task {} successfully completed processing pipeline -> {}",
            task_id,
            final_path.display()
        );

        Ok(final_path)
    }
}
