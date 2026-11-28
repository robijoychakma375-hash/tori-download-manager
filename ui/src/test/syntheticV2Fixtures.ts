/**
 * Synthetic, privacy-safe fixtures matching exact Rust Serde JSON structures for:
 * - Vitest automated unit/component tests (UI-01..UI-30 & Phase 24 UI benchmarks)
 * - Development-only local Playwright visual QA screenshots (Phase 23)
 *
 * ZERO personal URLs, ZERO OS usernames, ZERO real user downloads, ZERO credentials.
 */

import type { DownloadJob } from '../types';
import type {
  CatalogFormatEntry,
  DiscoveryResult,
  FormatPlanWithCapability,
  FormatSelectionRequest,
  NormalizedFormatCatalog,
  RuntimeExecutionAssessment,
  ToolCapabilitiesSnapshot,
  ValidatedDownloadInput,
  ValidatedSelectionPlan,
  TaskSnapshotV2,
} from '../types/downloadV2';
import { formatOutputContainerExtension } from '../types/downloadV2';
import type { DownloadV2IpcClient } from '../ipc/tauriClient';

// Tiny 1x1 solid indigo PNG data URI (purely synthetic, zero network fetch)
export const SYNTHETIC_PNG_THUMB_DATA_URI =
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==';

export const SYNTHETIC_TOOLS_VERIFIED: ToolCapabilitiesSnapshot = {
  yt_dlp_available: true,
  yt_dlp_trust: 'bundled_verified',
  yt_dlp_version: '2026.08.31',
  ffmpeg_available: true,
  ffmpeg_trust: 'bundled_verified',
  ffmpeg_version: 'N-126374-g089a48eb36-20260831',
  ffprobe_available: true,
  ffprobe_trust: 'bundled_verified',
  ffprobe_version: 'N-126374-g089a48eb36-20260831',
  muxers: ['mp4', 'matroska', 'webm', 'ipod', 'mp3', 'opus', 'ogg', 'flac', 'mpegts'],
  encoders: ['libmp3lame', 'aac', 'libopus', 'flac', 'libx264', 'libvpx-vp9', 'libaom-av1'],
  decoders: ['h264', 'hevc', 'vp8', 'vp9', 'av1', 'aac', 'opus', 'mp3', 'vorbis', 'flac'],
};

export function createSyntheticVideoFormats(count?: number): CatalogFormatEntry[] {
  const base: CatalogFormatEntry[] = [
    {
      source_format_id: '401',
      composite_key: 'yt_dlp:401:mp4',
      resource_identity: 'yt:synthetic001',
      source_kind: 'yt_dlp',
      extractor: 'youtube',
      media_kind: 'video_only',
      container: 'mp4',
      protocol: 'https',
      video: {
        width: 3840,
        height: 2160,
        display_resolution: '2160p',
        fps: 60,
        raw_vcodec: 'av01.0.13M.08',
        vcodec_family: 'av1',
        dynamic_range: 'hdr10',
        video_bitrate_kbps: 14200,
      },
      audio: null,
      total_bitrate_kbps: 14200,
      size: { accuracy: 'estimated', bytes: 412_000_000 },
      availability: { status: 'available' },
      drm_protected: false,
      auth_required: false,
      expired: false,
      resume_capability: 'segment_checkpoint',
      tool_dependencies: ['yt_dlp', 'ffmpeg'],
    },
    {
      source_format_id: '248',
      composite_key: 'yt_dlp:248:webm',
      resource_identity: 'yt:synthetic001',
      source_kind: 'yt_dlp',
      extractor: 'youtube',
      media_kind: 'video_only',
      container: 'webm',
      protocol: 'https',
      video: {
        width: 1920,
        height: 1080,
        display_resolution: '1080p',
        fps: 60,
        raw_vcodec: 'vp9',
        vcodec_family: 'vp9',
        dynamic_range: 'sdr',
        video_bitrate_kbps: 4800,
      },
      audio: null,
      total_bitrate_kbps: 4800,
      size: { accuracy: 'exact', bytes: 150_000_000 },
      availability: { status: 'available' },
      drm_protected: false,
      auth_required: false,
      expired: false,
      resume_capability: 'segment_checkpoint',
      tool_dependencies: ['yt_dlp', 'ffmpeg'],
    },
    {
      source_format_id: '137',
      composite_key: 'yt_dlp:137:mp4',
      resource_identity: 'yt:synthetic001',
      source_kind: 'yt_dlp',
      extractor: 'youtube',
      media_kind: 'video_only',
      container: 'mp4',
      protocol: 'https',
      video: {
        width: 1920,
        height: 1080,
        display_resolution: '1080p',
        fps: 30,
        raw_vcodec: 'avc1.640028',
        vcodec_family: 'h264',
        dynamic_range: 'sdr',
        video_bitrate_kbps: 3600,
      },
      audio: null,
      total_bitrate_kbps: 3600,
      size: { accuracy: 'exact', bytes: 118_500_000 },
      availability: { status: 'available' },
      drm_protected: false,
      auth_required: false,
      expired: false,
      resume_capability: 'segment_checkpoint',
      tool_dependencies: ['yt_dlp', 'ffmpeg'],
    },
    {
      source_format_id: '22',
      composite_key: 'yt_dlp:22:mp4',
      resource_identity: 'yt:synthetic001',
      source_kind: 'yt_dlp',
      extractor: 'youtube',
      media_kind: 'progressive_video_audio',
      container: 'mp4',
      protocol: 'https',
      video: {
        width: 1280,
        height: 720,
        display_resolution: '720p',
        fps: 30,
        raw_vcodec: 'avc1.64001F',
        vcodec_family: 'h264',
        dynamic_range: 'sdr',
        video_bitrate_kbps: 1850,
      },
      audio: {
        raw_acodec: 'mp4a.40.2',
        acodec_family: 'aac',
        audio_bitrate_kbps: 128,
        channels: 2,
        channel_layout: 'stereo',
        language: 'en',
        is_descriptive_commentary: false,
        is_default: true,
      },
      total_bitrate_kbps: 1978,
      size: { accuracy: 'exact', bytes: 64_200_000 },
      availability: { status: 'available' },
      drm_protected: false,
      auth_required: false,
      expired: false,
      resume_capability: 'segment_checkpoint',
      tool_dependencies: ['yt_dlp'],
    },
    {
      source_format_id: '251',
      composite_key: 'yt_dlp:251:webm',
      resource_identity: 'yt:synthetic001',
      source_kind: 'yt_dlp',
      extractor: 'youtube',
      media_kind: 'audio_only',
      container: 'webm',
      protocol: 'https',
      video: null,
      audio: {
        raw_acodec: 'opus',
        acodec_family: 'opus',
        audio_bitrate_kbps: 160,
        sample_rate_hz: 48000,
        channels: 2,
        channel_layout: 'stereo',
        language: 'en',
        is_descriptive_commentary: false,
        is_default: true,
      },
      total_bitrate_kbps: 160,
      size: { accuracy: 'exact', bytes: 7_400_000 },
      availability: { status: 'available' },
      drm_protected: false,
      auth_required: false,
      expired: false,
      resume_capability: 'segment_checkpoint',
      tool_dependencies: ['yt_dlp'],
    },
    {
      source_format_id: '140',
      composite_key: 'yt_dlp:140:m4a',
      resource_identity: 'yt:synthetic001',
      source_kind: 'yt_dlp',
      extractor: 'youtube',
      media_kind: 'audio_only',
      container: 'm4a',
      protocol: 'https',
      video: null,
      audio: {
        raw_acodec: 'mp4a.40.2',
        acodec_family: 'aac',
        audio_bitrate_kbps: 128,
        sample_rate_hz: 44100,
        channels: 2,
        channel_layout: 'stereo',
        language: 'es',
        is_descriptive_commentary: false,
        is_default: false,
      },
      total_bitrate_kbps: 128,
      size: { accuracy: 'estimated', bytes: 5_900_000 },
      availability: { status: 'available' },
      drm_protected: false,
      auth_required: false,
      expired: false,
      resume_capability: 'segment_checkpoint',
      tool_dependencies: ['yt_dlp'],
    },
    {
      source_format_id: '140-drc',
      composite_key: 'yt_dlp:140-drc:m4a',
      resource_identity: 'yt:synthetic001',
      source_kind: 'yt_dlp',
      extractor: 'youtube',
      media_kind: 'audio_only',
      container: 'm4a',
      protocol: 'https',
      video: null,
      audio: {
        raw_acodec: 'mp4a.40.2',
        acodec_family: 'aac',
        audio_bitrate_kbps: 128,
        sample_rate_hz: 44100,
        channels: 2,
        channel_layout: 'stereo',
        language: 'en-desc',
        is_descriptive_commentary: true,
        is_default: false,
      },
      total_bitrate_kbps: 128,
      size: { accuracy: 'unknown' },
      availability: { status: 'available' },
      drm_protected: false,
      auth_required: false,
      expired: false,
      resume_capability: 'segment_checkpoint',
      tool_dependencies: ['yt_dlp'],
    },
  ];

  if (!count || count <= base.length) return base;

  const extra: CatalogFormatEntry[] = [...base];
  for (let i = base.length; i < count; i++) {
    const height = [2160, 1440, 1080, 720, 480, 360][i % 6] ?? 720;
    const fps = i % 2 === 0 ? 60 : 30;
    extra.push({
      source_format_id: `syn_${i}`,
      composite_key: `yt_dlp:syn_${i}:mp4`,
      resource_identity: 'yt:synthetic001',
      source_kind: 'yt_dlp',
      extractor: 'youtube',
      media_kind: 'video_only',
      container: 'mp4',
      protocol: 'https',
      video: {
        width: Math.round((height * 16) / 9),
        height,
        display_resolution: `${height}p`,
        fps,
        raw_vcodec: 'avc1.640028',
        vcodec_family: 'h264',
        video_bitrate_kbps: height * 2,
      },
      audio: null,
      total_bitrate_kbps: height * 2,
      size: { accuracy: 'estimated', bytes: height * 50_000 },
      availability: { status: 'available' },
      drm_protected: false,
      auth_required: false,
      expired: false,
      resume_capability: 'segment_checkpoint',
      tool_dependencies: ['yt_dlp', 'ffmpeg'],
    });
  }
  return extra;
}

export function createSyntheticVideoDiscovery(overrides?: {
  url?: string;
  title?: string | null;
  duration?: number | null;
  resourceKind?: DiscoveryResult['resource_kind'];
}): DiscoveryResult {
  const url = overrides?.url ?? 'https://www.youtube.com/watch?v=aqz-KE-bpKQ';
  const kind = overrides?.resourceKind ?? 'single_video';
  return {
    request_id: 'req-synthetic-vid-1',
    generation_id: 1,
    is_stale: false,
    status: 'ready',
    source: {
      source_url: url,
      canonical_url: 'https://www.youtube.com/watch?v=aqz-KE-bpKQ',
      platform: 'youtube',
      external_id: 'aqz-KE-bpKQ',
    },
    resource_kind: kind,
    recommended_action: kind === 'dynamic_mix_radio' ? 'DOWNLOAD_CURRENT_VIDEO' : 'DOWNLOAD_DIRECTLY',
    ambiguity: { kind: 'none' },
    metadata: {
      title:
        overrides?.title === undefined
          ? 'Big Buck Bunny 60fps 4K — Open Source Blender Short Film'
          : overrides.title,
      media_id: 'aqz-KE-bpKQ',
      source_url: url,
      canonical_url: 'https://www.youtube.com/watch?v=aqz-KE-bpKQ',
      source_platform: 'YouTube',
      extractor_identity: 'youtube',
      creator_uploader: 'Blender Foundation',
      channel: 'Blender Foundation',
      thumbnail_url: SYNTHETIC_PNG_THUMB_DATA_URI,
      duration_secs: overrides?.duration === undefined ? 634 : overrides.duration,
      resource_kind: kind,
      live_status: 'vod',
      formats: [],
      audio_languages: ['en', 'es'],
      estimated_size: { accuracy: 'exact', bytes: 150_000_000 },
      extracted_at: '2026-11-28T10:00:00Z',
    },
    formats: [],
    playlist_context:
      kind === 'dynamic_mix_radio'
        ? {
            playlist_id: 'RDaqz-KE-bpKQ',
            playlist_title: 'Mix — Blender Open Movies',
            is_dynamic_mix_radio: true,
            returned_item_count: 0,
            max_items_limit: 50,
            truncated: false,
            recommended_action: 'DOWNLOAD_CURRENT_VIDEO',
          }
        : null,
    live_status: 'vod',
    cache_status: 'miss',
    capabilities: {
      resume_capability: 'segment_checkpoint',
      supports_format_selection: true,
      requires_external_tools: ['yt_dlp', 'ffmpeg'],
      can_download_directly: false,
      can_download_current_video_only: kind === 'dynamic_mix_radio',
      requires_user_disambiguation: false,
      drm_protected: false,
    },
    stages_completed: ['INPUT_VALIDATION', 'METADATA_EXTRACTION', 'READY'],
    elapsed_ms: 42,
  };
}

export function createSyntheticDirectFileDiscovery(): DiscoveryResult {
  return {
    request_id: 'req-synthetic-direct-1',
    generation_id: 1,
    is_stale: false,
    status: 'ready',
    source: {
      source_url: 'https://releases.example.com/24.04/ubuntu-24.04-desktop-amd64.iso',
      canonical_url: 'https://releases.example.com/24.04/ubuntu-24.04-desktop-amd64.iso',
      platform: 'direct',
      external_id: null,
    },
    resource_kind: 'direct_file',
    recommended_action: 'DOWNLOAD_DIRECTLY',
    ambiguity: { kind: 'none' },
    metadata: {
      title: 'ubuntu-24.04-desktop-amd64.iso',
      source_url: 'https://releases.example.com/24.04/ubuntu-24.04-desktop-amd64.iso',
      canonical_url: 'https://releases.example.com/24.04/ubuntu-24.04-desktop-amd64.iso',
      source_platform: 'Direct HTTP',
      resource_kind: 'direct_file',
      live_status: 'vod',
      formats: [],
      estimated_size: { accuracy: 'exact', bytes: 5_900_000_000 },
      extracted_at: '2026-11-28T10:00:00Z',
      direct_probe: {
        final_url: 'https://releases.example.com/24.04/ubuntu-24.04-desktop-amd64.iso',
        status_code: 200,
        content_type: 'application/octet-stream',
        content_length: 5_900_000_000,
        accept_ranges_bytes: true,
        suggested_filename: 'ubuntu-24.04-desktop-amd64.iso',
        size: { accuracy: 'exact', bytes: 5_900_000_000 },
        resume_capability: 'byte_exact_range',
        used_range_get_fallback: false,
      },
    },
    formats: [],
    live_status: 'vod',
    cache_status: 'miss',
    capabilities: {
      resume_capability: 'byte_exact_range',
      supports_format_selection: false,
      can_download_directly: true,
      can_download_current_video_only: false,
      requires_user_disambiguation: false,
      drm_protected: false,
    },
    stages_completed: ['INPUT_VALIDATION', 'METADATA_EXTRACTION', 'READY'],
    elapsed_ms: 18,
  };
}

export function createSyntheticPlaylistDiscovery(): DiscoveryResult {
  return {
    request_id: 'req-synthetic-pl-1',
    generation_id: 1,
    is_stale: false,
    status: 'ready',
    source: {
      source_url: 'https://www.youtube.com/playlist?list=PL6B3937A5D230E335',
      canonical_url: 'https://www.youtube.com/playlist?list=PL6B3937A5D230E335',
      platform: 'youtube',
      external_id: 'PL6B3937A5D230E335',
    },
    resource_kind: 'playlist',
    recommended_action: 'INSPECT_PLAYLIST',
    ambiguity: { kind: 'none' },
    metadata: {
      title: 'Official Blender Open Movies',
      source_url: 'https://www.youtube.com/playlist?list=PL6B3937A5D230E335',
      canonical_url: 'https://www.youtube.com/playlist?list=PL6B3937A5D230E335',
      source_platform: 'YouTube',
      creator_uploader: 'Blender Studio',
      channel: 'Blender Studio',
      thumbnail_url: SYNTHETIC_PNG_THUMB_DATA_URI,
      resource_kind: 'playlist',
      live_status: 'vod',
      playlist_item_count: 5,
      formats: [],
      estimated_size: { accuracy: 'unknown' },
      extracted_at: '2026-11-28T10:00:00Z',
    },
    formats: [],
    playlist_context: {
      playlist_id: 'PL6B3937A5D230E335',
      playlist_title: 'Official Blender Open Movies',
      is_dynamic_mix_radio: false,
      reported_item_count: 5,
      returned_item_count: 5,
      max_items_limit: 50,
      truncated: false,
      recommended_action: 'INSPECT_PLAYLIST',
      items: [
        { index: 1, id: 'v1', title: 'Big Buck Bunny 4K 60fps', url: 'https://www.youtube.com/watch?v=aqz-KE-bpKQ', duration_secs: 596, available: true },
        { index: 2, id: 'v2', title: 'Sintel — Open-Source Animated Film', url: 'https://www.youtube.com/watch?v=eRsGyueVLvQ', duration_secs: 888, available: true },
        { index: 3, id: 'v3', title: 'Tears of Steel — VFX Short Film', url: 'https://www.youtube.com/watch?v=R6MlUcmOul8', duration_secs: 734, available: true },
        { index: 4, id: 'v4', title: 'Spring — Blender Open Movie', url: 'https://www.youtube.com/watch?v=WhWc3b3KhnY', duration_secs: 464, available: true },
        { index: 5, id: 'v5', title: '[Unavailable Entry]', url: '', duration_secs: null, available: false },
      ],
    },
    live_status: 'vod',
    cache_status: 'miss',
    capabilities: {
      resume_capability: 'segment_checkpoint',
      supports_format_selection: false,
      can_download_directly: false,
      can_download_current_video_only: false,
      requires_user_disambiguation: false,
      drm_protected: false,
    },
    stages_completed: ['INPUT_VALIDATION', 'METADATA_EXTRACTION', 'READY'],
    elapsed_ms: 55,
  };
}

export function createSyntheticCatalogFromDiscovery(
  discovery: DiscoveryResult,
  formatCount?: number
): NormalizedFormatCatalog {
  if (discovery.resource_kind === 'direct_file') {
    return {
      schema_version: 3,
      resource_identity: 'direct:ubuntu-24.04.iso',
      source: discovery.source,
      resource_kind: 'direct_file',
      live_status: 'vod',
      title: discovery.metadata?.title ?? 'ubuntu-24.04-desktop-amd64.iso',
      duration_secs: null,
      extracted_at: '2026-11-28T10:00:00Z',
      extractor_version: 'direct_http',
      drm_protected: false,
      formats: [
        {
          source_format_id: 'direct_http',
          composite_key: 'direct_http:direct_http:iso',
          resource_identity: 'direct:ubuntu-24.04.iso',
          source_kind: 'direct_http',
          extractor: 'direct_http',
          media_kind: 'direct_payload',
          container: 'iso',
          protocol: 'https',
          video: null,
          audio: null,
          size: { accuracy: 'exact', bytes: 5_900_000_000 },
          availability: { status: 'available' },
          drm_protected: false,
          auth_required: false,
          expired: false,
          resume_capability: 'byte_exact_range',
        },
      ],
      audio_languages: [],
      stats: {
        input_count: 1,
        accepted_count: 1,
        rejected_malformed_count: 0,
        deduplicated_count: 0,
        truncated_by_bound: false,
        drm_count: 0,
        unavailable_count: 0,
        requires_tool_count: 0,
      },
    };
  }

  const formats = createSyntheticVideoFormats(formatCount);
  return {
    schema_version: 3,
    resource_identity: 'yt:synthetic001',
    source: discovery.source,
    resource_kind: discovery.resource_kind,
    live_status: discovery.live_status,
    title: discovery.metadata?.title ?? 'Big Buck Bunny 60fps 4K',
    duration_secs:
      discovery.metadata?.duration_secs !== undefined ? discovery.metadata.duration_secs : 634,
    extracted_at: '2026-11-28T10:00:00Z',
    extractor_version: '2026.08.31',
    drm_protected: false,
    formats,
    audio_languages: ['en', 'es'],
    stats: {
      input_count: formats.length,
      accepted_count: formats.length,
      rejected_malformed_count: 0,
      deduplicated_count: 0,
      truncated_by_bound: false,
      drm_count: 0,
      unavailable_count: 0,
      requires_tool_count: 0,
    },
  };
}

/** Builds a realistic deterministic mock IPC client backed by exact Rust contract shapes. */
export function createSyntheticV2IpcClient(config?: {
  scenario?:
    | 'empty'
    | 'detecting'
    | 'single_video'
    | 'mix_radio'
    | 'playlist'
    | 'direct_file'
    | 'invalid_url'
    | 'discovery_error'
    | 'quality_unavailable'
    | 'missing_metadata';
  formatCount?: number;
  tools?: ToolCapabilitiesSnapshot;
  onCancel?: (reqId: string) => void;
  onSubmitDirect?: (req: unknown) => void;
  pickDirResult?: string | null;
}): DownloadV2IpcClient {
  const tools = config?.tools ?? SYNTHETIC_TOOLS_VERIFIED;

  const planFromCatalog = (
    catalog: NormalizedFormatCatalog,
    request: FormatSelectionRequest
  ): FormatPlanWithCapability => {
    if (request.mode.mode === 'direct_file') {
      const isSched = Boolean(request.scheduled_at);
      const finalName = request.preferred_filename || 'ubuntu-24.04-desktop-amd64.iso';
      const plan: ValidatedSelectionPlan = {
        selection_schema_version: 3,
        task_plan: {
          plan_version: 2,
          task_id: request.task_id,
          source: catalog.source,
          source_kind: 'direct_http',
          output_profile: 'direct_file',
          format_selection: {
            video_format_id: 'direct_http',
            container: { raw_direct: 'iso' },
            requires_mux: false,
            requires_transcode: false,
            expected_size: { accuracy: 'exact', bytes: 5_900_000_000 },
            fallback_policy: 'strict_prompt',
          },
          required_tools: [],
          transfer_strategy: 'http_multi_chunk',
          output_plan: {
            destination_root: request.destination_root,
            final_filename: finalName,
            temp_path: `${request.staging_root}\\${request.task_id}.tdm-part`,
            container: { raw_direct: 'iso' },
            collision_policy: request.collision_policy,
            processing_steps: ['atomic_publish'],
            verification_method: 'contiguous_chunks',
          },
          max_connections: request.max_connections ?? 8,
          retry_policy: request.retry_policy,
          resume_capability: 'byte_exact_range',
          created_at: '2026-11-28T10:00:00Z',
          scheduled_at: request.scheduled_at ?? null,
        },
        selection_origin: 'policy_recommended',
        processing_plan: {
          selected_video_format_id: 'direct_http',
          output_container: { raw_direct: 'iso' },
          decision: 'DIRECT_COPY',
          required_tools: [],
          expected_stages: ['atomic_publish'],
          verification_method: 'contiguous_chunks',
          executable_with_current_tools: true,
        },
        explanation: {
          policy_summary: 'Direct HTTP file download',
          user_requested: 'DirectFile',
          used_approved_fallback: false,
          decision_steps: ['Bound direct HTTP Range payload.'],
          tie_breaker_applied: 'first_available_direct',
        },
        fingerprint: {
          resource_identity: catalog.resource_identity,
          captured_at: '2026-11-28T10:00:00Z',
        },
        will_overwrite_existing: false,
      };
      const execution: RuntimeExecutionAssessment = {
        capability: isSched ? 'QUEUEABLE_FOR_SUPPORTED_RUNTIME' : 'EXECUTABLE_NOW',
        can_start_now: !isSched,
        can_queue: true,
        can_schedule: true,
        supports_custom_connections: true,
        max_supported_connections: 32,
        runtime_adapter: 'direct_http_engine_v1',
        reason: isSched
          ? 'Validated Direct HTTP file plan is ready to be scheduled.'
          : 'Validated Direct HTTP file plan is executable now with HTTP Range multi-connection support.',
      };
      return { result: { outcome: 'selected', ...plan }, execution };
    }

    if (request.mode.mode === 'audio_extract') {
      const prof = request.mode.profile;
      const ext =
        prof.profile === 'mp3'
          ? 'mp3'
          : prof.profile === 'm4a'
            ? 'm4a'
            : prof.profile === 'opus'
              ? 'opus'
              : prof.profile === 'flac'
                ? 'flac'
                : 'opus';
      const container =
        ext === 'mp3' || ext === 'm4a' || ext === 'opus' || ext === 'flac' ? ext : 'opus';
      const isTranscode = prof.profile === 'mp3' || prof.profile === 'flac' || prof.profile === 'm4a';
      const baseStem = (request.preferred_filename || catalog.title || 'audio_track').replace(
        /\.(mp4|mkv|webm|m4a|mp3|opus|flac)$/i,
        ''
      );
      const plan: ValidatedSelectionPlan = {
        selection_schema_version: 3,
        task_plan: {
          plan_version: 2,
          task_id: request.task_id,
          source: catalog.source,
          source_kind: 'single_media',
          output_profile: 'audio_extract',
          format_selection: {
            audio_format_id: '251',
            audio_codec: 'opus',
            container,
            requires_mux: false,
            requires_transcode: isTranscode,
            expected_size:
              prof.profile === 'flac'
                ? { accuracy: 'unknown' }
                : { accuracy: 'estimated', bytes: 15_200_000 },
            fallback_policy: 'strict_prompt',
          },
          required_tools: isTranscode ? ['yt_dlp', 'ffmpeg', 'ffprobe'] : ['yt_dlp'],
          transfer_strategy: 'yt_dlp_managed',
          output_plan: {
            destination_root: request.destination_root,
            final_filename: `${baseStem}.${ext}`,
            temp_path: `${request.staging_root}\\${request.task_id}`,
            container,
            collision_policy: request.collision_policy,
            processing_steps: isTranscode
              ? ['audio_extract', 'ffprobe_verify', 'atomic_publish']
              : ['atomic_publish'],
            verification_method: isTranscode ? 'ffprobe_container' : 'size_only',
          },
          max_connections: 1,
          retry_policy: request.retry_policy,
          resume_capability: 'segment_checkpoint',
          created_at: '2026-11-28T10:00:00Z',
        },
        selection_origin: 'user_explicit',
        audio_extraction: {
          profile: prof,
          source_format_id: '251',
          source_codec: 'opus',
          source_bitrate_kbps: 160,
          requested_output_bitrate_kbps:
            prof.profile === 'mp3' || prof.profile === 'opus'
              ? prof.target_bitrate_kbps
              : prof.profile === 'm4a'
                ? prof.target_bitrate_kbps ?? 192
                : null,
          output_container: container,
          output_extension: ext,
          decision: isTranscode ? 'TRANSCODE_REQUIRED' : 'DIRECT_COPY',
          source_was_lossy: true,
          claims_lossless_source_quality: false,
          lossy_to_lossless_warning:
            prof.profile === 'flac'
              ? 'FLAC output will not restore quality lost in the original lossy audio.'
              : null,
          estimated_output_size:
            prof.profile === 'flac'
              ? { accuracy: 'unknown' }
              : { accuracy: 'estimated', bytes: 15_200_000 },
          processing_plan: {
            selected_audio_format_id: '251',
            output_container: container,
            decision: isTranscode ? 'TRANSCODE_REQUIRED' : 'DIRECT_COPY',
            required_tools: isTranscode ? ['yt_dlp', 'ffmpeg', 'ffprobe'] : ['yt_dlp'],
            required_muxer: isTranscode ? ext : null,
            required_audio_encoder:
              prof.profile === 'mp3'
                ? 'libmp3lame'
                : prof.profile === 'flac'
                  ? 'flac'
                  : prof.profile === 'm4a'
                    ? 'aac'
                    : null,
            expected_stages: isTranscode
              ? ['audio_extract', 'ffprobe_verify', 'atomic_publish']
              : ['atomic_publish'],
            ffmpeg_arg_template: isTranscode
              ? ['-y', '-i', '<INPUT_AUDIO>', '-vn', '-c:a', 'libmp3lame', '-f', ext, '--', '<OUTPUT>']
              : [],
            verification_method: isTranscode ? 'ffprobe_container' : 'size_only',
            executable_with_current_tools: true,
          },
          explanation: isTranscode
            ? `FFmpeg audio conversion to .${ext}.`
            : `Direct audio stream copy (.${ext}) with zero re-encoding.`,
        },
        processing_plan: {
          selected_audio_format_id: '251',
          output_container: container,
          decision: isTranscode ? 'TRANSCODE_REQUIRED' : 'DIRECT_COPY',
          required_tools: isTranscode ? ['yt_dlp', 'ffmpeg', 'ffprobe'] : ['yt_dlp'],
          required_muxer: isTranscode ? ext : null,
          required_audio_encoder: prof.profile === 'mp3' ? 'libmp3lame' : null,
          expected_stages: isTranscode
            ? ['audio_extract', 'ffprobe_verify', 'atomic_publish']
            : ['atomic_publish'],
          ffmpeg_arg_template: isTranscode
            ? ['-y', '-i', '<INPUT_AUDIO>', '-vn', '-c:a', 'libmp3lame', '-f', ext, '--', '<OUTPUT>']
            : [],
          verification_method: isTranscode ? 'ffprobe_container' : 'size_only',
          executable_with_current_tools: true,
        },
        explanation: {
          policy_summary: `Audio extract (${ext.toUpperCase()})`,
          user_requested: prof.profile,
          used_approved_fallback: false,
          decision_steps: [`Selected audio stream 251 -> .${ext}.`],
          tie_breaker_applied: 'perceptual_score',
        },
        fingerprint: {
          resource_identity: catalog.resource_identity,
          captured_at: '2026-11-28T10:00:00Z',
        },
        will_overwrite_existing: false,
      };
      return {
        result: { outcome: 'selected', ...plan },
        execution: {
          capability: 'REQUIRES_FUTURE_ENGINE',
          can_start_now: false,
          can_queue: false,
          can_schedule: false,
          supports_custom_connections: false,
          max_supported_connections: 1,
          target_gate: 'Gate 38.6',
          reason:
            'V2 audio extraction and FFmpeg conversion planning succeeded, but execution is gated until Gate 38.6 (Media Processing Pipeline).',
        },
      };
    }

    // Video planning
    if (config?.scenario === 'quality_unavailable') {
      return {
        result: {
          outcome: 'selection_unavailable',
          requested: '1080p exact',
          reason: 'Format 137 (1080p) is no longer advertised by the source after refresh.',
          fallback_permitted: false,
          available_alternatives: [
            {
              source_format_id: '22',
              composite_key: 'yt_dlp:22:mp4',
              height: 720,
              fps: 30,
              vcodec: 'h264',
              acodec: 'aac',
              container: 'mp4',
              size: { accuracy: 'exact', bytes: 64_200_000 },
            },
          ],
        },
        execution: {
          capability: 'UNSUPPORTED',
          can_start_now: false,
          can_queue: false,
          can_schedule: false,
          supports_custom_connections: false,
          max_supported_connections: 1,
          reason: 'Requested quality unavailable; explicit re-selection required.',
        },
      };
    }

    const reqMode = request.mode;
    const chosenId =
      reqMode.video_intent.intent === 'exact_format'
        ? reqMode.video_intent.source_format_id
        : reqMode.video_intent.intent === 'best_compatible'
          ? '137'
          : '248';
    const chosenEntry =
      catalog.formats.find((f) => f.source_format_id === chosenId) ?? catalog.formats[0]!;
    const container =
      reqMode.requested_container ??
      (chosenEntry.container === 'webm' ? 'mkv' : 'mp4');

    // Enforce H.264 -> WebM incompatibility when allow_transcode == false!
    if (
      container === 'webm' &&
      chosenEntry.video?.vcodec_family === 'h264' &&
      !reqMode.allow_transcode
    ) {
      return {
        result: {
          outcome: 'unsupported',
          reason:
            'H.264 video cannot be stream-copied into .webm without transcoding permission.',
        },
        execution: {
          capability: 'UNSUPPORTED',
          can_start_now: false,
          can_queue: false,
          can_schedule: false,
          supports_custom_connections: false,
          max_supported_connections: 1,
          reason:
            'H.264 video cannot be stream-copied into .webm without transcoding permission.',
        },
      };
    }

    const requiresMux = !reqMode.video_only && chosenEntry.media_kind === 'video_only';
    const ext = formatOutputContainerExtension(container);
    const stem = (request.preferred_filename || catalog.title || 'video').replace(
      /\.(mp4|mkv|webm|m4a|mp3|opus|flac)$/i,
      ''
    );
    const plan: ValidatedSelectionPlan = {
      selection_schema_version: 3,
      task_plan: {
        plan_version: 2,
        task_id: request.task_id,
        source: catalog.source,
        source_kind: 'single_media',
        output_profile: 'video',
        format_selection: {
          video_format_id: chosenEntry.source_format_id,
          audio_format_id: requiresMux ? '251' : null,
          video_codec:
            typeof chosenEntry.video?.vcodec_family === 'string'
              ? chosenEntry.video.vcodec_family
              : 'h264',
          audio_codec: reqMode.video_only ? null : 'opus',
          container,
          requires_mux: requiresMux,
          requires_transcode: false,
          expected_size: requiresMux
            ? { accuracy: 'estimated', bytes: 157_400_000 }
            : chosenEntry.size,
          fallback_policy: 'strict_prompt',
        },
        required_tools: requiresMux ? ['yt_dlp', 'ffmpeg', 'ffprobe'] : ['yt_dlp'],
        transfer_strategy: 'yt_dlp_managed',
        output_plan: {
          destination_root: request.destination_root,
          final_filename: `${stem}.${ext}`,
          temp_path: `${request.staging_root}\\${request.task_id}`,
          container,
          collision_policy: request.collision_policy,
          processing_steps: requiresMux ? ['mux', 'ffprobe_verify', 'atomic_publish'] : ['atomic_publish'],
          verification_method: requiresMux ? 'ffprobe_container' : 'size_only',
        },
        max_connections: 1,
        retry_policy: request.retry_policy,
        resume_capability: 'segment_checkpoint',
        created_at: '2026-11-28T10:00:00Z',
      },
      selection_origin:
        reqMode.video_intent.intent === 'exact_format' ? 'user_explicit' : 'policy_recommended',
      stream_pair: {
        resource_identity: catalog.resource_identity,
        video_format_id: chosenEntry.source_format_id,
        video_composite_key: chosenEntry.composite_key,
        audio_format_id: requiresMux ? '251' : null,
        audio_composite_key: requiresMux ? 'yt_dlp:251:webm' : null,
        video_quality_summary: `${chosenEntry.video?.display_resolution ?? '1080p'} ${Math.round(chosenEntry.video?.fps ?? 60)}fps`,
        audio_quality_summary: requiresMux ? 'Opus 160 kbps (en)' : null,
        audio_language: request.policy.best_audio.preferred_language ?? 'en',
        source_protocol: 'https',
        output_container_candidate: container,
        requires_mux: requiresMux,
        processing_decision: requiresMux ? 'MUX_STREAM_COPY' : 'DIRECT_COPY',
        required_tools: requiresMux ? ['yt_dlp', 'ffmpeg', 'ffprobe'] : ['yt_dlp'],
        compatibility_status: 'compatible_stream_copy',
        combined_size: requiresMux
          ? { accuracy: 'estimated', bytes: 157_400_000 }
          : chosenEntry.size,
        is_progressive_source: chosenEntry.media_kind === 'progressive_video_audio',
        explanation: requiresMux
          ? 'Stream-copy video+audio muxing via FFmpeg.'
          : 'Direct progressive stream.',
      },
      processing_plan: {
        selected_video_format_id: chosenEntry.source_format_id,
        selected_audio_format_id: requiresMux ? '251' : null,
        output_container: container,
        decision: requiresMux ? 'MUX_STREAM_COPY' : 'DIRECT_COPY',
        required_tools: requiresMux ? ['yt_dlp', 'ffmpeg', 'ffprobe'] : ['yt_dlp'],
        required_muxer: requiresMux ? (ext === 'mkv' ? 'matroska' : ext) : null,
        expected_stages: requiresMux ? ['mux', 'ffprobe_verify', 'atomic_publish'] : ['atomic_publish'],
        ffmpeg_arg_template: requiresMux
          ? ['-y', '-i', '<INPUT_VIDEO>', '-i', '<INPUT_AUDIO>', '-map', '0:v:0', '-map', '1:a:0', '-c', 'copy', '-f', ext === 'mkv' ? 'matroska' : ext, '--', '<OUTPUT>']
          : [],
        verification_method: requiresMux ? 'ffprobe_container' : 'size_only',
        executable_with_current_tools: true,
      },
      explanation: {
        policy_summary: 'Best Quality (1080p60 VP9 + Opus)',
        user_requested: reqMode.video_intent.intent,
        used_approved_fallback: false,
        decision_steps: [`Bound format ${chosenEntry.source_format_id}.`],
        tie_breaker_applied: 'codec_preference',
      },
      fingerprint: {
        resource_identity: catalog.resource_identity,
        captured_at: '2026-11-28T10:00:00Z',
      },
      will_overwrite_existing: false,
    };

    return {
      result: { outcome: 'selected', ...plan },
      execution: {
        capability: 'REQUIRES_FUTURE_ENGINE',
        can_start_now: false,
        can_queue: false,
        can_schedule: false,
        supports_custom_connections: false,
        max_supported_connections: 1,
        target_gate: requiresMux ? 'Gate 38.6' : 'Gate 38.5',
        reason: requiresMux
          ? 'V2 strict FFmpeg stream-copy muxing execution is scheduled for Gate 38.6; planning is verified while Start Download and Queue remain disabled.'
          : 'V2 strict media transfer execution is scheduled for Gate 38.5; planning is verified while Start Download and Queue remain disabled.',
      },
    };
  };

  return {
    async classifyDownloadInputV2(url: string): Promise<ValidatedDownloadInput> {
      const trimmed = url.trim();
      if (
        config?.scenario === 'invalid_url' ||
        !trimmed.startsWith('http://') && !trimmed.startsWith('https://')
      ) {
        throw new Error(`Unsupported protocol or invalid URL syntax: only http and https are allowed.`);
      }
      if (trimmed.includes('list=RD') || trimmed.includes('start_radio=1')) {
        return {
          source_url: trimmed,
          canonical_url: 'https://www.youtube.com/watch?v=aqz-KE-bpKQ',
          redacted_url: trimmed,
          identity: {
            source_url: trimmed,
            canonical_url: 'https://www.youtube.com/watch?v=aqz-KE-bpKQ',
            platform: 'youtube',
            external_id: 'aqz-KE-bpKQ',
          },
          preliminary_kind: 'dynamic_mix_radio',
          recommended_action: 'DOWNLOAD_CURRENT_VIDEO',
          ambiguity: { kind: 'none' },
          youtube: {
            video_id: 'aqz-KE-bpKQ',
            playlist_id: 'RDaqz-KE-bpKQ',
            playlist_kind: 'dynamic_mix_radio',
            is_shorts: false,
            is_live_path: false,
            is_mobile: false,
            start_radio: true,
            recommended_action: 'DOWNLOAD_CURRENT_VIDEO',
            requires_disambiguation: false,
            single_video_canonical_url: 'https://www.youtube.com/watch?v=aqz-KE-bpKQ',
          },
          is_direct_extension_hint: false,
          is_manifest_hint: false,
          live_hint_unconfirmed: false,
          has_stable_identity: true,
        };
      }
      if (trimmed.includes('/playlist?list=PL')) {
        return {
          source_url: trimmed,
          canonical_url: trimmed,
          redacted_url: trimmed,
          identity: {
            source_url: trimmed,
            canonical_url: trimmed,
            platform: 'youtube',
            external_id: 'PL6B3937A5D230E335',
          },
          preliminary_kind: 'playlist',
          recommended_action: 'INSPECT_PLAYLIST',
          ambiguity: { kind: 'none' },
          youtube: {
            playlist_id: 'PL6B3937A5D230E335',
            playlist_kind: 'standard_playlist',
            is_shorts: false,
            is_live_path: false,
            is_mobile: false,
            start_radio: false,
            recommended_action: 'INSPECT_PLAYLIST',
            requires_disambiguation: false,
            playlist_canonical_url: trimmed,
          },
          is_direct_extension_hint: false,
          is_manifest_hint: false,
          live_hint_unconfirmed: false,
          has_stable_identity: true,
        };
      }
      const isDirect = trimmed.endsWith('.iso') || trimmed.endsWith('.zip') || config?.scenario === 'direct_file';
      return {
        source_url: trimmed,
        canonical_url: trimmed,
        redacted_url: trimmed,
        identity: {
          source_url: trimmed,
          canonical_url: trimmed,
          platform: isDirect ? 'direct' : 'youtube',
          external_id: isDirect ? null : 'aqz-KE-bpKQ',
        },
        preliminary_kind: isDirect ? 'direct_http' : 'single_media',
        recommended_action: 'DOWNLOAD_DIRECTLY',
        ambiguity: { kind: 'none' },
        is_direct_extension_hint: isDirect,
        is_manifest_hint: false,
        live_hint_unconfirmed: false,
        has_stable_identity: true,
      };
    },

    async startDiscoveryV2(request): Promise<DiscoveryResult> {
      if (config?.scenario === 'detecting') {
        return new Promise<DiscoveryResult>(() => {
          // Intentionally pending to display Detecting state cleanly.
        });
      }
      if (config?.scenario === 'discovery_error') {
        return {
          ...createSyntheticVideoDiscovery({ url: request.url }),
          status: 'failed',
          metadata: null,
          error: {
            code: 'extractor_timeout',
            user_message: 'Metadata extraction timed out while contacting the media host.',
            retryable: true,
            recovery_action: 'Retry metadata discovery or verify network connectivity.',
            stage: 'METADATA_EXTRACTION',
          },
        };
      }
      if (request.url.includes('/playlist?list=PL') || config?.scenario === 'playlist') {
        return createSyntheticPlaylistDiscovery();
      }
      if (request.url.endsWith('.iso') || request.url.endsWith('.zip') || config?.scenario === 'direct_file') {
        return createSyntheticDirectFileDiscovery();
      }
      if (
        (request.url.includes('list=RD') || config?.scenario === 'mix_radio') &&
        request.playlist_mode !== 'single_video_only'
      ) {
        return createSyntheticVideoDiscovery({
          url: request.url,
          resourceKind: 'dynamic_mix_radio',
        });
      }
      if (config?.scenario === 'missing_metadata') {
        return createSyntheticVideoDiscovery({
          url: request.url,
          title: 'Untagged Open Media Clip',
          duration: null,
        });
      }
      return createSyntheticVideoDiscovery({ url: request.url });
    },

    async cancelDiscoveryV2(requestId: string): Promise<boolean> {
      config?.onCancel?.(requestId);
      return true;
    },

    async probeToolCapabilitiesV2(): Promise<ToolCapabilitiesSnapshot> {
      return tools;
    },

    async buildFormatCatalogV2(discovery: DiscoveryResult): Promise<NormalizedFormatCatalog> {
      return createSyntheticCatalogFromDiscovery(discovery, config?.formatCount);
    },

    async planFormatSelectionV2(catalog, request) {
      return planFromCatalog(catalog, request).result;
    },

    async evaluateExecutionCapabilityV2() {
      return {
        capability: 'REQUIRES_FUTURE_ENGINE',
        can_start_now: false,
        can_queue: false,
        can_schedule: false,
        supports_custom_connections: false,
        max_supported_connections: 1,
        reason: 'Requires future engine.',
      };
    },

    async planAndAssessV2(catalog, request) {
      return planFromCatalog(catalog, request);
    },

    async submitDirectDownloadV2(request): Promise<DownloadJob> {
      config?.onSubmitDirect?.(request);
      return {
        id: 'job-synth-1',
        url: request.url,
        resolved_url: request.url,
        filename: request.filename || 'ubuntu-24.04-desktop-amd64.iso',
        target_path: `${request.destination || 'C:\\Downloads'}\\${request.filename || 'ubuntu-24.04-desktop-amd64.iso'}`,
        temp_path: `${request.destination || 'C:\\Downloads'}\\job-synth-1.tdm-part`,
        total_bytes: 5_900_000_000,
        downloaded_bytes: 0,
        state: request.scheduled_at ? 'scheduled' : request.start_immediately ? 'downloading' : 'queued',
        job_type: 'http_file',
        etag: null,
        last_modified: null,
        is_resumable: true,
        chunk_count: request.max_connections ?? 8,
        priority: request.priority ?? 'normal',
        error_message: null,
        created_at: '2026-11-28T10:00:00Z',
        updated_at: '2026-11-28T10:00:00Z',
        scheduled_at: request.scheduled_at ?? null,
      };
    },

    async submitPlannedDownloadV2(request): Promise<DownloadJob> {
      return {
        id: 'job-synth-planned-1',
        url: request.plan.source.canonical_url,
        resolved_url: request.plan.source.canonical_url,
        filename: request.filename || request.plan.output_plan.final_filename,
        target_path: `${request.destination || 'C:\\Downloads'}\\${request.filename || request.plan.output_plan.final_filename}`,
        temp_path: `${request.destination || 'C:\\Downloads'}\\job-synth-planned-1.tdm-part`,
        total_bytes: 1_200_000_000,
        downloaded_bytes: 0,
        state: request.scheduled_at ? 'scheduled' : request.start_immediately ? 'downloading' : 'queued',
        job_type: 'managed_media',
        etag: null,
        last_modified: null,
        is_resumable: true,
        chunk_count: request.max_connections ?? 8,
        priority: (request.priority as 'high' | 'normal' | 'low') ?? 'normal',
        error_message: null,
        created_at: '2026-11-28T10:00:00Z',
        updated_at: '2026-11-28T10:00:00Z',
        scheduled_at: request.scheduled_at ?? null,
      };
    },

    async fetchSafeThumbnailV2(url: string): Promise<string | null> {
      return url.startsWith('data:image/') ? url : SYNTHETIC_PNG_THUMB_DATA_URI;
    },

    async getDefaultDownloadDir(): Promise<string> {
      return 'C:\\TORI-QA-Downloads';
    },

    async pickDestinationDirectory(): Promise<string | null> {
      return config?.pickDirResult !== undefined ? config.pickDirResult : 'C:\\TORI-QA-Picked';
    },

    async rescheduleDownload(): Promise<void> {
      return;
    },

    async getTasksSnapshotV2(): Promise<TaskSnapshotV2[]> {
      return [];
    },
  };
}
