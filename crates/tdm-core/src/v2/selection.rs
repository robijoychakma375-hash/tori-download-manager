use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use crate::v2::capabilities::{ExternalToolRequirement, ResourceSize};
use crate::v2::catalog::{
    checked_combine_sizes, CatalogFormatEntry, FormatSourceKind, NormalizedFormatCatalog,
    VideoCodecFamily,
};
use crate::v2::error::V2Error;
use crate::v2::format::{validate_stable_format_id, FallbackPolicy, OutputContainer};
use crate::v2::output::{
    OutputContainerDecisionEngine, ProcessingDecisionKind, ToolCapabilitiesSnapshot,
};

/// Explicit user video selection intent (Phase 3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "intent", rename_all = "snake_case")]
pub enum VideoSelectionIntent {
    /// Documented deterministic ranking balancing resolution, compatibility, FPS, and codec efficiency.
    BestQuality,
    /// Maximum desktop player compatibility (prefers H.264/HEVC in MP4 stream copy).
    BestCompatible,
    /// Target vertical resolution (e.g. 1080, 2160). Never silently downgraded when `exact == true` under `StrictPrompt`.
    PreferredResolution { height: u32, exact: bool },
    /// Target video codec family (e.g. Av1, Vp9, H264).
    PreferredCodec {
        codec: VideoCodecFamily,
        exact: bool,
    },
    /// Target frame rate (e.g. 60.0 or 30.0). Never silently substitutes 30fps for 60fps or vice versa when `exact == true`.
    PreferredFps { target_fps: f64, exact: bool },
    /// Smallest available video stream (prefers smallest known size, else lowest resolution/bitrate).
    SmallestAvailable,
    /// Exact source-specific format ID binding (`validate_stable_format_id` enforced).
    ExactFormat { source_format_id: String },
}

/// Explicit user audio selection intent (Phase 5 & Audio Quality Engine).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "intent", rename_all = "snake_case")]
pub enum AudioSelectionIntent {
    /// Codec-aware highest perceptual quality audio respecting language & commentary rules.
    BestAudio,
    /// Preferred BCP-47 audio language (e.g. "en", "bn", "ja").
    PreferredLanguage { language: String, required: bool },
    /// Target audio bitrate in kbps (closest match, or exact within ±5% when `exact == true`).
    PreferredBitrateKbps { target_kbps: f64, exact: bool },
    /// Original / default source audio track with minimal processing.
    OriginalAudio,
    /// Exact audio-only source format ID binding.
    ExactFormat { source_format_id: String },
}

/// Documented handling policy for audio tracks that omit language metadata (`AUD-03`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissingLanguagePolicy {
    /// Untagged tracks may be selected when no preferred language match exists, without inventing a language tag.
    #[default]
    AcceptAsFallback,
    /// Require an explicit matching language tag when a preferred language is configured.
    RejectIfLanguageRequired,
}

/// Channel layout preference for audio selection (`AUD-05`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelPreference {
    #[default]
    PreserveBest,
    PreferStereo,
    PreferMultichannel,
}

/// Configurable policy for deterministic video ranking (Phase 5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BestVideoPolicy {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_height: Option<u32>,
    #[serde(default = "default_true")]
    pub prefer_high_fps_up_to_60: bool,
    #[serde(default = "default_true")]
    pub prefer_stream_copy_over_transcode: bool,
    #[serde(default = "default_best_video_codec_order")]
    pub codec_order: Vec<VideoCodecFamily>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferred_container: Option<OutputContainer>,
    #[serde(default)]
    pub allow_transcode: bool,
    #[serde(default)]
    pub allow_video_only: bool,
}

const fn default_true() -> bool {
    true
}

fn default_best_video_codec_order() -> Vec<VideoCodecFamily> {
    vec![
        VideoCodecFamily::Vp9,
        VideoCodecFamily::Av1,
        VideoCodecFamily::H264,
        VideoCodecFamily::Hevc,
        VideoCodecFamily::Vp8,
        VideoCodecFamily::Mpeg4,
    ]
}

fn default_compatible_video_codec_order() -> Vec<VideoCodecFamily> {
    vec![
        VideoCodecFamily::H264,
        VideoCodecFamily::Hevc,
        VideoCodecFamily::Vp9,
        VideoCodecFamily::Av1,
        VideoCodecFamily::Mpeg4,
        VideoCodecFamily::Vp8,
    ]
}

impl Default for BestVideoPolicy {
    fn default() -> Self {
        Self {
            max_height: None,
            prefer_high_fps_up_to_60: true,
            prefer_stream_copy_over_transcode: true,
            codec_order: default_best_video_codec_order(),
            preferred_container: None,
            allow_transcode: false,
            allow_video_only: false,
        }
    }
}

impl BestVideoPolicy {
    pub fn max_compatibility() -> Self {
        Self {
            max_height: None,
            prefer_high_fps_up_to_60: true,
            prefer_stream_copy_over_transcode: true,
            codec_order: default_compatible_video_codec_order(),
            preferred_container: Some(OutputContainer::Mp4),
            allow_transcode: false,
            allow_video_only: false,
        }
    }
}

/// Configurable policy for deterministic codec-aware audio ranking (Phase 5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BestAudioPolicy {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferred_language: Option<String>,
    #[serde(default)]
    pub missing_language_policy: MissingLanguagePolicy,
    #[serde(default = "default_true")]
    pub avoid_descriptive_commentary: bool,
    #[serde(default = "default_true")]
    pub prefer_source_default_track: bool,
    #[serde(default)]
    pub channel_preference: ChannelPreference,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferred_container: Option<OutputContainer>,
}

impl Default for BestAudioPolicy {
    fn default() -> Self {
        Self {
            preferred_language: None,
            missing_language_policy: MissingLanguagePolicy::AcceptAsFallback,
            avoid_descriptive_commentary: true,
            prefer_source_default_track: true,
            channel_preference: ChannelPreference::PreserveBest,
            preferred_container: None,
        }
    }
}

/// Combined selection & fallback policy controlling deterministic ranking and strictness (Phase 5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FormatSelectionPolicy {
    pub best_video: BestVideoPolicy,
    pub best_audio: BestAudioPolicy,
    pub fallback_policy: FallbackPolicy,
    /// When `fallback_policy == FallbackPolicy::ApprovedPreset`, allows selecting the highest
    /// available resolution strictly below an unavailable requested resolution (never fabricates/upscales).
    #[serde(default)]
    pub approved_fallback_nearest_lower_resolution: bool,
    /// When `fallback_policy == FallbackPolicy::ApprovedPreset`, allows falling back if a requested
    /// FPS/codec is unavailable.
    #[serde(default)]
    pub approved_fallback_relaxed_fps_or_codec: bool,
}

impl Default for FormatSelectionPolicy {
    fn default() -> Self {
        Self {
            best_video: BestVideoPolicy::default(),
            best_audio: BestAudioPolicy::default(),
            fallback_policy: FallbackPolicy::StrictPrompt,
            approved_fallback_nearest_lower_resolution: false,
            approved_fallback_relaxed_fps_or_codec: false,
        }
    }
}

impl FormatSelectionPolicy {
    pub fn approved_preset_default() -> Self {
        Self {
            best_video: BestVideoPolicy::default(),
            best_audio: BestAudioPolicy::default(),
            fallback_policy: FallbackPolicy::ApprovedPreset,
            approved_fallback_nearest_lower_resolution: true,
            approved_fallback_relaxed_fps_or_codec: true,
        }
    }
}

/// Transparent selection diagnostic trace suitable for logs and future Gate 38.4 UI display.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectionExplanation {
    pub policy_summary: String,
    pub user_requested: String,
    pub used_approved_fallback: bool,
    pub decision_steps: Vec<String>,
    pub tie_breaker_applied: String,
}

/// Alternative available format returned when an exact user selection is unavailable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlternativeOption {
    pub source_format_id: String,
    pub composite_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vcodec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acodec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub container: String,
    pub size: ResourceSize,
}

impl AlternativeOption {
    pub fn from_entry(entry: &CatalogFormatEntry) -> Self {
        Self {
            source_format_id: entry.source_format_id.clone(),
            composite_key: entry.composite_key.clone(),
            height: entry.video_height(),
            fps: entry.video_fps(),
            vcodec: entry
                .video_codec_family()
                .map(|c| c.canonical_name().to_string()),
            acodec: entry
                .audio_codec_family()
                .map(|c| c.canonical_name().to_string()),
            language: entry.audio_language().map(ToString::to_string),
            container: entry.container.clone(),
            size: entry.size,
        }
    }
}

/// Structured incompatibility response when an explicit user quality/FPS/codec/ID choice
/// is unavailable (NEVER silently downgrades under `StrictPrompt`!).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExactSelectionUnavailable {
    pub requested: String,
    pub reason: String,
    pub fallback_permitted: bool,
    pub available_alternatives: Vec<AlternativeOption>,
}

/// Result of selecting a video format candidate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum VideoSelectionOutcome {
    Selected {
        entry: Box<CatalogFormatEntry>,
        explanation: SelectionExplanation,
    },
    Unavailable(ExactSelectionUnavailable),
}

/// Result of selecting an audio format candidate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AudioSelectionOutcome {
    Selected {
        entry: Box<CatalogFormatEntry>,
        explanation: SelectionExplanation,
    },
    Unavailable(ExactSelectionUnavailable),
}

/// Compatibility classification for a paired video + optional audio stream combination (Phase 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairCompatibilityStatus {
    CompatibleStreamCopy,
    CompatibleRequiresTranscode,
    VideoOnlyExplicit,
    Incompatible,
}

/// Complete stream pairing proposal returned by `StreamPairingEngine` (Phase 4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamPair {
    pub resource_identity: String,
    pub video_format_id: String,
    pub video_composite_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_format_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_composite_key: Option<String>,
    pub video_quality_summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_quality_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_language: Option<String>,
    pub source_protocol: String,
    pub output_container_candidate: OutputContainer,
    pub requires_mux: bool,
    pub processing_decision: ProcessingDecisionKind,
    pub required_tools: Vec<ExternalToolRequirement>,
    pub compatibility_status: PairCompatibilityStatus,
    pub combined_size: ResourceSize,
    pub is_progressive_source: bool,
    pub explanation: String,
}

/// Deterministic Video Quality Selection Engine (Phase 3).
pub struct VideoQualitySelectionEngine;

impl VideoQualitySelectionEngine {
    /// Selects the single winning video stream strictly from actual entries present in `catalog`.
    /// NEVER fabricates a resolution, FPS, or codec, and NEVER silently downgrades under `StrictPrompt`.
    pub fn select(
        catalog: &NormalizedFormatCatalog,
        intent: &VideoSelectionIntent,
        policy: &FormatSelectionPolicy,
    ) -> Result<VideoSelectionOutcome, V2Error> {
        // Pre-validate explicit format ID against CLI injection / index spoofing (`SEC3-01`).
        if let VideoSelectionIntent::ExactFormat { source_format_id } = intent {
            validate_stable_format_id(source_format_id)?;
        }

        let all_videos: Vec<&CatalogFormatEntry> = catalog.video_entries().collect();
        let available_videos: Vec<&CatalogFormatEntry> = all_videos
            .iter()
            .copied()
            .filter(|v| v.availability.is_available() && !v.drm_protected)
            .collect();

        if available_videos.is_empty() {
            let reason = if catalog.drm_protected {
                "All streams are DRM-protected and cannot be downloaded.".to_string()
            } else if all_videos.iter().any(|v| v.availability.requires_tool()) {
                "Available video streams require missing or untrusted external tools.".to_string()
            } else {
                "No downloadable video formats exist in the catalog.".to_string()
            };
            return Ok(VideoSelectionOutcome::Unavailable(
                ExactSelectionUnavailable {
                    requested: format_video_intent_label(intent),
                    reason,
                    fallback_permitted: false,
                    available_alternatives: Vec::new(),
                },
            ));
        }

        let effective_policy = if matches!(intent, VideoSelectionIntent::BestCompatible) {
            let mut p = policy.clone();
            p.best_video = BestVideoPolicy::max_compatibility();
            p
        } else {
            policy.clone()
        };

        let sorted_alternatives = |cands: &[&CatalogFormatEntry]| -> Vec<AlternativeOption> {
            let mut copy = cands.to_vec();
            copy.sort_by(|a, b| compare_video_candidates(a, b, &effective_policy.best_video));
            copy.into_iter()
                .map(AlternativeOption::from_entry)
                .collect()
        };

        let mut trace = Vec::new();
        trace.push(format!(
            "Evaluated {} available video candidates from {} total catalog video formats.",
            available_videos.len(),
            all_videos.len()
        ));

        let (selected, used_fallback) = match intent {
            VideoSelectionIntent::ExactFormat { source_format_id } => {
                let exact = available_videos
                    .iter()
                    .copied()
                    .find(|v| v.source_format_id == *source_format_id);
                match exact {
                    Some(v) => {
                        trace.push(format!(
                            "Matched exact source format_id '{}'.",
                            v.source_format_id
                        ));
                        (v, false)
                    }
                    None => {
                        return Ok(VideoSelectionOutcome::Unavailable(
                            ExactSelectionUnavailable {
                                requested: format!("exact format_id '{}'", source_format_id),
                                reason: format!(
                                    "Requested exact video format_id '{}' is not available in this catalog.",
                                    source_format_id
                                ),
                                fallback_permitted: false,
                                available_alternatives: sorted_alternatives(&available_videos),
                            },
                        ));
                    }
                }
            }
            VideoSelectionIntent::PreferredResolution { height, exact } => {
                let exact_matches: Vec<&CatalogFormatEntry> = available_videos
                    .iter()
                    .copied()
                    .filter(|v| v.video_height() == Some(*height))
                    .collect();

                if !exact_matches.is_empty() {
                    let best = pick_best_video(&exact_matches, &effective_policy.best_video);
                    trace.push(format!(
                        "Matched exact resolution {}p ({} candidates) -> '{}'.",
                        height,
                        exact_matches.len(),
                        best.source_format_id
                    ));
                    (best, false)
                } else {
                    let fallback_allowed = !*exact
                        || (policy.fallback_policy == FallbackPolicy::ApprovedPreset
                            && policy.approved_fallback_nearest_lower_resolution);
                    if !fallback_allowed {
                        return Ok(VideoSelectionOutcome::Unavailable(
                            ExactSelectionUnavailable {
                                requested: format!("{}p (exact)", height),
                                reason: format!(
                                    "Exact resolution {}p is not offered by this source; strict fallback forbids silent downgrade.",
                                    height
                                ),
                                fallback_permitted: false,
                                available_alternatives: sorted_alternatives(&available_videos),
                            },
                        ));
                    }

                    // Approved fallback: pick highest available resolution strictly <= requested height (never upscale!).
                    let lower_matches: Vec<&CatalogFormatEntry> = available_videos
                        .iter()
                        .copied()
                        .filter(|v| v.video_height().map(|h| h <= *height).unwrap_or(false))
                        .collect();
                    if lower_matches.is_empty() {
                        return Ok(VideoSelectionOutcome::Unavailable(
                            ExactSelectionUnavailable {
                                requested: format!("{}p (fallback <= {}p)", height, height),
                                reason: format!(
                                    "No available source resolution at or below {}p exists.",
                                    height
                                ),
                                fallback_permitted: true,
                                available_alternatives: sorted_alternatives(&available_videos),
                            },
                        ));
                    }
                    let best = pick_best_video(&lower_matches, &effective_policy.best_video);
                    trace.push(format!(
                        "Exact {}p unavailable; applied authorized fallback <= {}p -> '{} ({:?}p)'.",
                        height,
                        height,
                        best.source_format_id,
                        best.video_height()
                    ));
                    (best, true)
                }
            }
            VideoSelectionIntent::PreferredFps { target_fps, exact } => {
                if !target_fps.is_finite() || *target_fps <= 0.0 {
                    return Err(V2Error::InputValidation(
                        "target_fps must be finite and > 0".to_string(),
                    ));
                }
                let fps_matches: Vec<&CatalogFormatEntry> = available_videos
                    .iter()
                    .copied()
                    .filter(|v| {
                        v.video_fps()
                            .map(|f| (f - *target_fps).abs() <= 1.0)
                            .unwrap_or(false)
                    })
                    .collect();

                if !fps_matches.is_empty() {
                    let best = pick_best_video(&fps_matches, &effective_policy.best_video);
                    trace.push(format!(
                        "Matched real source FPS ~{:.0} ({} candidates) -> '{}'.",
                        target_fps,
                        fps_matches.len(),
                        best.source_format_id
                    ));
                    (best, false)
                } else {
                    let fallback_allowed = !*exact
                        || (policy.fallback_policy == FallbackPolicy::ApprovedPreset
                            && policy.approved_fallback_relaxed_fps_or_codec);
                    if !fallback_allowed {
                        return Ok(VideoSelectionOutcome::Unavailable(
                            ExactSelectionUnavailable {
                                requested: format!("{:.0} FPS (exact)", target_fps),
                                reason: format!(
                                    "No source video stream offers {:.0} FPS; refusing to silently substitute another frame rate.",
                                    target_fps
                                ),
                                fallback_permitted: false,
                                available_alternatives: sorted_alternatives(&available_videos),
                            },
                        ));
                    }
                    let best = pick_best_video(&available_videos, &effective_policy.best_video);
                    trace.push(format!(
                        "Requested {:.0} FPS unavailable; applied authorized fallback -> '{}'.",
                        target_fps, best.source_format_id
                    ));
                    (best, true)
                }
            }
            VideoSelectionIntent::PreferredCodec { codec, exact } => {
                if !codec.is_known_standard() {
                    return Err(V2Error::SecurityPolicyRejected(format!(
                        "unsupported preferred video codec '{}'",
                        codec.canonical_name()
                    )));
                }
                let codec_matches: Vec<&CatalogFormatEntry> = available_videos
                    .iter()
                    .copied()
                    .filter(|v| v.video_codec_family() == Some(codec))
                    .collect();
                if !codec_matches.is_empty() {
                    let best = pick_best_video(&codec_matches, &effective_policy.best_video);
                    trace.push(format!(
                        "Matched preferred video codec '{}' ({} candidates) -> '{}'.",
                        codec.canonical_name(),
                        codec_matches.len(),
                        best.source_format_id
                    ));
                    (best, false)
                } else {
                    let fallback_allowed = !*exact
                        || (policy.fallback_policy == FallbackPolicy::ApprovedPreset
                            && policy.approved_fallback_relaxed_fps_or_codec);
                    if !fallback_allowed {
                        return Ok(VideoSelectionOutcome::Unavailable(
                            ExactSelectionUnavailable {
                                requested: format!("codec '{}' (exact)", codec.canonical_name()),
                                reason: format!(
                                    "No available video stream uses codec '{}'.",
                                    codec.canonical_name()
                                ),
                                fallback_permitted: false,
                                available_alternatives: sorted_alternatives(&available_videos),
                            },
                        ));
                    }
                    let best = pick_best_video(&available_videos, &effective_policy.best_video);
                    trace.push(format!(
                        "Preferred codec '{}' unavailable; applied authorized fallback -> '{}'.",
                        codec.canonical_name(),
                        best.source_format_id
                    ));
                    (best, true)
                }
            }
            VideoSelectionIntent::SmallestAvailable => {
                let mut candidates = available_videos.clone();
                candidates.sort_by(|a, b| compare_smallest_video(a, b));
                let best = candidates[0];
                trace.push(format!(
                    "Selected smallest available video stream '{}' (size={:?}, height={:?}).",
                    best.source_format_id,
                    best.size,
                    best.video_height()
                ));
                (best, false)
            }
            VideoSelectionIntent::BestQuality | VideoSelectionIntent::BestCompatible => {
                let pool: Vec<&CatalogFormatEntry> =
                    if let Some(cap) = effective_policy.best_video.max_height {
                        let capped: Vec<&CatalogFormatEntry> = available_videos
                            .iter()
                            .copied()
                            .filter(|v| v.video_height().map(|h| h <= cap).unwrap_or(true))
                            .collect();
                        if capped.is_empty() {
                            available_videos.clone()
                        } else {
                            capped
                        }
                    } else {
                        available_videos.clone()
                    };

                let best = pick_best_video(&pool, &effective_policy.best_video);
                trace.push(format!(
                    "Ranked {} video candidates under {:?} policy -> '{}' ({:?}p, {:?}fps, {:?}).",
                    pool.len(),
                    intent,
                    best.source_format_id,
                    best.video_height(),
                    best.video_fps(),
                    best.video_codec_family().map(|c| c.canonical_name())
                ));
                (best, false)
            }
        };

        Ok(VideoSelectionOutcome::Selected {
            entry: Box::new(selected.clone()),
            explanation: SelectionExplanation {
                policy_summary: format!(
                    "fallback={:?}, prefer_stream_copy={}, codec_order={:?}",
                    policy.fallback_policy,
                    effective_policy
                        .best_video
                        .prefer_stream_copy_over_transcode,
                    effective_policy
                        .best_video
                        .codec_order
                        .iter()
                        .map(|c| c.canonical_name())
                        .collect::<Vec<_>>()
                ),
                user_requested: format_video_intent_label(intent),
                used_approved_fallback: used_fallback,
                decision_steps: trace,
                tie_breaker_applied: "composite_key ascending (source_format_id deterministic)"
                    .to_string(),
            },
        })
    }
}

/// Deterministic, codec-aware Audio Quality Selection Engine (Phase 5 & `AUD-01..10`).
pub struct AudioQualitySelectionEngine;

impl AudioQualitySelectionEngine {
    /// Selects the winning audio stream using codec-aware perceptual scoring (NOT naive bitrate-only
    /// comparison), language matching, missing-language policy, commentary avoidance, and channels.
    pub fn select(
        catalog: &NormalizedFormatCatalog,
        intent: &AudioSelectionIntent,
        policy: &FormatSelectionPolicy,
        prefer_audio_only: bool,
    ) -> Result<AudioSelectionOutcome, V2Error> {
        if let AudioSelectionIntent::ExactFormat { source_format_id } = intent {
            validate_stable_format_id(source_format_id)?;
        }

        let audio_only: Vec<&CatalogFormatEntry> = catalog
            .audio_only_entries()
            .filter(|a| a.availability.is_available() && !a.drm_protected)
            .collect();
        let all_audio: Vec<&CatalogFormatEntry> = catalog
            .audio_entries()
            .filter(|a| a.availability.is_available() && !a.drm_protected)
            .collect();

        let candidates: Vec<&CatalogFormatEntry> = if prefer_audio_only && !audio_only.is_empty() {
            audio_only
        } else {
            all_audio
        };

        if candidates.is_empty() {
            return Ok(AudioSelectionOutcome::Unavailable(
                ExactSelectionUnavailable {
                    requested: format_audio_intent_label(intent),
                    reason: if catalog.drm_protected {
                        "All audio streams are DRM-protected.".to_string()
                    } else {
                        "No available audio streams exist in the catalog.".to_string()
                    },
                    fallback_permitted: false,
                    available_alternatives: Vec::new(),
                },
            ));
        }

        // Filter out explicitly unsupported/unknown codecs (`AUD-08`).
        let known_codec_candidates: Vec<&CatalogFormatEntry> = candidates
            .iter()
            .copied()
            .filter(|a| {
                a.audio_codec_family()
                    .map(|c| c.is_known_standard())
                    .unwrap_or(true)
            })
            .collect();

        if known_codec_candidates.is_empty() {
            return Ok(AudioSelectionOutcome::Unavailable(
                ExactSelectionUnavailable {
                    requested: format_audio_intent_label(intent),
                    reason: "No audio streams use a supported standard audio codec.".to_string(),
                    fallback_permitted: false,
                    available_alternatives: Vec::new(),
                },
            ));
        }

        let mut effective_audio_policy = policy.best_audio.clone();
        let mut trace = vec![format!(
            "Evaluated {} supported audio candidates.",
            known_codec_candidates.len()
        )];

        let sorted_alts = |cands: &[&CatalogFormatEntry], ap: &BestAudioPolicy| {
            let mut copy = cands.to_vec();
            copy.sort_by(|a, b| compare_audio_candidates(a, b, ap));
            copy.into_iter()
                .map(AlternativeOption::from_entry)
                .collect()
        };

        let (selected, used_fallback) = match intent {
            AudioSelectionIntent::ExactFormat { source_format_id } => {
                // Allow exact lookup across all available audio entries (audio-only or progressive).
                let exact = catalog
                    .audio_entries()
                    .filter(|a| a.availability.is_available() && !a.drm_protected)
                    .find(|a| a.source_format_id == *source_format_id);
                match exact {
                    Some(a) => {
                        if let Some(c) = a.audio_codec_family() {
                            if !c.is_known_standard() {
                                return Ok(AudioSelectionOutcome::Unavailable(
                                    ExactSelectionUnavailable {
                                        requested: format!(
                                            "exact audio format_id '{}'",
                                            source_format_id
                                        ),
                                        reason: format!(
                                            "Selected audio stream uses unsupported codec '{}'.",
                                            c.canonical_name()
                                        ),
                                        fallback_permitted: false,
                                        available_alternatives: sorted_alts(
                                            &known_codec_candidates,
                                            &effective_audio_policy,
                                        ),
                                    },
                                ));
                            }
                        }
                        trace.push(format!(
                            "Matched exact audio source_format_id '{}'.",
                            a.source_format_id
                        ));
                        (a, false)
                    }
                    None => {
                        return Ok(AudioSelectionOutcome::Unavailable(
                            ExactSelectionUnavailable {
                                requested: format!("exact audio format_id '{}'", source_format_id),
                                reason: format!(
                                    "Requested audio format_id '{}' is unavailable in catalog.",
                                    source_format_id
                                ),
                                fallback_permitted: false,
                                available_alternatives: sorted_alts(
                                    &known_codec_candidates,
                                    &effective_audio_policy,
                                ),
                            },
                        ));
                    }
                }
            }
            AudioSelectionIntent::PreferredLanguage { language, required } => {
                effective_audio_policy.preferred_language = Some(language.clone());
                let lang_matches: Vec<&CatalogFormatEntry> = known_codec_candidates
                    .iter()
                    .copied()
                    .filter(|a| {
                        language_match_tier(a.audio_language(), Some(language.as_str())) >= 2
                    })
                    .collect();

                if !lang_matches.is_empty() {
                    let best = pick_best_audio(&lang_matches, &effective_audio_policy);
                    trace.push(format!(
                        "Matched audio language '{}' ({} candidates) -> '{}'.",
                        language,
                        lang_matches.len(),
                        best.source_format_id
                    ));
                    (best, false)
                } else {
                    let reject = *required
                        || effective_audio_policy.missing_language_policy
                            == MissingLanguagePolicy::RejectIfLanguageRequired;
                    if reject && policy.fallback_policy == FallbackPolicy::StrictPrompt {
                        return Ok(AudioSelectionOutcome::Unavailable(
                            ExactSelectionUnavailable {
                                requested: format!("audio language '{}'", language),
                                reason: format!(
                                    "No audio track matches required language '{}'.",
                                    language
                                ),
                                fallback_permitted: false,
                                available_alternatives: sorted_alts(
                                    &known_codec_candidates,
                                    &effective_audio_policy,
                                ),
                            },
                        ));
                    }
                    let best = pick_best_audio(&known_codec_candidates, &effective_audio_policy);
                    trace.push(format!(
                        "Language '{}' not found; fell back per policy -> '{}' (lang={:?}).",
                        language,
                        best.source_format_id,
                        best.audio_language()
                    ));
                    (best, true)
                }
            }
            AudioSelectionIntent::PreferredBitrateKbps { target_kbps, exact } => {
                if !target_kbps.is_finite() || *target_kbps <= 0.0 {
                    return Err(V2Error::InputValidation(
                        "target_kbps must be finite and > 0".to_string(),
                    ));
                }
                let exact_tol = (target_kbps * 0.05).max(4.0);
                let exact_matches: Vec<&CatalogFormatEntry> = known_codec_candidates
                    .iter()
                    .copied()
                    .filter(|a| {
                        a.audio_bitrate_kbps()
                            .map(|b| (b - *target_kbps).abs() <= exact_tol)
                            .unwrap_or(false)
                    })
                    .collect();

                if !exact_matches.is_empty() {
                    let best = pick_best_audio(&exact_matches, &effective_audio_policy);
                    trace.push(format!(
                        "Matched target audio bitrate ~{:.0} kbps -> '{}'.",
                        target_kbps, best.source_format_id
                    ));
                    (best, false)
                } else if *exact && policy.fallback_policy == FallbackPolicy::StrictPrompt {
                    return Ok(AudioSelectionOutcome::Unavailable(
                        ExactSelectionUnavailable {
                            requested: format!("audio bitrate {:.0} kbps (exact)", target_kbps),
                            reason: format!(
                                "No audio track matches {:.0} kbps within tolerance.",
                                target_kbps
                            ),
                            fallback_permitted: false,
                            available_alternatives: sorted_alts(
                                &known_codec_candidates,
                                &effective_audio_policy,
                            ),
                        },
                    ));
                } else {
                    let mut closest = known_codec_candidates.clone();
                    closest.sort_by(|a, b| {
                        let da = a
                            .audio_bitrate_kbps()
                            .map(|x| (x - *target_kbps).abs())
                            .unwrap_or(f64::INFINITY);
                        let db = b
                            .audio_bitrate_kbps()
                            .map(|x| (x - *target_kbps).abs())
                            .unwrap_or(f64::INFINITY);
                        da.total_cmp(&db)
                            .then_with(|| compare_audio_candidates(a, b, &effective_audio_policy))
                    });
                    let best = closest[0];
                    trace.push(format!(
                        "Selected closest audio bitrate to {:.0} kbps -> '{}' ({:?} kbps).",
                        target_kbps,
                        best.source_format_id,
                        best.audio_bitrate_kbps()
                    ));
                    (best, *exact)
                }
            }
            AudioSelectionIntent::OriginalAudio | AudioSelectionIntent::BestAudio => {
                // Enforce MissingLanguagePolicy if a preferred language is set on policy.
                let filtered = if let Some(ref lang) = effective_audio_policy.preferred_language {
                    if effective_audio_policy.missing_language_policy
                        == MissingLanguagePolicy::RejectIfLanguageRequired
                    {
                        let matched: Vec<&CatalogFormatEntry> = known_codec_candidates
                            .iter()
                            .copied()
                            .filter(|a| language_match_tier(a.audio_language(), Some(lang)) >= 2)
                            .collect();
                        if matched.is_empty() {
                            return Ok(AudioSelectionOutcome::Unavailable(
                                ExactSelectionUnavailable {
                                    requested: format!("audio language '{}'", lang),
                                    reason: format!(
                                        "No audio stream carries required language tag '{}'.",
                                        lang
                                    ),
                                    fallback_permitted: false,
                                    available_alternatives: sorted_alts(
                                        &known_codec_candidates,
                                        &effective_audio_policy,
                                    ),
                                },
                            ));
                        }
                        matched
                    } else {
                        known_codec_candidates.clone()
                    }
                } else {
                    known_codec_candidates.clone()
                };

                let best = pick_best_audio(&filtered, &effective_audio_policy);
                trace.push(format!(
                    "Selected audio '{}' (codec={:?}, bitrate={:?} kbps, lang={:?}, channels={:?}).",
                    best.source_format_id,
                    best.audio_codec_family().map(|c| c.canonical_name()),
                    best.audio_bitrate_kbps(),
                    best.audio_language(),
                    best.audio.as_ref().and_then(|a| a.channels)
                ));
                (best, false)
            }
        };

        Ok(AudioSelectionOutcome::Selected {
            entry: Box::new(selected.clone()),
            explanation: SelectionExplanation {
                policy_summary: format!(
                    "lang={:?}, missing_lang={:?}, avoid_commentary={}, channels={:?}",
                    effective_audio_policy.preferred_language,
                    effective_audio_policy.missing_language_policy,
                    effective_audio_policy.avoid_descriptive_commentary,
                    effective_audio_policy.channel_preference
                ),
                user_requested: format_audio_intent_label(intent),
                used_approved_fallback: used_fallback,
                decision_steps: trace,
                tie_breaker_applied: "composite_key ascending (source_format_id deterministic)"
                    .to_string(),
            },
        })
    }
}

/// Deterministic Stream Pairing Engine for progressive, adaptive, HLS rendition, and DASH streams (Phase 4).
pub struct StreamPairingEngine;

impl StreamPairingEngine {
    /// Pairs a chosen video format with the optimal compatible audio stream from the same resource
    /// (or builds an explicit video-only / progressive pair), deterministically independent of input order.
    #[allow(clippy::too_many_arguments)]
    pub fn pair_for_video(
        catalog: &NormalizedFormatCatalog,
        video: &CatalogFormatEntry,
        audio_policy: &BestAudioPolicy,
        requested_container: Option<&OutputContainer>,
        explicit_video_only: bool,
        allow_transcode: bool,
        tools: &ToolCapabilitiesSnapshot,
    ) -> Result<StreamPair, V2Error> {
        validate_stable_format_id(&video.source_format_id)?;

        if video.resource_identity != catalog.resource_identity {
            return Err(V2Error::SecurityPolicyRejected(format!(
                "cross-resource pairing rejected: video belongs to '{}' but catalog belongs to '{}'",
                video.resource_identity, catalog.resource_identity
            )));
        }
        if video.drm_protected {
            return Err(V2Error::UnsupportedResource(
                "DRM-protected video stream cannot be paired or downloaded".to_string(),
            ));
        }
        if !video.has_video() {
            return Err(V2Error::InvalidTaskPlan(format!(
                "format '{}' does not carry a video stream",
                video.source_format_id
            )));
        }

        // Case 1: Progressive video+audio (already muxed in one stream, no HLS separate audio group required).
        let hls_requires_separate_group =
            video.source_kind == FormatSourceKind::HlsVariant && video.audio_group_id.is_some();
        if video.is_progressive() && !hls_requires_separate_group && !explicit_video_only {
            let target = requested_container.cloned().unwrap_or_else(|| {
                OutputContainerDecisionEngine::recommend_stream_copy_container(
                    video.video_codec_family(),
                    video.audio_codec_family(),
                    &video.container,
                )
            });
            let out = OutputContainerDecisionEngine::evaluate_video_output(
                video,
                None,
                &target,
                allow_transcode,
                tools,
            )?;
            if !out.decision.is_executable() {
                return Err(V2Error::InvalidTaskPlan(out.explanation));
            }
            return Ok(StreamPair {
                resource_identity: video.resource_identity.clone(),
                video_format_id: video.source_format_id.clone(),
                video_composite_key: video.composite_key.clone(),
                audio_format_id: None,
                audio_composite_key: None,
                video_quality_summary: summarize_video(video),
                audio_quality_summary: Some(summarize_audio(video)),
                audio_language: video.audio_language().map(ToString::to_string),
                source_protocol: video.protocol.clone(),
                output_container_candidate: out.final_container,
                requires_mux: false,
                processing_decision: out.decision,
                required_tools: out.processing_plan.required_tools,
                compatibility_status: if out.requires_transcode {
                    PairCompatibilityStatus::CompatibleRequiresTranscode
                } else {
                    PairCompatibilityStatus::CompatibleStreamCopy
                },
                combined_size: out.expected_size,
                is_progressive_source: true,
                explanation: format!(
                    "Progressive video+audio stream '{}' selected; no separate audio pairing required.",
                    video.source_format_id
                ),
            });
        }

        // Case 2: Explicit video-only output requested (`PAIR-07`).
        if explicit_video_only {
            let target = requested_container.cloned().unwrap_or_else(|| {
                OutputContainerDecisionEngine::recommend_stream_copy_container(
                    video.video_codec_family(),
                    None,
                    &video.container,
                )
            });
            let out = OutputContainerDecisionEngine::evaluate_video_output(
                video,
                None,
                &target,
                allow_transcode,
                tools,
            )?;
            if !out.decision.is_executable() {
                return Err(V2Error::InvalidTaskPlan(out.explanation));
            }
            return Ok(StreamPair {
                resource_identity: video.resource_identity.clone(),
                video_format_id: video.source_format_id.clone(),
                video_composite_key: video.composite_key.clone(),
                audio_format_id: None,
                audio_composite_key: None,
                video_quality_summary: summarize_video(video),
                audio_quality_summary: None,
                audio_language: None,
                source_protocol: video.protocol.clone(),
                output_container_candidate: out.final_container,
                requires_mux: false,
                processing_decision: out.decision,
                required_tools: out.processing_plan.required_tools,
                compatibility_status: PairCompatibilityStatus::VideoOnlyExplicit,
                combined_size: out.expected_size,
                is_progressive_source: false,
                explanation: format!(
                    "Explicit video-only output selected for '{}' (no audio track included by request).",
                    video.source_format_id
                ),
            });
        }

        // Case 3: Separate video + compatible audio partner from the SAME resource!
        let mut eligible_audio = filter_eligible_audio_partners(catalog, video);
        if eligible_audio.is_empty() {
            return Err(V2Error::InvalidTaskPlan(format!(
                "video-only stream '{}' has no compatible available audio partner (refusing to silently drop audio; request explicit video_only if intended)",
                video.source_format_id
            )));
        }

        // Pre-sort audio partners cheaply by stream-copy compatibility + audio policy BEFORE
        // allocating full OutputDecision/FFmpeg arg plans (preserves identical deterministic ranking!).
        let vcodec_opt = video.video_codec_family();
        eligible_audio.sort_by(|aa, ab| {
            let ca = cheap_pair_compat_rank(
                vcodec_opt,
                aa.audio_codec_family(),
                requested_container,
                &video.container,
            );
            let cb = cheap_pair_compat_rank(
                vcodec_opt,
                ab.audio_codec_family(),
                requested_container,
                &video.container,
            );
            ca.cmp(&cb)
                .then_with(|| compare_audio_candidates(aa, ab, audio_policy))
                .then_with(|| aa.composite_key.cmp(&ab.composite_key))
        });

        for audio in eligible_audio {
            if let Ok(pair) = Self::pair_explicit_entries(
                video,
                Some(audio),
                requested_container,
                allow_transcode,
                tools,
            ) {
                return Ok(pair);
            }
        }

        Err(V2Error::InvalidTaskPlan(format!(
            "no compatible video+audio codec/container pair exists for video '{}' under requested container {:?}",
            video.source_format_id, requested_container
        )))
    }

    /// Pairs explicit source stream IDs looked up inside `catalog` (`PAIR-06`, `SEC3-01`).
    pub fn pair_explicit_ids(
        catalog: &NormalizedFormatCatalog,
        video_format_id: &str,
        audio_format_id: Option<&str>,
        requested_container: Option<&OutputContainer>,
        allow_transcode: bool,
        tools: &ToolCapabilitiesSnapshot,
    ) -> Result<StreamPair, V2Error> {
        validate_stable_format_id(video_format_id)?;
        if let Some(aid) = audio_format_id {
            validate_stable_format_id(aid)?;
        }

        let video = catalog.find_by_source_id(video_format_id).ok_or_else(|| {
            V2Error::InvalidTaskPlan(format!(
                "selected video format_id '{}' was not found in catalog",
                video_format_id
            ))
        })?;

        let audio = match audio_format_id {
            Some(aid) => {
                let found = catalog.find_by_source_id(aid).ok_or_else(|| {
                    V2Error::InvalidTaskPlan(format!(
                        "selected audio format_id '{}' was not found in catalog",
                        aid
                    ))
                })?;
                Some(found)
            }
            None => None,
        };

        Self::pair_explicit_entries(video, audio, requested_container, allow_transcode, tools)
    }

    /// Strictly validates and pairs two explicit `CatalogFormatEntry` references, enforcing:
    /// - identical `resource_identity` (`PAIR-05`, `SEC3-05`),
    /// - DRM rejection (`PAIR-11`, `SEC3-10`),
    /// - HLS rendition group matching (`PAIR-08`),
    /// - DASH protocol compatibility (`PAIR-09`),
    /// - codec/container compatibility (`PAIR-04`, `PAIR-12`),
    /// - checked non-overflowing combined size estimation (`SEC3-08`).
    pub fn pair_explicit_entries(
        video: &CatalogFormatEntry,
        audio: Option<&CatalogFormatEntry>,
        requested_container: Option<&OutputContainer>,
        allow_transcode: bool,
        tools: &ToolCapabilitiesSnapshot,
    ) -> Result<StreamPair, V2Error> {
        validate_stable_format_id(&video.source_format_id)?;
        if !video.has_video() {
            return Err(V2Error::InvalidTaskPlan(format!(
                "entry '{}' is not a video stream",
                video.source_format_id
            )));
        }
        if video.drm_protected {
            return Err(V2Error::UnsupportedResource(
                "DRM-protected video stream rejected".to_string(),
            ));
        }
        if !video.availability.is_available() {
            return Err(V2Error::InvalidTaskPlan(format!(
                "video stream '{}' is not available ({:?})",
                video.source_format_id, video.availability
            )));
        }

        if let Some(a) = audio {
            validate_stable_format_id(&a.source_format_id)?;
            if !a.has_audio() {
                return Err(V2Error::InvalidTaskPlan(format!(
                    "entry '{}' is not an audio stream",
                    a.source_format_id
                )));
            }
            if a.drm_protected {
                return Err(V2Error::UnsupportedResource(
                    "DRM-protected audio stream rejected".to_string(),
                ));
            }
            if !a.availability.is_available() {
                return Err(V2Error::InvalidTaskPlan(format!(
                    "audio stream '{}' is not available ({:?})",
                    a.source_format_id, a.availability
                )));
            }
            // Enforce same-resource provenance (`PAIR-05` / `SEC3-05`).
            if video.resource_identity != a.resource_identity {
                return Err(V2Error::SecurityPolicyRejected(format!(
                    "cross-resource stream pairing rejected: video '{}' ({}) cannot pair with audio '{}' ({})",
                    video.source_format_id,
                    video.resource_identity,
                    a.source_format_id,
                    a.resource_identity
                )));
            }
            // Enforce HLS rendition group matching (`PAIR-08`).
            if video.source_kind == FormatSourceKind::HlsVariant {
                if let Some(ref expected_group) = video.audio_group_id {
                    if a.audio_group_id.as_deref() != Some(expected_group.as_str()) {
                        return Err(V2Error::InvalidTaskPlan(format!(
                            "incompatible HLS audio rendition group: variant '{}' requires group '{}' but audio '{}' has group {:?}",
                            video.source_format_id,
                            expected_group,
                            a.source_format_id,
                            a.audio_group_id
                        )));
                    }
                }
            }
            // Prevent mismatched HLS + DASH protocol pairing across incompatible manifest families.
            if (video.source_kind == FormatSourceKind::HlsVariant
                && a.source_kind == FormatSourceKind::DashRepresentation)
                || (video.source_kind == FormatSourceKind::DashRepresentation
                    && a.source_kind == FormatSourceKind::HlsAudioRendition)
            {
                return Err(V2Error::InvalidTaskPlan(
                    "cannot pair an HLS stream with a DASH representation".to_string(),
                ));
            }
        }

        let target_container = requested_container.cloned().unwrap_or_else(|| {
            OutputContainerDecisionEngine::recommend_stream_copy_container(
                video.video_codec_family(),
                audio
                    .and_then(|a| a.audio_codec_family())
                    .or_else(|| video.audio_codec_family()),
                &video.container,
            )
        });

        let decision = OutputContainerDecisionEngine::evaluate_video_output(
            video,
            audio,
            &target_container,
            allow_transcode,
            tools,
        )?;

        if !decision.decision.is_executable() {
            return Err(V2Error::InvalidTaskPlan(decision.explanation));
        }

        // Combined size check (never Exact when muxing/transcoding; checked arithmetic!).
        let combined_size = match audio {
            Some(a) => {
                if decision.requires_transcode {
                    ResourceSize::Unknown
                } else {
                    checked_combine_sizes(video.size, a.size, true)?
                }
            }
            None => decision.expected_size,
        };

        let compatibility_status = if audio.is_none() && video.is_video_only() {
            PairCompatibilityStatus::VideoOnlyExplicit
        } else if decision.requires_transcode {
            PairCompatibilityStatus::CompatibleRequiresTranscode
        } else {
            PairCompatibilityStatus::CompatibleStreamCopy
        };

        Ok(StreamPair {
            resource_identity: video.resource_identity.clone(),
            video_format_id: video.source_format_id.clone(),
            video_composite_key: video.composite_key.clone(),
            audio_format_id: audio.map(|a| a.source_format_id.clone()),
            audio_composite_key: audio.map(|a| a.composite_key.clone()),
            video_quality_summary: summarize_video(video),
            audio_quality_summary: audio
                .map(summarize_audio)
                .or_else(|| video.has_audio().then(|| summarize_audio(video))),
            audio_language: audio
                .and_then(|a| a.audio_language())
                .or_else(|| video.audio_language())
                .map(ToString::to_string),
            source_protocol: video.protocol.clone(),
            output_container_candidate: decision.final_container,
            requires_mux: decision.requires_mux,
            processing_decision: decision.decision,
            required_tools: decision.processing_plan.required_tools,
            compatibility_status,
            combined_size,
            is_progressive_source: audio.is_none() && video.is_progressive(),
            explanation: decision.explanation,
        })
    }
}

fn filter_eligible_audio_partners<'a>(
    catalog: &'a NormalizedFormatCatalog,
    video: &CatalogFormatEntry,
) -> Vec<&'a CatalogFormatEntry> {
    catalog
        .audio_only_entries()
        .filter(|a| {
            a.availability.is_available()
                && !a.drm_protected
                && a.resource_identity == video.resource_identity
                && a.audio_codec_family()
                    .map(|c| c.is_known_standard())
                    .unwrap_or(true)
        })
        .filter(|a| match video.source_kind {
            FormatSourceKind::HlsVariant => match video.audio_group_id.as_deref() {
                Some(group) => a.audio_group_id.as_deref() == Some(group),
                None => a.source_kind == FormatSourceKind::HlsAudioRendition,
            },
            FormatSourceKind::DashRepresentation => {
                a.source_kind == FormatSourceKind::DashRepresentation
            }
            _ => true,
        })
        .collect()
}

fn pick_best_video<'a>(
    candidates: &[&'a CatalogFormatEntry],
    policy: &BestVideoPolicy,
) -> &'a CatalogFormatEntry {
    let mut copy = candidates.to_vec();
    copy.sort_by(|a, b| compare_video_candidates(a, b, policy));
    copy[0]
}

fn pick_best_audio<'a>(
    candidates: &[&'a CatalogFormatEntry],
    policy: &BestAudioPolicy,
) -> &'a CatalogFormatEntry {
    let mut copy = candidates.to_vec();
    copy.sort_by(|a, b| compare_audio_candidates(a, b, policy));
    copy[0]
}

fn compare_video_candidates(
    a: &CatalogFormatEntry,
    b: &CatalogFormatEntry,
    policy: &BestVideoPolicy,
) -> Ordering {
    // 1. Stream-copy compatibility with preferred container (when configured).
    let a_copy = preferred_container_video_ok(a, policy);
    let b_copy = preferred_container_video_ok(b, policy);
    b_copy
        .cmp(&a_copy)
        // 2. Known standard codec over unknown codec.
        .then_with(|| {
            let a_known = a
                .video_codec_family()
                .map(|c| c.is_known_standard())
                .unwrap_or(false);
            let b_known = b
                .video_codec_family()
                .map(|c| c.is_known_standard())
                .unwrap_or(false);
            b_known.cmp(&a_known)
        })
        // 3. Actual source resolution height descending.
        .then_with(|| {
            b.video_height()
                .unwrap_or(0)
                .cmp(&a.video_height().unwrap_or(0))
        })
        // 4. FPS preference (up to 60fps bucket when prefer_high_fps_up_to_60 is enabled).
        .then_with(|| {
            fps_rank_bucket(b.video_fps(), policy.prefer_high_fps_up_to_60).cmp(&fps_rank_bucket(
                a.video_fps(),
                policy.prefer_high_fps_up_to_60,
            ))
        })
        // 5. Configured codec preference order (not universal assumption — policy driven!).
        .then_with(|| {
            codec_rank(a.video_codec_family(), &policy.codec_order)
                .cmp(&codec_rank(b.video_codec_family(), &policy.codec_order))
        })
        // 6. Prefer progressive over video-only only when resolution, FPS, and codec tie.
        .then_with(|| b.is_progressive().cmp(&a.is_progressive()))
        // 7. Reasonable bitrate band (avoid blindly preferring bloated bitrate outliers; prefer known bitrate over unknown).
        .then_with(|| {
            let a_has_br = a.video_bitrate_kbps().is_some();
            let b_has_br = b.video_bitrate_kbps().is_some();
            b_has_br.cmp(&a_has_br)
        })
        .then_with(|| {
            // Mild bitrate tie-break among equivalent codec+height+fps streams.
            quantize_opt_f64(b.video_bitrate_kbps()).cmp(&quantize_opt_f64(a.video_bitrate_kbps()))
        })
        // 8. Final deterministic tie-breakers: composite key then exact source_format_id.
        .then_with(|| a.composite_key.cmp(&b.composite_key))
        .then_with(|| a.source_format_id.cmp(&b.source_format_id))
}

fn compare_smallest_video(a: &CatalogFormatEntry, b: &CatalogFormatEntry) -> Ordering {
    let a_bytes = a.size.bytes().unwrap_or(u64::MAX);
    let b_bytes = b.size.bytes().unwrap_or(u64::MAX);
    a_bytes
        .cmp(&b_bytes)
        .then_with(|| {
            a.video_height()
                .unwrap_or(u32::MAX)
                .cmp(&b.video_height().unwrap_or(u32::MAX))
        })
        .then_with(|| {
            let a_br = a
                .video_bitrate_kbps()
                .map(|v| (v * 100.0) as u64)
                .unwrap_or(u64::MAX);
            let b_br = b
                .video_bitrate_kbps()
                .map(|v| (v * 100.0) as u64)
                .unwrap_or(u64::MAX);
            a_br.cmp(&b_br)
        })
        .then_with(|| a.composite_key.cmp(&b.composite_key))
}

fn compare_audio_candidates(
    a: &CatalogFormatEntry,
    b: &CatalogFormatEntry,
    policy: &BestAudioPolicy,
) -> Ordering {
    // 1. Language match tier (Exact=3, PrimarySubtag=2, Missing=1, Mismatch=0).
    let a_lang = language_match_tier(a.audio_language(), policy.preferred_language.as_deref());
    let b_lang = language_match_tier(b.audio_language(), policy.preferred_language.as_deref());
    b_lang
        .cmp(&a_lang)
        // 2. Avoid descriptive/commentary audio when normal track exists (Phase 4).
        .then_with(|| {
            if policy.avoid_descriptive_commentary {
                let a_norm = !a
                    .audio
                    .as_ref()
                    .map(|x| x.is_descriptive_commentary)
                    .unwrap_or(false);
                let b_norm = !b
                    .audio
                    .as_ref()
                    .map(|x| x.is_descriptive_commentary)
                    .unwrap_or(false);
                b_norm.cmp(&a_norm)
            } else {
                Ordering::Equal
            }
        })
        // 3. Source default audio flag (when no overriding language preference differs).
        .then_with(|| {
            if policy.prefer_source_default_track {
                let a_def = a.audio.as_ref().map(|x| x.is_default).unwrap_or(false);
                let b_def = b.audio.as_ref().map(|x| x.is_default).unwrap_or(false);
                b_def.cmp(&a_def)
            } else {
                Ordering::Equal
            }
        })
        // 4. Channel layout preference (`AUD-05`).
        .then_with(|| {
            channel_preference_score(b, policy.channel_preference)
                .cmp(&channel_preference_score(a, policy.channel_preference))
        })
        // 5. Preferred container stream-copy match when configured.
        .then_with(|| {
            let a_ok = policy
                .preferred_container
                .as_ref()
                .and_then(|c| {
                    a.audio_codec_family().map(|ac| {
                        OutputContainerDecisionEngine::is_audio_stream_copy_compatible(c, ac)
                    })
                })
                .unwrap_or(false);
            let b_ok = policy
                .preferred_container
                .as_ref()
                .and_then(|c| {
                    b.audio_codec_family().map(|ac| {
                        OutputContainerDecisionEngine::is_audio_stream_copy_compatible(c, ac)
                    })
                })
                .unwrap_or(false);
            b_ok.cmp(&a_ok)
        })
        // 6. Codec-aware perceptual quality tier (lossless > perceptual-weighted lossy, NOT raw kbps!).
        .then_with(|| audio_perceptual_score(b).cmp(&audio_perceptual_score(a)))
        // 7. Sample rate descending (e.g. 48000 Hz > 44100 Hz).
        .then_with(|| {
            let a_sr = a.audio.as_ref().and_then(|x| x.sample_rate_hz).unwrap_or(0);
            let b_sr = b.audio.as_ref().and_then(|x| x.sample_rate_hz).unwrap_or(0);
            b_sr.cmp(&a_sr)
        })
        // 8. Final deterministic tie-breakers.
        .then_with(|| a.composite_key.cmp(&b.composite_key))
        .then_with(|| a.source_format_id.cmp(&b.source_format_id))
}

fn audio_perceptual_score(entry: &CatalogFormatEntry) -> (u8, u64) {
    let codec = entry.audio_codec_family();
    let lossless_tier = if codec.map(|c| c.is_lossless()).unwrap_or(false) {
        2u8
    } else if codec.map(|c| c.is_known_standard()).unwrap_or(false) {
        1u8
    } else {
        0u8
    };
    let factor = codec
        .map(|c| c.perceptual_efficiency_factor())
        .unwrap_or(0.5);
    let base_kbps = entry.audio_bitrate_kbps().unwrap_or(96.0);
    let weighted = (base_kbps * factor * 100.0).round().min(u64::MAX as f64) as u64;
    (lossless_tier, weighted)
}

fn channel_preference_score(entry: &CatalogFormatEntry, pref: ChannelPreference) -> u8 {
    let ch = entry.audio.as_ref().and_then(|a| a.channels);
    match pref {
        ChannelPreference::PreserveBest => match ch {
            Some(c) if c >= 6 => 3,
            Some(2) => 2,
            Some(_) => 1,
            None => 0,
        },
        ChannelPreference::PreferStereo => match ch {
            Some(2) => 3,
            Some(c) if c >= 6 => 2,
            Some(_) => 1,
            None => 0,
        },
        ChannelPreference::PreferMultichannel => match ch {
            Some(c) if c >= 6 => 4,
            Some(c) if c > 2 => 3,
            Some(2) => 2,
            Some(_) => 1,
            None => 0,
        },
    }
}

/// Computes BCP-47 language match quality: Exact=3, PrimarySubtag=2, Missing=1, Mismatch=0.
pub fn language_match_tier(track_lang: Option<&str>, preferred: Option<&str>) -> u8 {
    let Some(pref) = preferred.map(str::trim).filter(|s| !s.is_empty()) else {
        return 1;
    };
    let Some(actual) = track_lang.map(str::trim).filter(|s| !s.is_empty()) else {
        return 1;
    };
    if actual.eq_ignore_ascii_case(pref) {
        return 3;
    }
    let pref_primary = pref.split(['-', '_']).next().unwrap_or(pref);
    let actual_primary = actual.split(['-', '_']).next().unwrap_or(actual);
    if actual_primary.eq_ignore_ascii_case(pref_primary) {
        2
    } else {
        0
    }
}

fn preferred_container_video_ok(entry: &CatalogFormatEntry, policy: &BestVideoPolicy) -> bool {
    if !policy.prefer_stream_copy_over_transcode {
        return true;
    }
    let Some(ref container) = policy.preferred_container else {
        return true;
    };
    entry
        .video_codec_family()
        .map(|vc| OutputContainerDecisionEngine::is_video_stream_copy_compatible(container, vc))
        .unwrap_or(false)
}

fn fps_rank_bucket(fps: Option<f64>, prefer_high_up_to_60: bool) -> u32 {
    let Some(f) = fps.filter(|v| v.is_finite() && *v > 0.0) else {
        return 0;
    };
    if prefer_high_up_to_60 {
        // Favor 60fps smoothly over 30fps without letting pathological >120fps distort ranking.
        (f.min(60.0) * 100.0).round() as u32
    } else {
        (f.min(30.0) * 100.0).round() as u32
    }
}

fn codec_rank(codec: Option<&VideoCodecFamily>, order: &[VideoCodecFamily]) -> usize {
    let Some(c) = codec else {
        return order.len() + 1;
    };
    order.iter().position(|o| o == c).unwrap_or(order.len())
}

fn cheap_pair_compat_rank(
    vcodec: Option<&VideoCodecFamily>,
    acodec: Option<&crate::v2::catalog::AudioCodecFamily>,
    requested_container: Option<&OutputContainer>,
    source_container: &str,
) -> u8 {
    let target = requested_container.cloned().unwrap_or_else(|| {
        OutputContainerDecisionEngine::recommend_stream_copy_container(
            vcodec,
            acodec,
            source_container,
        )
    });
    let v_ok = vcodec
        .map(|vc| OutputContainerDecisionEngine::is_video_stream_copy_compatible(&target, vc))
        .unwrap_or(false);
    let a_ok = acodec
        .map(|ac| OutputContainerDecisionEngine::is_audio_stream_copy_compatible(&target, ac))
        .unwrap_or(true);
    if v_ok && a_ok {
        0
    } else {
        1
    }
}

fn quantize_opt_f64(v: Option<f64>) -> u64 {
    match v {
        Some(n) if n.is_finite() && n > 0.0 => (n * 100.0).round().min(u64::MAX as f64) as u64,
        _ => 0,
    }
}

fn summarize_video(v: &CatalogFormatEntry) -> String {
    let res = v
        .video_height()
        .map(|h| format!("{}p", h))
        .unwrap_or_else(|| "unknown-res".to_string());
    let fps = v
        .video_fps()
        .map(|f| format!(" {:.0}fps", f))
        .unwrap_or_default();
    let codec = v
        .video_codec_family()
        .map(|c| format!(" {}", c.canonical_name()))
        .unwrap_or_default();
    format!("{}{}{}", res, fps, codec)
}

fn summarize_audio(a: &CatalogFormatEntry) -> String {
    let codec = a
        .audio_codec_family()
        .map(|c| c.canonical_name().to_string())
        .unwrap_or_else(|| "unknown-audio".to_string());
    let br = a
        .audio_bitrate_kbps()
        .map(|b| format!(" {:.0}kbps", b))
        .unwrap_or_default();
    let lang = a
        .audio_language()
        .map(|l| format!(" [{}]", l))
        .unwrap_or_default();
    format!("{}{}{}", codec, br, lang)
}

fn format_video_intent_label(intent: &VideoSelectionIntent) -> String {
    match intent {
        VideoSelectionIntent::BestQuality => "BestQuality".to_string(),
        VideoSelectionIntent::BestCompatible => "BestCompatible".to_string(),
        VideoSelectionIntent::PreferredResolution { height, exact } => {
            format!("{}p (exact={})", height, exact)
        }
        VideoSelectionIntent::PreferredCodec { codec, exact } => {
            format!("codec={} (exact={})", codec.canonical_name(), exact)
        }
        VideoSelectionIntent::PreferredFps { target_fps, exact } => {
            format!("{:.0}fps (exact={})", target_fps, exact)
        }
        VideoSelectionIntent::SmallestAvailable => "SmallestAvailable".to_string(),
        VideoSelectionIntent::ExactFormat { source_format_id } => {
            format!("exact_format={}", source_format_id)
        }
    }
}

fn format_audio_intent_label(intent: &AudioSelectionIntent) -> String {
    match intent {
        AudioSelectionIntent::BestAudio => "BestAudio".to_string(),
        AudioSelectionIntent::PreferredLanguage { language, required } => {
            format!("language={} (required={})", language, required)
        }
        AudioSelectionIntent::PreferredBitrateKbps { target_kbps, exact } => {
            format!("{:.0}kbps (exact={})", target_kbps, exact)
        }
        AudioSelectionIntent::OriginalAudio => "OriginalAudio".to_string(),
        AudioSelectionIntent::ExactFormat { source_format_id } => {
            format!("exact_audio_format={}", source_format_id)
        }
    }
}
