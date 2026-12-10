/**
 * Race-safe Frontend State Machine & Discovery/Planning Controller for Add New Download V2
 * (Gate 38.4 Phases 3, 4, 6, 10, 11, 14, 16).
 *
 * Enforces:
 * - All 12 explicit UI states (`EMPTY` .. `CANCELED`) completely distinct from Rust's 14-stage task machine.
 * - Monotonic client generation IDs (`discoveryGenRef`, `planGenRef`, `thumbGenRef`) so stale responses
 *   NEVER overwrite current state.
 * - Active backend discovery cancellation (`cancel_discovery_v2`) on URL change, explicit Cancel, or unmount.
 * - Zero frontend format re-ranking or FFmpeg compatibility duplication (delegated strictly to Rust).
 * - Smart extension update policy protecting manual filename stems while preventing `.mp4` on MP3 and
 *   preventing double extensions (`ubuntu.iso.iso`).
 */

import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { DownloadJob } from '../types';
import type {
  AddDownloadUiPhase,
  AudioExtractionProfile,
  AudioSelectionIntent,
  CollisionPolicy,
  DiscoveryResult,
  FormatPlanWithCapability,
  FormatSelectionMode,
  FormatSelectionRequest,
  FormatSelectionResult,
  NormalizedFormatCatalog,
  OutputContainer,
  PlaylistSelectionMode,
  RuntimeExecutionAssessment,
  ToolCapabilitiesSnapshot,
  ValidatedDownloadInput,
  ValidatedSelectionPlan,
  VideoSelectionIntent,
} from '../types/downloadV2';
import {
  defaultFormatSelectionPolicy,
  defaultRetryPolicy,
  formatOutputContainerExtension,
} from '../types/downloadV2';
import {
  isSafeRasterDataUri,
  normalizeIpcError,
  tauriDownloadV2Client,
  type DownloadV2IpcClient,
} from '../ipc/tauriClient';

export type MediaModeTab = 'video' | 'audio';
export type AudioProfileChoice = 'original_audio' | 'best_audio' | 'mp3' | 'm4a' | 'opus' | 'flac';

export interface VideoTabPreferences {
  selectionKey: string; // 'best_quality' | 'best_compatible' | `format:${source_format_id}`
  explicitAudioFormatId: string | null;
  requestedContainer: OutputContainer | null; // null = backend auto compatible container
  videoOnly: boolean;
  allowTranscode: boolean;
}

export interface AudioTabPreferences {
  profileChoice: AudioProfileChoice;
  sourceFormatKey: string; // 'best_audio' | 'original_audio' | `format:${source_format_id}`
  preferredLanguage: string | null;
  targetBitrateKbps: number;
  allowTranscode: boolean;
}

export interface AddDownloadV2State {
  phase: AddDownloadUiPhase;
  urlInput: string;
  validationError: string | null;
  classification: ValidatedDownloadInput | null;
  activeRequestId: string | null;
  discovery: DiscoveryResult | null;
  catalog: NormalizedFormatCatalog | null;
  tools: ToolCapabilitiesSnapshot | null;
  thumbnailDataUri: string | null;
  activeTab: MediaModeTab;
  videoPrefs: VideoTabPreferences;
  audioPrefs: AudioTabPreferences;
  filename: string;
  filenameManuallyEdited: boolean;
  filenameError: string | null;
  destinationDir: string;
  destinationError: string | null;
  collisionPolicy: CollisionPolicy;
  connections: number;
  priority: 'high' | 'normal' | 'low';
  isScheduled: boolean;
  scheduledDate: string;
  scheduledTime: string;
  allowCurrentVideoForMix: boolean;
  planResult: FormatSelectionResult | null;
  execution: RuntimeExecutionAssessment | null;
  errorMessage: string | null;
  errorRecoveryHint: string | null;
  errorRetryable: boolean;
  statusAnnouncement: string;
  submittedJob: DownloadJob | null;
}

const KNOWN_MEDIA_EXTS = new Set([
  'mp4',
  'mkv',
  'webm',
  'm4a',
  'mp3',
  'opus',
  'ogg',
  'flac',
  'ts',
  'mov',
  'avi',
  'wav',
  'aac',
  'm4v',
  'weba',
  '3gp',
]);

const WINDOWS_RESERVED_NAMES = new Set([
  'CON',
  'PRN',
  'AUX',
  'NUL',
  'COM1',
  'COM2',
  'COM3',
  'COM4',
  'COM5',
  'COM6',
  'COM7',
  'COM8',
  'COM9',
  'LPT1',
  'LPT2',
  'LPT3',
  'LPT4',
  'LPT5',
  'LPT6',
  'LPT7',
  'LPT8',
  'LPT9',
]);

/** Validates an editable Windows filename synchronously for immediate accessible UX feedback. */
export function validateFilenameClient(name: string): string | null {
  const trimmed = name.trim();
  if (!trimmed) return null; // Empty falls back to backend suggested filename
  if (trimmed.length > 200) return 'Filename must be 200 characters or fewer.';
  if (/[<>:"/\\|?*\u0000-\u001F]/.test(trimmed)) {
    return 'Filename contains characters not allowed on Windows (< > : " / \\ | ? *).';
  }
  if (trimmed.includes('..')) {
    return 'Filename must not contain path traversal sequences (..).';
  }
  if (trimmed.endsWith('.') || trimmed.endsWith(' ')) {
    return 'Filename cannot end with a dot or trailing space on Windows.';
  }
  const stem = trimmed.split('.')[0]?.toUpperCase() ?? '';
  if (WINDOWS_RESERVED_NAMES.has(stem)) {
    return `'${stem}' is a reserved Windows device name and cannot be used as a filename.`;
  }
  return null;
}

/** Validates destination directory syntax synchronously (authoritative check still runs in Rust). */
export function validateDestinationClient(dir: string): string | null {
  const trimmed = dir.trim();
  if (!trimmed) return 'Please choose a destination folder.';
  if (/[\u0000-\u001F]/.test(trimmed)) return 'Destination path contains invalid control characters.';
  if (trimmed.includes('..')) return 'Destination path must not contain parent traversal (..).';
  if (trimmed.startsWith('\\\\') || trimmed.startsWith('//')) {
    return 'Network UNC and device paths are blocked by security policy.';
  }
  return null;
}

/**
 * Applies a predictable, double-extension-safe filename extension update when format/tab changes.
 * - Preserves manually edited filename stems without altering unrelated user text.
 * - Replaces known media extensions (e.g. `.mp4` -> `.mp3`) so MP3 never retains `.mp4`.
 * - Never appends a duplicate extension (`ubuntu.iso` stays `ubuntu.iso`, never `ubuntu.iso.iso`).
 */
export function applySafeFilenameExtension(
  currentName: string,
  targetExt: string,
  isDirectFile: boolean
): string {
  const trimmed = currentName.trim();
  const cleanExt = targetExt.trim().replace(/^\./, '').toLowerCase();
  if (!trimmed || !cleanExt) return trimmed;

  const lastDot = trimmed.lastIndexOf('.');
  if (lastDot > 0 && lastDot < trimmed.length - 1) {
    const stem = trimmed.slice(0, lastDot);
    const existingExt = trimmed.slice(lastDot + 1).toLowerCase();
    if (existingExt === cleanExt) {
      return trimmed;
    }
    if (isDirectFile && /^[a-z0-9]{1,16}$/.test(existingExt)) {
      return trimmed;
    }
    if (KNOWN_MEDIA_EXTS.has(existingExt)) {
      return `${stem}.${cleanExt}`;
    }
  }
  if (isDirectFile) {
    return trimmed;
  }
  return `${trimmed}.${cleanExt}`;
}

export function extractPlannedSelection(
  result: FormatSelectionResult | null
): ValidatedSelectionPlan | null {
  if (!result || result.outcome !== 'selected') return null;
  return result;
}

function defaultFutureDateAndTime(): { date: string; time: string } {
  const d = new Date(Date.now() + 3600_000);
  const yyyy = d.getFullYear();
  const mm = String(d.getMonth() + 1).padStart(2, '0');
  const dd = String(d.getDate()).padStart(2, '0');
  const hh = String(d.getHours()).padStart(2, '0');
  const min = String(d.getMinutes()).padStart(2, '0');
  return { date: `${yyyy}-${mm}-${dd}`, time: `${hh}:${min}` };
}

export function computeScheduledIso(
  isScheduled: boolean,
  date: string,
  time: string
): { iso: string | null; isInPast: boolean; isInvalid: boolean } {
  if (!isScheduled) return { iso: null, isInPast: false, isInvalid: false };
  if (!date || !time) return { iso: null, isInPast: false, isInvalid: true };
  const parsed = new Date(`${date}T${time}`);
  if (Number.isNaN(parsed.getTime())) {
    return { iso: null, isInPast: false, isInvalid: true };
  }
  const isInPast = parsed.getTime() <= Date.now();
  return { iso: parsed.toISOString(), isInPast, isInvalid: false };
}

export interface UseAddDownloadV2Options {
  initialUrl?: string;
  defaultDir: string;
  defaultConnections: number;
  initialTab?: MediaModeTab;
  initialAudioProfile?: AudioProfileChoice;
  client?: DownloadV2IpcClient;
  onSubmitted?: (job: DownloadJob, started: boolean) => void;
  onOpenPlaylist?: (url: string) => void;
}

let globalSessionCounter = 0;

export function useAddDownloadV2Controller(options: UseAddDownloadV2Options) {
  const client = options.client ?? tauriDownloadV2Client;
  const futureDefault = useMemo(() => defaultFutureDateAndTime(), []);

  const [state, setState] = useState<AddDownloadV2State>(() => ({
    phase: options.initialUrl?.trim() ? 'URL_EDITING' : 'EMPTY',
    urlInput: options.initialUrl?.trim() ?? '',
    validationError: null,
    classification: null,
    activeRequestId: null,
    discovery: null,
    catalog: null,
    tools: null,
    thumbnailDataUri: null,
    activeTab: 'video',
    videoPrefs: {
      selectionKey: 'best_quality',
      explicitAudioFormatId: null,
      requestedContainer: null,
      videoOnly: false,
      allowTranscode: false,
    },
    audioPrefs: {
      profileChoice: 'original_audio',
      sourceFormatKey: 'best_audio',
      preferredLanguage: null,
      targetBitrateKbps: 192,
      allowTranscode: true,
    },
    filename: '',
    filenameManuallyEdited: false,
    filenameError: null,
    destinationDir: options.defaultDir || '',
    destinationError: null,
    collisionPolicy: 'auto_rename',
    connections: Math.min(32, Math.max(1, options.defaultConnections || 8)),
    priority: 'normal',
    isScheduled: false,
    scheduledDate: futureDefault.date,
    scheduledTime: futureDefault.time,
    allowCurrentVideoForMix: false,
    planResult: null,
    execution: null,
    errorMessage: null,
    errorRecoveryHint: null,
    errorRetryable: false,
    statusAnnouncement: '',
    submittedJob: null,
  }));

  const mountedRef = useRef(true);
  const sessionKeyRef = useRef<string>(`addv2_${++globalSessionCounter}`);
  const discoveryGenRef = useRef(0);
  const planGenRef = useRef(0);
  const thumbGenRef = useRef(0);
  const activeRequestIdRef = useRef<string | null>(null);
  const inFlightUrlRef = useRef<string | null>(null);
  const debounceTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const stateRef = useRef(state);
  stateRef.current = state;

  // Probe trusted tool capabilities once on mount (ignores stale resolution after unmount).
  useEffect(() => {
    mountedRef.current = true;
    let active = true;
    client
      .probeToolCapabilitiesV2()
      .then((tools) => {
        if (active && mountedRef.current) {
          setState((prev) => ({ ...prev, tools }));
        }
      })
      .catch(() => {
        // Non-fatal on mount; backend re-probes during catalog & planning commands.
      });

    if (!options.defaultDir) {
      client
        .getDefaultDownloadDir()
        .then((dir) => {
          const clean = dir?.trim() || '';
          if (active && mountedRef.current && clean && clean !== '.') {
            setState((prev) =>
              prev.destinationDir
                ? prev
                : { ...prev, destinationDir: clean, destinationError: null }
            );
          } else if (active && mountedRef.current) {
            setState((prev) =>
              prev.destinationDir
                ? prev
                : {
                    ...prev,
                    destinationError:
                      'Could not resolve default Downloads folder. Use Browse… to choose a folder.',
                  }
            );
          }
        })
        .catch((err) => {
          if (active && mountedRef.current) {
            const detail = err instanceof Error ? err.message : String(err || '');
            setState((prev) =>
              prev.destinationDir
                ? prev
                : {
                    ...prev,
                    destinationError: detail
                      ? `Could not resolve default Downloads folder (${detail}). Use Browse… to choose a folder.`
                      : 'Could not resolve default Downloads folder. Use Browse… to choose a folder.',
                  }
            );
          }
        });
    }

    return () => {
      active = false;
      mountedRef.current = false;
      if (debounceTimerRef.current !== null) {
        clearTimeout(debounceTimerRef.current);
        debounceTimerRef.current = null;
      }
      const reqId = activeRequestIdRef.current;
      activeRequestIdRef.current = null;
      if (reqId) {
        void client.cancelDiscoveryV2(reqId);
      }
    };
  }, [client, options.defaultDir]);

  const cancelInFlightDiscovery = useCallback(async () => {
    if (debounceTimerRef.current !== null) {
      clearTimeout(debounceTimerRef.current);
      debounceTimerRef.current = null;
    }
    discoveryGenRef.current += 1;
    planGenRef.current += 1;
    inFlightUrlRef.current = null;
    const reqId = activeRequestIdRef.current;
    activeRequestIdRef.current = null;
    if (reqId) {
      await client.cancelDiscoveryV2(reqId);
    }
  }, [client]);

  const buildPlanningRequest = useCallback(
    (
      catalog: NormalizedFormatCatalog,
      s: AddDownloadV2State
    ): FormatSelectionRequest => {
      const policy = defaultFormatSelectionPolicy();
      const destRoot = s.destinationDir.trim() || options.defaultDir.trim() || '';
      const stagingRoot = `${destRoot.replace(/[\\/]+$/, '')}\\.tori-staging`;
      const sched = computeScheduledIso(s.isScheduled, s.scheduledDate, s.scheduledTime);
      const validSchedIso = sched.iso && !sched.isInPast && !sched.isInvalid ? sched.iso : null;

      let mode: FormatSelectionMode;
      if (catalog.resource_kind === 'direct_file') {
        mode = { mode: 'direct_file' };
      } else if (s.activeTab === 'audio' || catalog.resource_kind === 'audio_resource') {
        if (s.audioPrefs.preferredLanguage) {
          policy.best_audio.preferred_language = s.audioPrefs.preferredLanguage;
        }
        let audioIntent: AudioSelectionIntent;
        if (s.audioPrefs.sourceFormatKey.startsWith('format:')) {
          audioIntent = {
            intent: 'exact_format',
            source_format_id: s.audioPrefs.sourceFormatKey.slice('format:'.length),
          };
        } else if (s.audioPrefs.preferredLanguage) {
          audioIntent = {
            intent: 'preferred_language',
            language: s.audioPrefs.preferredLanguage,
            required: false,
          };
        } else if (s.audioPrefs.profileChoice === 'original_audio') {
          audioIntent = { intent: 'original_audio' };
        } else {
          audioIntent = { intent: 'best_audio' };
        }

        let profile: AudioExtractionProfile;
        switch (s.audioPrefs.profileChoice) {
          case 'mp3':
            profile = { profile: 'mp3', target_bitrate_kbps: s.audioPrefs.targetBitrateKbps };
            break;
          case 'm4a':
            profile = { profile: 'm4a', target_bitrate_kbps: s.audioPrefs.targetBitrateKbps };
            break;
          case 'opus':
            profile = { profile: 'opus', target_bitrate_kbps: s.audioPrefs.targetBitrateKbps };
            break;
          case 'flac':
            profile = { profile: 'flac' };
            break;
          case 'best_audio':
          case 'original_audio':
          default:
            profile = { profile: 'original_audio' };
            break;
        }

        mode = {
          mode: 'audio_extract',
          audio_intent: audioIntent,
          profile,
          allow_transcode: s.audioPrefs.allowTranscode,
        };
      } else {
        if (s.audioPrefs.preferredLanguage) {
          policy.best_audio.preferred_language = s.audioPrefs.preferredLanguage;
        }
        let videoIntent: VideoSelectionIntent;
        if (s.videoPrefs.selectionKey === 'best_compatible') {
          videoIntent = { intent: 'best_compatible' };
        } else if (s.videoPrefs.selectionKey.startsWith('format:')) {
          videoIntent = {
            intent: 'exact_format',
            source_format_id: s.videoPrefs.selectionKey.slice('format:'.length),
          };
        } else if (s.videoPrefs.selectionKey.startsWith('res:')) {
          const h = parseInt(s.videoPrefs.selectionKey.slice('res:'.length), 10);
          videoIntent = Number.isFinite(h)
            ? { intent: 'preferred_resolution', height: h, exact: true }
            : { intent: 'best_quality' };
        } else {
          videoIntent = { intent: 'best_quality' };
        }

        mode = {
          mode: 'video',
          video_intent: videoIntent,
          explicit_audio_format_id: s.videoPrefs.explicitAudioFormatId,
          requested_container: s.videoPrefs.requestedContainer,
          video_only: s.videoPrefs.videoOnly,
          allow_transcode: s.videoPrefs.allowTranscode,
        };
      }

      const trimmedFn = s.filename.trim();
      const safePreferredFilename =
        trimmedFn && validateFilenameClient(trimmedFn) === null ? trimmedFn : null;

      return {
        task_id: `plan-${Date.now()}-${planGenRef.current}`,
        mode,
        policy,
        destination_root: destRoot,
        staging_root: stagingRoot,
        preferred_filename: safePreferredFilename,
        collision_policy: s.collisionPolicy,
        existing_destination_filenames: [],
        max_connections: catalog.resource_kind === 'direct_file' ? s.connections : null,
        retry_policy: defaultRetryPolicy(),
        scheduled_at: validSchedIso,
        allow_current_video_for_mix:
          s.allowCurrentVideoForMix || catalog.resource_kind === 'dynamic_mix_radio',
      };
    },
    [options.defaultDir]
  );

  const runPlanning = useCallback(
    async (catalog: NormalizedFormatCatalog, nextSnapshot: AddDownloadV2State) => {
      if (catalog.resource_kind === 'playlist' || catalog.resource_kind === 'unsupported') {
        return;
      }
      const myPlanGen = ++planGenRef.current;
      setState((prev) => ({
        ...prev,
        phase: 'PLANNING',
        statusAnnouncement: 'Updating format plan…',
      }));

      try {
        const req = buildPlanningRequest(catalog, nextSnapshot);
        const assessed: FormatPlanWithCapability = await client.planAndAssessV2(catalog, req);
        if (!mountedRef.current || myPlanGen !== planGenRef.current) return;

        setState((prev) => {
          const isDirect = catalog.resource_kind === 'direct_file';
          let updatedFilename = prev.filename;
          if (assessed.result.outcome === 'selected') {
            const backendName = assessed.result.task_plan.output_plan.final_filename;
            const targetExt = formatOutputContainerExtension(
              assessed.result.task_plan.output_plan.container
            );
            if (!prev.filenameManuallyEdited || !prev.filename.trim()) {
              updatedFilename = backendName;
            } else {
              updatedFilename = applySafeFilenameExtension(prev.filename, targetExt, isDirect);
            }
          }

          return {
            ...prev,
            phase:
              assessed.result.outcome === 'selected' ? 'READY_TO_SUBMIT' : 'SELECTING_FORMAT',
            planResult: assessed.result,
            execution: assessed.execution,
            filename: updatedFilename,
            filenameError: validateFilenameClient(updatedFilename),
            errorMessage: null,
            errorRecoveryHint: null,
            statusAnnouncement:
              assessed.result.outcome === 'selected'
                ? 'Format plan ready.'
                : 'Selected quality requires re-selection.',
          };
        });
      } catch (err) {
        if (!mountedRef.current || myPlanGen !== planGenRef.current) return;
        const norm = normalizeIpcError(err);
        setState((prev) => ({
          ...prev,
          phase: 'SELECTING_FORMAT',
          planResult: null,
          execution: {
            capability: 'UNSUPPORTED',
            can_start_now: false,
            can_queue: false,
            can_schedule: false,
            supports_custom_connections: false,
            max_supported_connections: 1,
            reason: norm.userMessage,
          },
          errorMessage: norm.userMessage,
          errorRecoveryHint: 'Adjust format, output container, or filename and retry.',
          errorRetryable: norm.retryable,
        }));
      }
    },
    [buildPlanningRequest, client]
  );

  const fetchSafeThumbnail = useCallback(
    async (rawThumbUrl: string | null | undefined, expectedDiscoveryGen: number) => {
      const myThumbGen = ++thumbGenRef.current;
      if (!rawThumbUrl) {
        setState((prev) => ({ ...prev, thumbnailDataUri: null }));
        return;
      }
      if (isSafeRasterDataUri(rawThumbUrl)) {
        setState((prev) => ({ ...prev, thumbnailDataUri: rawThumbUrl }));
        return;
      }
      const dataUri = await client.fetchSafeThumbnailV2(rawThumbUrl);
      if (
        !mountedRef.current ||
        myThumbGen !== thumbGenRef.current ||
        expectedDiscoveryGen !== discoveryGenRef.current
      ) {
        return;
      }
      setState((prev) => ({ ...prev, thumbnailDataUri: dataUri }));
    },
    [client]
  );

  const detectUrl = useCallback(
    async (
      rawUrlOverride?: string,
      opts?: {
        forceRefresh?: boolean;
        playlistMode?: PlaylistSelectionMode;
        allowCurrentVideoForMix?: boolean;
      }
    ) => {
      const rawUrl = (rawUrlOverride ?? stateRef.current.urlInput).trim();
      if (!rawUrl) {
        setState((prev) => ({
          ...prev,
          phase: 'EMPTY',
          validationError: 'Please enter a valid http:// or https:// download URL.',
        }));
        return;
      }

      // Prevent duplicate concurrent discovery for the exact same URL unless forced or mode changed
      if (
        !opts?.forceRefresh &&
        !opts?.playlistMode &&
        stateRef.current.phase === 'DISCOVERING' &&
        inFlightUrlRef.current === rawUrl
      ) {
        return;
      }

      await cancelInFlightDiscovery();
      const myGen = ++discoveryGenRef.current;
      inFlightUrlRef.current = rawUrl;
      const clientReqId = `req_${myGen}_${Date.now()}`;
      activeRequestIdRef.current = clientReqId;

      setState((prev) => ({
        ...prev,
        urlInput: rawUrlOverride !== undefined ? rawUrlOverride : prev.urlInput,
        phase: 'VALIDATING',
        validationError: null,
        errorMessage: null,
        errorRecoveryHint: null,
        errorRetryable: false,
        activeRequestId: clientReqId,
        discovery: null,
        catalog: null,
        planResult: null,
        execution: null,
        thumbnailDataUri: null,
        allowCurrentVideoForMix: opts?.allowCurrentVideoForMix ?? false,
        statusAnnouncement: 'Validating URL…',
      }));

      // Step 1: Fast local Rust input validation & classification (< 1ms)
      let classified: ValidatedDownloadInput;
      try {
        classified = await client.classifyDownloadInputV2(rawUrl);
        if (!mountedRef.current || myGen !== discoveryGenRef.current) return;
      } catch (err) {
        if (!mountedRef.current || myGen !== discoveryGenRef.current) return;
        const norm = normalizeIpcError(err, 'validation');
        inFlightUrlRef.current = null;
        activeRequestIdRef.current = null;
        setState((prev) => ({
          ...prev,
          phase: 'ERROR',
          validationError: norm.userMessage,
          errorMessage: norm.userMessage,
          errorRecoveryHint: 'Check the URL syntax and ensure it uses http:// or https://.',
          errorRetryable: false,
          activeRequestId: null,
          statusAnnouncement: `Validation failed: ${norm.userMessage}`,
        }));
        return;
      }

      // Step 2: Start cancellable Rust metadata discovery
      setState((prev) => ({
        ...prev,
        phase: 'DISCOVERING',
        classification: classified,
        statusAnnouncement: 'Detecting source and available formats…',
      }));

      let discovery: DiscoveryResult;
      try {
        discovery = await client.startDiscoveryV2({
          url: rawUrl,
          force_refresh: opts?.forceRefresh ?? false,
          session_key: sessionKeyRef.current,
          playlist_mode: opts?.playlistMode ?? 'auto_safe',
          max_playlist_items: 50,
          timeout_ms: 30_000,
        });
        if (!mountedRef.current || myGen !== discoveryGenRef.current || discovery.is_stale) {
          return;
        }
        activeRequestIdRef.current = discovery.request_id || null;
      } catch (err) {
        if (!mountedRef.current || myGen !== discoveryGenRef.current) return;
        const norm = normalizeIpcError(err);
        inFlightUrlRef.current = null;
        activeRequestIdRef.current = null;
        setState((prev) => ({
          ...prev,
          phase: norm.kind === 'cancelled' ? 'CANCELED' : 'ERROR',
          errorMessage: norm.kind === 'cancelled' ? null : norm.userMessage,
          errorRecoveryHint:
            norm.kind === 'cancelled'
              ? null
              : 'Verify network connectivity or External Tools, then retry.',
          errorRetryable: norm.retryable,
          activeRequestId: null,
          statusAnnouncement:
            norm.kind === 'cancelled' ? 'Detection canceled.' : `Detection error: ${norm.userMessage}`,
        }));
        return;
      }

      inFlightUrlRef.current = null;
      activeRequestIdRef.current = null;

      if (discovery.status === 'cancelled') {
        setState((prev) => ({
          ...prev,
          phase: 'CANCELED',
          discovery,
          activeRequestId: null,
          statusAnnouncement: 'Detection canceled.',
        }));
        return;
      }

      if (discovery.status === 'failed' || discovery.status === 'unsupported') {
        const msg =
          discovery.error?.user_message ||
          'This resource could not be extracted or is unsupported.';
        const hint =
          discovery.error?.recovery_action ||
          'Check the address or try a supported public http/https link.';
        setState((prev) => ({
          ...prev,
          phase: 'ERROR',
          discovery,
          activeRequestId: null,
          errorMessage: msg,
          errorRecoveryHint: hint,
          errorRetryable: discovery.error?.retryable ?? true,
          statusAnnouncement: `Detection failed: ${msg}`,
        }));
        return;
      }

      // Kick off safe SSRF-checked thumbnail fetch in background (never blocks controls)
      void fetchSafeThumbnail(discovery.metadata?.thumbnail_url, myGen);

      // Playlist-only or ambiguous disambiguation without formats -> show banner & preview immediately
      if (
        discovery.resource_kind === 'playlist' ||
        (discovery.status === 'requires_disambiguation' && discovery.formats.length === 0)
      ) {
        setState((prev) => ({
          ...prev,
          phase: 'DETECTED',
          discovery,
          catalog: null,
          planResult: null,
          execution: {
            capability: 'UNSUPPORTED',
            can_start_now: false,
            can_queue: false,
            can_schedule: false,
            supports_custom_connections: false,
            max_supported_connections: 1,
            reason:
              discovery.resource_kind === 'playlist'
                ? 'Choose playlist intent or open the bounded Playlist Downloader.'
                : 'Select whether to inspect the single video or the playlist.',
          },
          activeRequestId: null,
          statusAnnouncement: 'Playlist or ambiguous link detected.',
        }));
        return;
      }

      // Step 3: Build authoritative normalized format catalog in Rust
      let catalog: NormalizedFormatCatalog;
      try {
        catalog = await client.buildFormatCatalogV2(discovery);
        if (!mountedRef.current || myGen !== discoveryGenRef.current) return;
      } catch (err) {
        if (!mountedRef.current || myGen !== discoveryGenRef.current) return;
        const norm = normalizeIpcError(err);
        setState((prev) => ({
          ...prev,
          phase: 'ERROR',
          discovery,
          activeRequestId: null,
          errorMessage: norm.userMessage,
          errorRecoveryHint: 'Retry detection to refresh available formats.',
          errorRetryable: true,
        }));
        return;
      }

      const initialTab: MediaModeTab =
        catalog.resource_kind === 'audio_resource' ? 'audio' : 'video';
      const defaultLang =
        catalog.formats.find((f) => f.audio?.is_default && f.audio.language)?.audio?.language ??
        catalog.audio_languages?.[0] ??
        null;

      const suggestedFilename =
        discovery.metadata?.direct_probe?.suggested_filename ||
        catalog.title ||
        '';

      const nextSnap: AddDownloadV2State = {
        ...stateRef.current,
        phase: 'DETECTED',
        classification: classified,
        discovery,
        catalog,
        thumbnailDataUri: isSafeRasterDataUri(discovery.metadata?.thumbnail_url)
          ? discovery.metadata.thumbnail_url
          : stateRef.current.thumbnailDataUri,
        activeRequestId: null,
        activeTab: options.initialTab ?? initialTab,
        videoPrefs: {
          selectionKey: 'best_quality',
          explicitAudioFormatId: null,
          requestedContainer: null,
          videoOnly: false,
          allowTranscode: false,
        },
        audioPrefs: {
          ...stateRef.current.audioPrefs,
          profileChoice: options.initialAudioProfile ?? stateRef.current.audioPrefs.profileChoice,
          preferredLanguage: defaultLang,
        },
        filename: suggestedFilename,
        filenameManuallyEdited: false,
        filenameError: validateFilenameClient(suggestedFilename),
        allowCurrentVideoForMix:
          opts?.allowCurrentVideoForMix ?? discovery.resource_kind === 'dynamic_mix_radio',
        errorMessage: null,
        errorRecoveryHint: null,
        statusAnnouncement: `Detected ${catalog.title || 'resource'}.`,
      };

      setState(nextSnap);
      await runPlanning(catalog, nextSnap);
    },
    [cancelInFlightDiscovery, client, fetchSafeThumbnail, runPlanning]
  );

  // Auto-detect when opened with a prefilled URL (e.g. Browser Companion handoff or query param)
  const initialDetectedRef = useRef(false);
  useEffect(() => {
    if (!initialDetectedRef.current && options.initialUrl?.trim()) {
      initialDetectedRef.current = true;
      void detectUrl(options.initialUrl.trim());
    }
  }, [detectUrl, options.initialUrl]);

  const setUrlInput = useCallback(
    (nextUrl: string, opts?: { scheduleDebounce?: boolean }) => {
      // Cancel any active discovery whenever the user modifies the URL
      if (stateRef.current.phase === 'DISCOVERING' || stateRef.current.phase === 'VALIDATING') {
        void cancelInFlightDiscovery();
      } else if (debounceTimerRef.current !== null) {
        clearTimeout(debounceTimerRef.current);
        debounceTimerRef.current = null;
      }

      const trimmed = nextUrl.trim();
      setState((prev) => ({
        ...prev,
        urlInput: nextUrl,
        phase: trimmed ? 'URL_EDITING' : 'EMPTY',
        validationError: null,
        errorMessage: null,
        errorRecoveryHint: null,
        classification: null,
        discovery: null,
        catalog: null,
        planResult: null,
        execution: null,
        thumbnailDataUri: null,
        submittedJob: null,
      }));

      // Controlled debouncing ONLY for complete http(s) URLs pasted/typed cleanly
      if (opts?.scheduleDebounce && /^https?:\/\/[^\s]{4,}$/i.test(trimmed)) {
        debounceTimerRef.current = setTimeout(() => {
          debounceTimerRef.current = null;
          if (mountedRef.current && stateRef.current.urlInput.trim() === trimmed) {
            void detectUrl(trimmed);
          }
        }, 450);
      }
    },
    [cancelInFlightDiscovery, detectUrl]
  );

  const clearUrl = useCallback(async () => {
    await cancelInFlightDiscovery();
    setState((prev) => ({
      ...prev,
      phase: 'EMPTY',
      urlInput: '',
      validationError: null,
      classification: null,
      activeRequestId: null,
      discovery: null,
      catalog: null,
      thumbnailDataUri: null,
      planResult: null,
      execution: null,
      filename: '',
      filenameManuallyEdited: false,
      filenameError: null,
      errorMessage: null,
      errorRecoveryHint: null,
      submittedJob: null,
      statusAnnouncement: 'URL cleared.',
    }));
  }, [cancelInFlightDiscovery]);

  const cancelDiscovery = useCallback(async () => {
    await cancelInFlightDiscovery();
    setState((prev) => ({
      ...prev,
      phase: 'CANCELED',
      activeRequestId: null,
      statusAnnouncement: 'Detection canceled.',
    }));
  }, [cancelInFlightDiscovery]);

  const useCurrentVideo = useCallback(async () => {
    const singleUrl =
      stateRef.current.classification?.youtube?.single_video_canonical_url ||
      (stateRef.current.discovery?.ambiguity.kind === 'video_and_playlist'
        ? stateRef.current.discovery.ambiguity.video_canonical_url
        : null) ||
      stateRef.current.discovery?.source.canonical_url ||
      stateRef.current.urlInput.trim();

    if (!singleUrl) return;
    await detectUrl(singleUrl, {
      forceRefresh: false,
      playlistMode: 'single_video_only',
      allowCurrentVideoForMix: true,
    });
  }, [detectUrl]);

  const inspectPlaylist = useCallback(async () => {
    const playlistUrl =
      stateRef.current.classification?.youtube?.playlist_canonical_url ||
      (stateRef.current.discovery?.ambiguity.kind === 'video_and_playlist'
        ? stateRef.current.discovery.ambiguity.playlist_canonical_url
        : null) ||
      stateRef.current.urlInput.trim();

    if (!playlistUrl) return;
    await detectUrl(playlistUrl, {
      forceRefresh: false,
      playlistMode: 'explicit_playlist_preview',
    });
  }, [detectUrl]);

  const replanWithUpdate = useCallback(
    (updater: (prev: AddDownloadV2State) => AddDownloadV2State) => {
      const next = updater(stateRef.current);
      setState(next);
      if (next.catalog) {
        void runPlanning(next.catalog, next);
      }
    },
    [runPlanning]
  );

  const setActiveTab = useCallback(
    (tab: MediaModeTab) => {
      replanWithUpdate((prev) => {
        if (prev.activeTab === tab) return prev;
        return { ...prev, activeTab: tab };
      });
    },
    [replanWithUpdate]
  );

  const updateVideoPrefs = useCallback(
    (patch: Partial<VideoTabPreferences>) => {
      replanWithUpdate((prev) => ({
        ...prev,
        videoPrefs: { ...prev.videoPrefs, ...patch },
      }));
    },
    [replanWithUpdate]
  );

  const updateAudioPrefs = useCallback(
    (patch: Partial<AudioTabPreferences>) => {
      replanWithUpdate((prev) => ({
        ...prev,
        audioPrefs: { ...prev.audioPrefs, ...patch },
      }));
    },
    [replanWithUpdate]
  );

  const setFilename = useCallback((value: string) => {
    const fnErr = validateFilenameClient(value);
    setState((prev) => ({
      ...prev,
      filename: value,
      filenameManuallyEdited: true,
      filenameError: fnErr,
    }));
  }, []);

  const commitFilenameReplan = useCallback(() => {
    const cur = stateRef.current;
    if (cur.catalog && cur.filenameError === null) {
      void runPlanning(cur.catalog, cur);
    }
  }, [runPlanning]);

  const setDestinationDir = useCallback(
    (dir: string) => {
      const dirErr = validateDestinationClient(dir);
      replanWithUpdate((prev) => ({
        ...prev,
        destinationDir: dir,
        destinationError: dirErr,
      }));
    },
    [replanWithUpdate]
  );

  const browseDestination = useCallback(async () => {
    try {
      const picked = await client.pickDestinationDirectory(stateRef.current.destinationDir);
      if (picked && mountedRef.current) {
        setDestinationDir(picked);
      }
    } catch (err) {
      if (!mountedRef.current) return;
      const norm = normalizeIpcError(err);
      setState((prev) => ({
        ...prev,
        destinationError: norm.userMessage,
      }));
    }
  }, [client, setDestinationDir]);

  const setCollisionPolicy = useCallback(
    (collisionPolicy: CollisionPolicy) => {
      replanWithUpdate((prev) => ({ ...prev, collisionPolicy }));
    },
    [replanWithUpdate]
  );

  const setConnections = useCallback(
    (connections: number) => {
      const clamped = Math.min(32, Math.max(1, Math.round(connections)));
      replanWithUpdate((prev) => ({ ...prev, connections: clamped }));
    },
    [replanWithUpdate]
  );

  const setPriority = useCallback((priority: 'high' | 'normal' | 'low') => {
    setState((prev) => ({ ...prev, priority }));
  }, []);

  const setScheduling = useCallback(
    (patch: { isScheduled?: boolean; scheduledDate?: string; scheduledTime?: string }) => {
      replanWithUpdate((prev) => ({
        ...prev,
        isScheduled: patch.isScheduled ?? prev.isScheduled,
        scheduledDate: patch.scheduledDate ?? prev.scheduledDate,
        scheduledTime: patch.scheduledTime ?? prev.scheduledTime,
      }));
    },
    [replanWithUpdate]
  );

  const submitDownload = useCallback(
    async (startImmediately: boolean) => {
      const cur = stateRef.current;
      if (cur.phase === 'SUBMITTING') return;

      const exec = cur.execution;
      const planned = extractPlannedSelection(cur.planResult);
      if (!planned || !exec) {
        setState((prev) => ({
          ...prev,
          errorMessage: 'Cannot submit without a validated backend download plan.',
        }));
        return;
      }

      const sched = computeScheduledIso(cur.isScheduled, cur.scheduledDate, cur.scheduledTime);
      if (cur.isScheduled) {
        if (sched.isInvalid || !sched.iso || sched.isInPast) {
          setState((prev) => ({
            ...prev,
            errorMessage: 'Please select a valid future date and time before scheduling.',
          }));
          return;
        }
        if (!exec.can_schedule) {
          setState((prev) => ({
            ...prev,
            errorMessage: exec.reason,
          }));
          return;
        }
      } else if (startImmediately && !exec.can_start_now) {
        setState((prev) => ({ ...prev, errorMessage: exec.reason }));
        return;
      } else if (!startImmediately && !exec.can_queue) {
        setState((prev) => ({ ...prev, errorMessage: exec.reason }));
        return;
      }

      const fnErr = validateFilenameClient(cur.filename);
      const dirErr = validateDestinationClient(cur.destinationDir);
      if (fnErr || dirErr) {
        setState((prev) => ({
          ...prev,
          filenameError: fnErr,
          destinationError: dirErr,
          errorMessage: fnErr || dirErr,
        }));
        return;
      }

      setState((prev) => ({
        ...prev,
        phase: 'SUBMITTING',
        errorMessage: null,
        statusAnnouncement: cur.isScheduled
          ? 'Scheduling download…'
          : startImmediately
            ? 'Starting download…'
            : 'Adding download to queue…',
      }));

      try {
        const isPlannedMedia = planned && planned.task_plan.source_kind !== 'direct_http';
        const job = isPlannedMedia
          ? await client.submitPlannedDownloadV2({
              plan: planned.task_plan,
              destination: cur.destinationDir.trim() || null,
              filename: cur.filename.trim() || planned.task_plan.output_plan.final_filename,
              priority: cur.priority,
              max_connections: exec.supports_custom_connections ? cur.connections : 1,
              start_immediately: cur.isScheduled ? false : startImmediately,
              scheduled_at: cur.isScheduled ? sched.iso : null,
              video_stream_url: planned.task_plan.format_selection?.video_stream_url || null,
              audio_stream_url: planned.task_plan.format_selection?.audio_stream_url || null,
            })
          : await client.submitDirectDownloadV2({
              url: planned.task_plan.source.canonical_url,
              destination: cur.destinationDir.trim() || null,
              filename: cur.filename.trim() || planned.task_plan.output_plan.final_filename,
              priority: cur.priority,
              max_connections: exec.supports_custom_connections ? cur.connections : 1,
              start_immediately: cur.isScheduled ? false : startImmediately,
              scheduled_at: cur.isScheduled ? sched.iso : null,
            });
        if (!mountedRef.current) return;
        setState((prev) => ({
          ...prev,
          phase: 'QUEUED',
          submittedJob: job,
          statusAnnouncement: cur.isScheduled
            ? `Scheduled ${job.filename}.`
            : startImmediately
              ? `Started ${job.filename}.`
              : `Added ${job.filename} to queue.`,
        }));
        options.onSubmitted?.(job, cur.isScheduled ? false : startImmediately);
      } catch (err) {
        if (!mountedRef.current) return;
        const norm = normalizeIpcError(err);
        setState((prev) => ({
          ...prev,
          phase: 'READY_TO_SUBMIT',
          errorMessage: norm.userMessage,
          errorRecoveryHint: 'Review output folder, filename, or network status and retry.',
          errorRetryable: norm.retryable,
        }));
      }
    },
    [client, options]
  );

  return {
    state,
    setUrlInput,
    clearUrl,
    detectUrl,
    cancelDiscovery,
    useCurrentVideo,
    inspectPlaylist,
    setActiveTab,
    updateVideoPrefs,
    updateAudioPrefs,
    setFilename,
    commitFilenameReplan,
    setDestinationDir,
    browseDestination,
    setCollisionPolicy,
    setConnections,
    setPriority,
    setScheduling,
    submitDownload,
  };
}
