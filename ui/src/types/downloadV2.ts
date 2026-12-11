/**
 * Strictly typed mirror of Download System V2 Rust contracts (Gates 38.1–38.4).
 * Zero `any` propagation, zero enum string guessing, 100% aligned with Serde JSON serialization.
 */

export type AddDownloadUiPhase =
  | 'EMPTY'
  | 'URL_EDITING'
  | 'VALIDATING'
  | 'DISCOVERING'
  | 'DETECTED'
  | 'SELECTING_FORMAT'
  | 'PLANNING'
  | 'READY_TO_SUBMIT'
  | 'SUBMITTING'
  | 'QUEUED'
  | 'ERROR'
  | 'CANCELED';

export type SourceKind =
  | 'direct_http'
  | 'single_media'
  | 'playlist'
  | 'dynamic_mix_radio'
  | 'hls'
  | 'dash'
  | 'live_stream'
  | 'torrent'
  | 'unsupported';

export type MediaResourceKind =
  | 'direct_file'
  | 'single_video'
  | 'audio_resource'
  | 'playlist'
  | 'dynamic_mix_radio'
  | 'hls_stream'
  | 'dash_stream'
  | 'live_stream'
  | 'unsupported';

export type DiscoveryStatus =
  | 'ready'
  | 'requires_disambiguation'
  | 'cancelled'
  | 'failed'
  | 'unsupported';

export type DiscoveryStage =
  | 'INPUT_VALIDATION'
  | 'SOURCE_CLASSIFICATION'
  | 'CACHE_LOOKUP'
  | 'EXTRACTOR_SELECTION'
  | 'METADATA_EXTRACTION'
  | 'RESULT_NORMALIZATION'
  | 'CACHE_STORE'
  | 'READY';

export type DiscoveryCacheStatus =
  | 'hit'
  | 'miss'
  | 'stored'
  | 'bypassed'
  | 'not_cacheable'
  | 'version_invalidated'
  | 'corrupt_evicted';

export type PlaylistSelectionMode =
  | 'auto_safe'
  | 'single_video_only'
  | 'explicit_playlist_preview';

export type YoutubeListKind =
  | 'standard_playlist'
  | 'dynamic_mix_radio'
  | 'private_user_list'
  | 'unknown_list';

export type RecommendedInputAction =
  | 'DOWNLOAD_DIRECTLY'
  | 'DOWNLOAD_CURRENT_VIDEO'
  | 'PROMPT_VIDEO_OR_PLAYLIST'
  | 'INSPECT_PLAYLIST'
  | 'UNSUPPORTED';

export type LiveStatus = 'live_now' | 'upcoming' | 'ended' | 'vod' | 'unknown';

export type ResumeCapability =
  | 'byte_exact_range'
  | 'segment_checkpoint'
  | 'restart_only'
  | 'not_supported';

export type ExternalToolRequirement = 'yt_dlp' | 'ffmpeg' | 'ffprobe';

export type ToolTrustOrigin =
  | 'managed_verified'
  | 'bundled_verified'
  | 'rollback_verified'
  | 'system_untrusted'
  | 'missing';

export type CollisionPolicy = 'auto_rename' | 'overwrite' | 'fail';

export type FallbackPolicy = 'strict_prompt' | 'approved_preset';

export type TransferStrategy =
  | 'http_multi_chunk'
  | 'http_single_stream'
  | 'yt_dlp_managed'
  | 'hls_segmented'
  | 'dash_segmented'
  | 'live_capture'
  | 'bit_torrent';

export type OutputProfile =
  | 'video'
  | 'audio_extract'
  | 'direct_file'
  | 'live_capture'
  | 'torrent_payload';

export type ProcessingDecisionKind =
  | 'DIRECT_COPY'
  | 'MUX_STREAM_COPY'
  | 'REMUX_STREAM_COPY'
  | 'EXTRACT_AUDIO'
  | 'TRANSCODE_REQUIRED'
  | 'UNSUPPORTED';

export type ProcessingStepKind =
  | 'mux'
  | 'remux'
  | 'audio_extract'
  | 'subtitles'
  | 'metadata'
  | 'thumbnail'
  | 'ffprobe_verify'
  | 'atomic_publish';

export type VerificationMethod =
  | 'contiguous_chunks'
  | 'ffprobe_container'
  | 'size_only'
  | 'none'
  | { sha256_expected: string };

export type OutputContainer =
  | 'mp4'
  | 'mkv'
  | 'webm'
  | 'mp3'
  | 'm4a'
  | 'opus'
  | 'flac'
  | 'ts'
  | { raw_direct: string };

export type ResourceSize =
  | { accuracy: 'exact'; bytes: number }
  | { accuracy: 'estimated'; bytes: number }
  | { accuracy: 'unknown' };

export interface SourceIdentity {
  source_url: string;
  canonical_url: string;
  platform?: string | null;
  external_id?: string | null;
}

export interface YoutubeUrlContext {
  video_id?: string | null;
  playlist_id?: string | null;
  playlist_kind?: YoutubeListKind | null;
  is_shorts: boolean;
  is_live_path: boolean;
  is_mobile: boolean;
  start_time_secs?: number | null;
  start_radio: boolean;
  playlist_index?: number | null;
  recommended_action: RecommendedInputAction;
  requires_disambiguation: boolean;
  single_video_canonical_url?: string | null;
  playlist_canonical_url?: string | null;
}

export type InputAmbiguity =
  | { kind: 'none' }
  | {
      kind: 'video_and_playlist';
      video_id: string;
      playlist_id: string;
      video_canonical_url: string;
      playlist_canonical_url: string;
    };

export interface ValidatedDownloadInput {
  source_url: string;
  canonical_url: string;
  redacted_url: string;
  identity: SourceIdentity;
  preliminary_kind: SourceKind;
  recommended_action: RecommendedInputAction;
  ambiguity: InputAmbiguity;
  youtube?: YoutubeUrlContext | null;
  preserved_query_params?: Array<[string, string]>;
  is_direct_extension_hint: boolean;
  is_manifest_hint: boolean;
  live_hint_unconfirmed: boolean;
  has_stable_identity: boolean;
}

export type DiscoveryErrorCode =
  | 'invalid_url'
  | 'unsupported_protocol'
  | 'unsupported_website'
  | 'unsupported_media_type'
  | 'video_unavailable'
  | 'private_content'
  | 'authentication_required'
  | 'extractor_missing'
  | 'extractor_outdated_or_incompatible'
  | 'extractor_timeout'
  | 'user_cancellation'
  | 'network_timeout'
  | 'dns_failure'
  | 'ssrf_policy_rejection'
  | 'redirect_blocked'
  | 'manifest_oversized'
  | 'malformed_manifest'
  | 'playlist_expansion_limit'
  | 'cache_corruption'
  | 'tool_execution_failure';

export interface DiscoveryError {
  code: DiscoveryErrorCode;
  user_message: string;
  retryable: boolean;
  recovery_action: string;
  stage: DiscoveryStage;
}

export interface PlaylistPreviewItem {
  index: number;
  id: string;
  title: string;
  url: string;
  duration_secs?: number | null;
  uploader?: string | null;
  thumbnail_url?: string | null;
  available: boolean;
}

export interface PlaylistContextMetadata {
  playlist_id?: string | null;
  playlist_title?: string | null;
  is_dynamic_mix_radio: boolean;
  reported_item_count?: number | null;
  returned_item_count: number;
  max_items_limit: number;
  truncated: boolean;
  recommended_action: RecommendedInputAction;
  items?: PlaylistPreviewItem[];
}

export interface DiscoveryCapabilities {
  resume_capability: ResumeCapability;
  supports_format_selection: boolean;
  requires_external_tools?: ExternalToolRequirement[];
  can_download_directly: boolean;
  can_download_current_video_only: boolean;
  requires_user_disambiguation: boolean;
  drm_protected: boolean;
}

export interface SubtitleTrackInfo {
  language: string;
  name?: string | null;
  format?: string | null;
  is_auto_generated: boolean;
  is_default: boolean;
  uri?: string | null;
}

export interface NormalizedMediaFormat {
  format_id: string;
  format_note?: string | null;
  has_video: boolean;
  has_audio: boolean;
  width?: number | null;
  height?: number | null;
  resolution_label: string;
  fps?: number | null;
  vcodec?: string | null;
  acodec?: string | null;
  bitrate_kbps?: number | null;
  container: string;
  protocol: string;
  size: ResourceSize;
  audio_language?: string | null;
  audio_group_id?: string | null;
  available: boolean;
  unavailable_reason?: string | null;
  tool_dependencies?: ExternalToolRequirement[];
  requires_mux: boolean;
  resolved_uri?: string | null;
}

export interface DirectProbeMetadata {
  final_url: string;
  status_code: number;
  content_type?: string | null;
  content_length?: number | null;
  accept_ranges_bytes: boolean;
  suggested_filename?: string | null;
  etag?: string | null;
  last_modified?: string | null;
  size: ResourceSize;
  resume_capability: ResumeCapability;
  used_range_get_fallback: boolean;
  sniffed_media_kind?: string | null;
}

export interface DiscoveryMetadata {
  title?: string | null;
  media_id?: string | null;
  source_url: string;
  canonical_url: string;
  source_platform?: string | null;
  extractor_identity?: string | null;
  creator_uploader?: string | null;
  channel?: string | null;
  thumbnail_url?: string | null;
  duration_secs?: number | null;
  resource_kind: MediaResourceKind;
  live_status: LiveStatus;
  live_recording_available?: boolean | null;
  playlist_context?: PlaylistContextMetadata | null;
  playlist_item_count?: number | null;
  formats: NormalizedMediaFormat[];
  subtitles?: SubtitleTrackInfo[];
  audio_languages?: string[];
  estimated_size: ResourceSize;
  extracted_at: string;
  extractor_version?: string | null;
  direct_probe?: DirectProbeMetadata | null;
}

export interface DiscoveryResult {
  request_id: string;
  generation_id: number;
  session_key?: string | null;
  is_stale: boolean;
  status: DiscoveryStatus;
  source: SourceIdentity;
  resource_kind: MediaResourceKind;
  recommended_action: RecommendedInputAction;
  ambiguity: InputAmbiguity;
  metadata?: DiscoveryMetadata | null;
  formats: NormalizedMediaFormat[];
  playlist_context?: PlaylistContextMetadata | null;
  live_status: LiveStatus;
  cache_status: DiscoveryCacheStatus;
  capabilities: DiscoveryCapabilities;
  error?: DiscoveryError | null;
  stages_completed: DiscoveryStage[];
  elapsed_ms: number;
}

export interface StartDiscoveryV2Request {
  url: string;
  force_refresh?: boolean;
  session_key?: string;
  playlist_mode?: PlaylistSelectionMode;
  max_playlist_items?: number;
  timeout_ms?: number;
}

export interface ToolCapabilitiesSnapshot {
  yt_dlp_available: boolean;
  yt_dlp_trust: ToolTrustOrigin;
  yt_dlp_version?: string | null;
  ffmpeg_available: boolean;
  ffmpeg_trust: ToolTrustOrigin;
  ffmpeg_version?: string | null;
  ffprobe_available: boolean;
  ffprobe_trust: ToolTrustOrigin;
  ffprobe_version?: string | null;
  muxers: string[];
  encoders: string[];
  decoders: string[];
}

export type FormatSourceKind =
  | 'yt_dlp'
  | 'direct_http'
  | 'hls_variant'
  | 'hls_audio_rendition'
  | 'dash_representation'
  | 'live_stream';

export type FormatMediaKind =
  | 'progressive_video_audio'
  | 'video_only'
  | 'audio_only'
  | 'direct_payload'
  | 'unknown';

export type VideoCodecFamily =
  | 'av1'
  | 'vp9'
  | 'hevc'
  | 'h264'
  | 'vp8'
  | 'mpeg4'
  | 'theora'
  | { unknown: string };

export type AudioCodecFamily =
  | 'flac'
  | 'alac'
  | 'pcm'
  | 'opus'
  | 'aac'
  | 'vorbis'
  | 'eac3'
  | 'ac3'
  | 'mp3'
  | { unknown: string };

export type DynamicRange = 'sdr' | 'hdr10' | 'hdr10_plus' | 'hlg' | 'dolby_vision';

export type FormatAvailability =
  | { status: 'available' }
  | { status: 'requires_tool'; missing_tools: ExternalToolRequirement[]; reason: string }
  | { status: 'unavailable'; reason: string }
  | { status: 'unsupported'; reason: string };

export interface CatalogVideoMetadata {
  width?: number | null;
  height?: number | null;
  display_resolution?: string | null;
  fps?: number | null;
  raw_vcodec?: string | null;
  vcodec_family?: VideoCodecFamily | null;
  pixel_format?: string | null;
  dynamic_range?: DynamicRange | null;
  video_bitrate_kbps?: number | null;
}

export interface CatalogAudioMetadata {
  raw_acodec?: string | null;
  acodec_family?: AudioCodecFamily | null;
  audio_bitrate_kbps?: number | null;
  sample_rate_hz?: number | null;
  channels?: number | null;
  channel_layout?: string | null;
  language?: string | null;
  is_descriptive_commentary: boolean;
  is_default: boolean;
}

export interface CatalogFormatEntry {
  source_format_id: string;
  composite_key: string;
  resource_identity: string;
  source_kind: FormatSourceKind;
  extractor: string;
  media_kind: FormatMediaKind;
  container: string;
  protocol: string;
  video?: CatalogVideoMetadata | null;
  audio?: CatalogAudioMetadata | null;
  total_bitrate_kbps?: number | null;
  size: ResourceSize;
  audio_group_id?: string | null;
  availability: FormatAvailability;
  drm_protected: boolean;
  auth_required: boolean;
  expired: boolean;
  resume_capability: ResumeCapability;
  tool_dependencies?: ExternalToolRequirement[];
  format_note?: string | null;
}

export interface CatalogNormalizationStats {
  input_count: number;
  accepted_count: number;
  rejected_malformed_count: number;
  deduplicated_count: number;
  truncated_by_bound: boolean;
  drm_count: number;
  unavailable_count: number;
  requires_tool_count: number;
}

export interface NormalizedFormatCatalog {
  schema_version: number;
  resource_identity: string;
  source: SourceIdentity;
  resource_kind: MediaResourceKind;
  live_status: LiveStatus;
  title?: string | null;
  duration_secs?: number | null;
  extracted_at: string;
  extractor_version?: string | null;
  drm_protected: boolean;
  formats: CatalogFormatEntry[];
  subtitles?: SubtitleTrackInfo[];
  audio_languages?: string[];
  stats: CatalogNormalizationStats;
}

export type VideoSelectionIntent =
  | { intent: 'best_quality' }
  | { intent: 'best_compatible' }
  | { intent: 'preferred_resolution'; height: number; exact: boolean }
  | { intent: 'preferred_codec'; codec: VideoCodecFamily; exact: boolean }
  | { intent: 'preferred_fps'; target_fps: number; exact: boolean }
  | { intent: 'smallest_available' }
  | { intent: 'exact_format'; source_format_id: string };

export type AudioSelectionIntent =
  | { intent: 'best_audio' }
  | { intent: 'preferred_language'; language: string; required: boolean }
  | { intent: 'preferred_bitrate_kbps'; target_kbps: number; exact: boolean }
  | { intent: 'original_audio' }
  | { intent: 'exact_format'; source_format_id: string };

export type AudioExtractionProfile =
  | { profile: 'original_audio' }
  | { profile: 'm4a'; target_bitrate_kbps?: number | null }
  | { profile: 'mp3'; target_bitrate_kbps: number }
  | { profile: 'opus'; target_bitrate_kbps: number }
  | { profile: 'flac' };

export type FormatSelectionMode =
  | {
      mode: 'video';
      video_intent: VideoSelectionIntent;
      explicit_audio_format_id?: string | null;
      requested_container?: OutputContainer | null;
      video_only?: boolean;
      allow_transcode?: boolean;
    }
  | {
      mode: 'audio_extract';
      audio_intent: AudioSelectionIntent;
      profile: AudioExtractionProfile;
      allow_transcode?: boolean;
    }
  | { mode: 'direct_file' };

export type MissingLanguagePolicy = 'accept_as_fallback' | 'reject_if_language_required';
export type ChannelPreference = 'preserve_best' | 'prefer_stereo' | 'prefer_multichannel';

export interface BestVideoPolicy {
  max_height?: number | null;
  prefer_high_fps_up_to_60: boolean;
  prefer_stream_copy_over_transcode: boolean;
  codec_order: VideoCodecFamily[];
  preferred_container?: OutputContainer | null;
  allow_transcode: boolean;
  allow_video_only: boolean;
}

export interface BestAudioPolicy {
  preferred_language?: string | null;
  missing_language_policy: MissingLanguagePolicy;
  avoid_descriptive_commentary: boolean;
  prefer_source_default_track: boolean;
  channel_preference: ChannelPreference;
  preferred_container?: OutputContainer | null;
}

export interface FormatSelectionPolicy {
  best_video: BestVideoPolicy;
  best_audio: BestAudioPolicy;
  fallback_policy: FallbackPolicy;
  approved_fallback_nearest_lower_resolution?: boolean;
  approved_fallback_relaxed_fps_or_codec?: boolean;
}

export interface RetryPolicy {
  max_retries: number;
  initial_backoff_ms: number;
  max_backoff_ms: number;
  honor_retry_after: boolean;
}

export interface FormatSelectionRequest {
  task_id: string;
  mode: FormatSelectionMode;
  policy: FormatSelectionPolicy;
  destination_root: string;
  staging_root: string;
  preferred_filename?: string | null;
  collision_policy: CollisionPolicy;
  existing_destination_filenames?: string[];
  max_connections?: number | null;
  retry_policy: RetryPolicy;
  scheduled_at?: string | null;
  allow_current_video_for_mix?: boolean;
}

export interface FormatSelection {
  video_format_id?: string | null;
  audio_format_id?: string | null;
  video_codec?: string | null;
  audio_codec?: string | null;
  video_stream_url?: string | null;
  audio_stream_url?: string | null;
  container: OutputContainer;
  requires_mux: boolean;
  requires_transcode: boolean;
  expected_size: ResourceSize;
  fallback_policy: FallbackPolicy;
}

export interface OutputPlan {
  destination_root: string;
  final_filename: string;
  temp_path: string;
  container: OutputContainer;
  collision_policy: CollisionPolicy;
  processing_steps: ProcessingStepKind[];
  verification_method: VerificationMethod;
}

export interface TaskPlan {
  plan_version: number;
  task_id: string;
  source: SourceIdentity;
  source_kind: SourceKind;
  output_profile: OutputProfile;
  format_selection: FormatSelection;
  required_tools: ExternalToolRequirement[];
  transfer_strategy: TransferStrategy;
  output_plan: OutputPlan;
  max_connections: number;
  retry_policy: RetryPolicy;
  resume_capability: ResumeCapability;
  created_at: string;
  scheduled_at?: string | null;
}

export type SelectionOrigin = 'user_explicit' | 'policy_recommended' | 'approved_fallback';

export type PairCompatibilityStatus =
  | 'compatible_stream_copy'
  | 'compatible_requires_transcode'
  | 'video_only_explicit'
  | 'incompatible';

export interface StreamPair {
  resource_identity: string;
  video_format_id: string;
  video_composite_key: string;
  audio_format_id?: string | null;
  audio_composite_key?: string | null;
  video_quality_summary: string;
  audio_quality_summary?: string | null;
  audio_language?: string | null;
  source_protocol: string;
  output_container_candidate: OutputContainer;
  requires_mux: boolean;
  processing_decision: ProcessingDecisionKind;
  required_tools: ExternalToolRequirement[];
  compatibility_status: PairCompatibilityStatus;
  combined_size: ResourceSize;
  is_progressive_source: boolean;
  explanation: string;
}

export interface MediaProcessingPlan {
  selected_video_format_id?: string | null;
  selected_audio_format_id?: string | null;
  output_container: OutputContainer;
  decision: ProcessingDecisionKind;
  required_tools: ExternalToolRequirement[];
  required_muxer?: string | null;
  required_video_encoder?: string | null;
  required_audio_encoder?: string | null;
  expected_stages: ProcessingStepKind[];
  ffmpeg_arg_template?: string[];
  failure_conditions?: string[];
  verification_method: VerificationMethod;
  executable_with_current_tools: boolean;
}

export interface OutputDecision {
  requested_container: OutputContainer;
  final_container: OutputContainer;
  decision: ProcessingDecisionKind;
  stream_copy_feasible: boolean;
  requires_mux: boolean;
  requires_transcode: boolean;
  expected_size: ResourceSize;
  processing_plan: MediaProcessingPlan;
  explanation: string;
  warning?: string | null;
}

export interface AudioExtractionPlan {
  profile: AudioExtractionProfile;
  source_format_id: string;
  source_codec?: AudioCodecFamily | null;
  source_bitrate_kbps?: number | null;
  requested_output_bitrate_kbps?: number | null;
  output_container: OutputContainer;
  output_extension: string;
  decision: ProcessingDecisionKind;
  source_was_lossy: boolean;
  claims_lossless_source_quality: boolean;
  lossy_to_lossless_warning?: string | null;
  estimated_output_size: ResourceSize;
  processing_plan: MediaProcessingPlan;
  explanation: string;
}

export interface SelectionExplanation {
  policy_summary: string;
  user_requested: string;
  used_approved_fallback: boolean;
  decision_steps: string[];
  tie_breaker_applied: string;
}

export interface StreamFingerprint {
  source_format_id: string;
  composite_key: string;
  resource_identity: string;
  container: string;
  width?: number | null;
  height?: number | null;
  fps?: number | null;
  vcodec?: VideoCodecFamily | null;
  acodec?: AudioCodecFamily | null;
  audio_language?: string | null;
  size: ResourceSize;
}

export interface StreamSelectionFingerprint {
  resource_identity: string;
  captured_at: string;
  video?: StreamFingerprint | null;
  audio?: StreamFingerprint | null;
}

export interface ValidatedSelectionPlan {
  selection_schema_version: number;
  task_plan: TaskPlan;
  selection_origin: SelectionOrigin;
  stream_pair?: StreamPair | null;
  output_decision?: OutputDecision | null;
  audio_extraction?: AudioExtractionPlan | null;
  processing_plan: MediaProcessingPlan;
  explanation: SelectionExplanation;
  fingerprint: StreamSelectionFingerprint;
  will_overwrite_existing: boolean;
}

export interface AlternativeOption {
  source_format_id: string;
  composite_key: string;
  height?: number | null;
  fps?: number | null;
  vcodec?: string | null;
  acodec?: string | null;
  language?: string | null;
  container: string;
  size: ResourceSize;
}

export interface ExactSelectionUnavailable {
  requested: string;
  reason: string;
  fallback_permitted: boolean;
  available_alternatives: AlternativeOption[];
}

export type FormatSelectionResult =
  | ({ outcome: 'selected' } & ValidatedSelectionPlan)
  | ({ outcome: 'selection_unavailable' } & ExactSelectionUnavailable)
  | { outcome: 'unsupported'; reason: string };

export type RuntimeExecutionCapability =
  | 'EXECUTABLE_NOW'
  | 'QUEUEABLE_FOR_SUPPORTED_RUNTIME'
  | 'REQUIRES_FUTURE_ENGINE'
  | 'REQUIRES_TOOL'
  | 'UNSUPPORTED';

export interface RuntimeExecutionAssessment {
  capability: RuntimeExecutionCapability;
  can_start_now: boolean;
  can_queue: boolean;
  can_schedule: boolean;
  supports_custom_connections: boolean;
  max_supported_connections: number;
  runtime_adapter?: string | null;
  target_gate?: string | null;
  missing_tools?: ExternalToolRequirement[];
  reason: string;
}

export interface FormatPlanWithCapability {
  result: FormatSelectionResult;
  execution: RuntimeExecutionAssessment;
}

export interface SubmitDirectDownloadV2Request {
  url: string;
  destination?: string | null;
  filename?: string | null;
  priority?: 'high' | 'normal' | 'low';
  max_connections?: number | null;
  start_immediately: boolean;
  scheduled_at?: string | null;
}

export interface SubmitPlannedDownloadV2Request {
  plan: TaskPlan;
  destination?: string | null;
  filename?: string | null;
  priority?: 'high' | 'normal' | 'low';
  max_connections?: number | null;
  start_immediately: boolean;
  scheduled_at?: string | null;
  video_stream_url?: string | null;
  audio_stream_url?: string | null;
}

export function formatOutputContainerExtension(container: OutputContainer): string {
  if (typeof container === 'string') return container;
  return container.raw_direct;
}

export function formatVideoCodecLabel(codec?: VideoCodecFamily | null): string {
  if (!codec) return 'Unknown';
  if (typeof codec !== 'string') return codec.unknown.toUpperCase();
  switch (codec) {
    case 'av1':
      return 'AV1';
    case 'vp9':
      return 'VP9';
    case 'hevc':
      return 'HEVC';
    case 'h264':
      return 'H.264';
    case 'vp8':
      return 'VP8';
    case 'mpeg4':
      return 'MPEG-4';
    case 'theora':
      return 'Theora';
  }
}

export function formatAudioCodecLabel(codec?: AudioCodecFamily | null): string {
  if (!codec) return 'Unknown';
  if (typeof codec !== 'string') return codec.unknown.toUpperCase();
  switch (codec) {
    case 'flac':
      return 'FLAC';
    case 'alac':
      return 'ALAC';
    case 'pcm':
      return 'PCM';
    case 'opus':
      return 'Opus';
    case 'aac':
      return 'AAC';
    case 'vorbis':
      return 'Vorbis';
    case 'eac3':
      return 'E-AC-3';
    case 'ac3':
      return 'AC-3';
    case 'mp3':
      return 'MP3';
  }
}

/** Honest byte formatter matching Gate 38.4 Phase 9 display rules (`150 MB`, `About 150 MB`, `Unknown size`). */
export function formatBytesExact(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return 'Unknown size';
  if (bytes >= 1_000_000_000) return `${(bytes / 1_000_000_000).toFixed(2)} GB`;
  if (bytes >= 1_000_000) return `${(bytes / 1_000_000).toFixed(1)} MB`;
  if (bytes >= 1_000) return `${Math.round(bytes / 1_000)} KB`;
  return `${Math.round(bytes)} B`;
}

export function formatResourceSizeLabel(size?: ResourceSize | null): string {
  if (!size || size.accuracy === 'unknown') return 'Unknown size';
  if (!Number.isFinite(size.bytes) || size.bytes <= 0) return 'Unknown size';
  const formatted = formatBytesExact(size.bytes);
  return size.accuracy === 'exact' ? formatted : `About ${formatted}`;
}

export function formatDurationHonest(seconds?: number | null): string {
  if (seconds == null || !Number.isFinite(seconds) || seconds <= 0) {
    return 'Unknown duration';
  }
  const total = Math.floor(seconds);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (h > 0) {
    return `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
  }
  return `${m}:${String(s).padStart(2, '0')}`;
}

export function defaultFormatSelectionPolicy(): FormatSelectionPolicy {
  return {
    best_video: {
      max_height: null,
      prefer_high_fps_up_to_60: true,
      prefer_stream_copy_over_transcode: true,
      codec_order: ['vp9', 'av1', 'h264', 'hevc', 'vp8', 'mpeg4'],
      preferred_container: null,
      allow_transcode: false,
      allow_video_only: false,
    },
    best_audio: {
      preferred_language: null,
      missing_language_policy: 'accept_as_fallback',
      avoid_descriptive_commentary: true,
      prefer_source_default_track: true,
      channel_preference: 'preserve_best',
      preferred_container: null,
    },
    fallback_policy: 'strict_prompt',
    approved_fallback_nearest_lower_resolution: false,
    approved_fallback_relaxed_fps_or_codec: false,
  };
}

export function defaultRetryPolicy(): RetryPolicy {
  return {
    max_retries: 5,
    initial_backoff_ms: 1000,
    max_backoff_ms: 60000,
    honor_retry_after: true,
  };
}

/** Authoritative 14-stage task lifecycle vocabulary (Gate 38.0 / Gate 38.7). */
export type TaskStage =
  | 'CREATED'
  | 'DISCOVERING'
  | 'READY'
  | 'QUEUED'
  | 'RESOLVING'
  | 'DOWNLOADING'
  | 'PAUSED'
  | 'RETRY_WAIT'
  | 'PROCESSING'
  | 'VERIFYING'
  | 'FINALIZING'
  | 'COMPLETED'
  | 'FAILED'
  | 'CANCELED';

/** Sub-status within the current TaskStage. */
export type StageStatus = 'active' | 'waiting' | 'stalled' | 'succeeding' | 'failing';

/** Serialized FailureInfo contract from Rust backend. */
export interface FailureInfoV2 {
  category: string;
  code: string;
  user_message: string;
  retryable: boolean;
  failed_in_stage?: TaskStage | null;
  sanitized_context?: string | null;
  occurred_at: string;
}

/** Strictly typed mirror of Download System V2 real-time progress events. */
export interface TaskProgressEventV2 {
  event_version: number;
  task_id: string;
  run_id: number;
  seq: number;
  stage: TaskStage;
  stage_status: StageStatus;
  stage_label: string;
  timestamp_ms: number;
  downloaded_bytes: number;
  total_bytes: number | null;
  instantaneous_bps: number;
  smoothed_bps: number;
  eta_seconds: number | null;
  completed_units?: number | null;
  total_units?: number | null;
  retry_count: number;
  max_retries: number;
  processing_percent?: number | null;
  overall_percent?: number | null;
  error?: FailureInfoV2 | null;
}

/** Authoritative per-task snapshot returned by get_tasks_snapshot_v2 for resync. */
export interface TaskSnapshotV2 {
  task_id: string;
  filename: string;
  stage: TaskStage;
  stage_label: string;
  run_id: number;
  seq: number;
  downloaded_bytes: number;
  total_bytes: number | null;
  speed_bps: number;
  eta_seconds: number | null;
  is_resumable: boolean;
  processing_percent?: number | null;
  overall_percent?: number | null;
  error_message?: string | null;
  created_at: string;
  updated_at: string;
}
