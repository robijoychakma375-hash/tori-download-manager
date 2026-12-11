/**
 * Typed Tauri IPC Client for Download System V2 (Gate 38.4 Phase 15).
 *
 * Security & reliability guarantees:
 * - Static allowlisted command names only (never accepts user-supplied command names).
 * - Strict TypeScript request/response/error typing (zero `any` propagation).
 * - Timeout protection & cancellation forwarding (`cancel_discovery_v2`).
 * - Redacts URL credentials and sensitive tokens from normalized UI errors and never logs secrets.
 * - Injectable transport seam strictly via explicit component prop (`client?: DownloadV2IpcClient`)
 *   for isolated unit/component tests and privacy-safe QA harnesses — zero global window hooks.
 */

import { invoke } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';
import type { DownloadJob } from '../types';
import type {
  DiscoveryResult,
  FormatPlanWithCapability,
  FormatSelectionRequest,
  FormatSelectionResult,
  NormalizedFormatCatalog,
  RuntimeExecutionAssessment,
  StartDiscoveryV2Request,
  SubmitDirectDownloadV2Request,
  SubmitPlannedDownloadV2Request,
  TaskSnapshotV2,
  ToolCapabilitiesSnapshot,
  ValidatedDownloadInput,
  ValidatedSelectionPlan,
} from '../types/downloadV2';

export type IpcErrorKind =
  | 'validation'
  | 'timeout'
  | 'cancelled'
  | 'backend'
  | 'unavailable';

export interface TypedIpcError {
  kind: IpcErrorKind;
  userMessage: string;
  retryable: boolean;
}

const DEFAULT_IPC_TIMEOUT_MS = 35_000;
const QUICK_IPC_TIMEOUT_MS = 10_000;

/** Removes userinfo credentials, sensitive query params, and stack traces before showing errors in UI. */
export function sanitizeUserErrorMessage(raw: unknown): string {
  const rawStr =
    raw instanceof Error
      ? raw.message
      : typeof raw === 'string'
        ? raw
        : typeof raw === 'object' && raw !== null && 'message' in raw
          ? String((raw as { message: unknown }).message)
          : 'An unexpected operation error occurred.';

  const firstLine = rawStr.split(/\r?\n/)[0]?.trim() || 'An unexpected operation error occurred.';
  const withoutCreds = firstLine.replace(/(https?:\/\/)([^/\s@]+)@/gi, '$1[redacted]@');
  const withoutSecrets = withoutCreds.replace(
    /([?&](?:token|sig|signature|auth|key|apikey|api_key|password|passwd|secret|cookie|session|x-amz-signature)=)([^&\s]+)/gi,
    '$1[redacted]'
  );
  // Strip any Rust internal panic or file-line stack trace fragments
  const withoutTrace = withoutSecrets.replace(/panicked at .*$/i, 'Backend operation failed safely.');
  return withoutTrace.slice(0, 320);
}

export function normalizeIpcError(err: unknown, fallbackKind: IpcErrorKind = 'backend'): TypedIpcError {
  if (
    typeof err === 'object' &&
    err !== null &&
    'kind' in err &&
    'userMessage' in err &&
    'retryable' in err
  ) {
    return err as TypedIpcError;
  }
  const msg = sanitizeUserErrorMessage(err);
  const lower = msg.toLowerCase();
  if (lower.includes('timed out') || lower.includes('timeout')) {
    return { kind: 'timeout', userMessage: msg, retryable: true };
  }
  if (lower.includes('cancel')) {
    return { kind: 'cancelled', userMessage: 'Operation was canceled.', retryable: false };
  }
  if (
    lower.includes('invalid') ||
    lower.includes('unsupported protocol') ||
    lower.includes('must not') ||
    lower.includes('rejected')
  ) {
    return { kind: 'validation', userMessage: msg, retryable: false };
  }
  return {
    kind: fallbackKind,
    userMessage: msg,
    retryable: fallbackKind === 'timeout' || fallbackKind === 'backend',
  };
}

function withTimeout<T>(promise: Promise<T>, timeoutMs: number, label: string): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const timer = setTimeout(() => {
      reject({
        kind: 'timeout',
        userMessage: `${label} timed out after ${Math.round(timeoutMs / 1000)}s. You can retry safely.`,
        retryable: true,
      } satisfies TypedIpcError);
    }, timeoutMs);

    promise.then(
      (value) => {
        clearTimeout(timer);
        resolve(value);
      },
      (err) => {
        clearTimeout(timer);
        reject(normalizeIpcError(err));
      }
    );
  });
}

export interface DownloadV2IpcClient {
  classifyDownloadInputV2(url: string): Promise<ValidatedDownloadInput>;
  startDiscoveryV2(request: StartDiscoveryV2Request): Promise<DiscoveryResult>;
  cancelDiscoveryV2(requestId: string): Promise<boolean>;
  probeToolCapabilitiesV2(): Promise<ToolCapabilitiesSnapshot>;
  buildFormatCatalogV2(discovery: DiscoveryResult): Promise<NormalizedFormatCatalog>;
  planFormatSelectionV2(
    catalog: NormalizedFormatCatalog,
    request: FormatSelectionRequest
  ): Promise<FormatSelectionResult>;
  evaluateExecutionCapabilityV2(
    plan: ValidatedSelectionPlan
  ): Promise<RuntimeExecutionAssessment>;
  planAndAssessV2(
    catalog: NormalizedFormatCatalog,
    request: FormatSelectionRequest
  ): Promise<FormatPlanWithCapability>;
  submitDirectDownloadV2(request: SubmitDirectDownloadV2Request): Promise<DownloadJob>;
  submitPlannedDownloadV2(request: SubmitPlannedDownloadV2Request): Promise<DownloadJob>;
  fetchSafeThumbnailV2(url: string): Promise<string | null>;
  getDefaultDownloadDir(): Promise<string>;
  pickDestinationDirectory(defaultPath?: string): Promise<string | null>;
  rescheduleDownload(id: string, scheduledAt: string | null): Promise<void>;
  getTasksSnapshotV2(): Promise<TaskSnapshotV2[]>;
}

/** Validates that a thumbnail URI is strictly a safe base64 raster data URI (no raw remote URLs or SVG). */
export function isSafeRasterDataUri(uri?: string | null): uri is string {
  if (!uri) return false;
  return /^data:image\/(?:png|jpeg|webp|gif);base64,[A-Za-z0-9+/=]+$/.test(uri);
}

/** Real Tauri IPC adapter backed exclusively by allowlisted Rust commands. */
export const tauriDownloadV2Client: DownloadV2IpcClient = {
  async classifyDownloadInputV2(url: string): Promise<ValidatedDownloadInput> {
    return withTimeout(
      invoke<ValidatedDownloadInput>('classify_download_input_v2', { url }),
      QUICK_IPC_TIMEOUT_MS,
      'URL validation'
    );
  },

  async startDiscoveryV2(request: StartDiscoveryV2Request): Promise<DiscoveryResult> {
    const timeoutMs = Math.max(5_000, (request.timeout_ms ?? 30_000) + 5_000);
    return withTimeout(
      invoke<DiscoveryResult>('start_discovery_v2', { request }),
      timeoutMs,
      'Metadata discovery'
    );
  },

  async cancelDiscoveryV2(requestId: string): Promise<boolean> {
    if (!requestId.trim()) return false;
    try {
      return await withTimeout(
        invoke<boolean>('cancel_discovery_v2', { requestId }),
        QUICK_IPC_TIMEOUT_MS,
        'Cancel discovery'
      );
    } catch {
      return false;
    }
  },

  async probeToolCapabilitiesV2(): Promise<ToolCapabilitiesSnapshot> {
    return withTimeout(
      invoke<ToolCapabilitiesSnapshot>('probe_tool_capabilities_v2'),
      QUICK_IPC_TIMEOUT_MS,
      'Tool capability probe'
    );
  },

  async buildFormatCatalogV2(discovery: DiscoveryResult): Promise<NormalizedFormatCatalog> {
    return withTimeout(
      invoke<NormalizedFormatCatalog>('build_format_catalog_v2', { discovery }),
      QUICK_IPC_TIMEOUT_MS,
      'Format catalog build'
    );
  },

  async planFormatSelectionV2(
    catalog: NormalizedFormatCatalog,
    request: FormatSelectionRequest
  ): Promise<FormatSelectionResult> {
    return withTimeout(
      invoke<FormatSelectionResult>('plan_format_selection_v2', { catalog, request }),
      QUICK_IPC_TIMEOUT_MS,
      'Format planning'
    );
  },

  async evaluateExecutionCapabilityV2(
    plan: ValidatedSelectionPlan
  ): Promise<RuntimeExecutionAssessment> {
    return withTimeout(
      invoke<RuntimeExecutionAssessment>('evaluate_execution_capability_v2', { plan }),
      QUICK_IPC_TIMEOUT_MS,
      'Execution capability check'
    );
  },

  async planAndAssessV2(
    catalog: NormalizedFormatCatalog,
    request: FormatSelectionRequest
  ): Promise<FormatPlanWithCapability> {
    return withTimeout(
      invoke<FormatPlanWithCapability>('plan_and_assess_v2', { catalog, request }),
      DEFAULT_IPC_TIMEOUT_MS,
      'Format planning'
    );
  },

  async submitDirectDownloadV2(request: SubmitDirectDownloadV2Request): Promise<DownloadJob> {
    return withTimeout(
      invoke<DownloadJob>('submit_direct_download_v2', { request }),
      DEFAULT_IPC_TIMEOUT_MS,
      'Download submission'
    );
  },

  async submitPlannedDownloadV2(request: SubmitPlannedDownloadV2Request): Promise<DownloadJob> {
    return withTimeout(
      invoke<DownloadJob>('submit_planned_download_v2', { request }),
      DEFAULT_IPC_TIMEOUT_MS,
      'Planned download submission'
    );
  },

  async fetchSafeThumbnailV2(url: string): Promise<string | null> {
    if (isSafeRasterDataUri(url)) return url;
    try {
      const result = await withTimeout(
        invoke<string | null>('fetch_safe_thumbnail_v2', { url }),
        QUICK_IPC_TIMEOUT_MS,
        'Thumbnail fetch'
      );
      return isSafeRasterDataUri(result) ? result : null;
    } catch {
      return null;
    }
  },

  async getDefaultDownloadDir(): Promise<string> {
    return withTimeout(
      invoke<string>('get_default_download_dir'),
      QUICK_IPC_TIMEOUT_MS,
      'Default download folder'
    );
  },

  async pickDestinationDirectory(defaultPath?: string): Promise<string | null> {
    try {
      const selected = await open({
        directory: true,
        multiple: false,
        defaultPath: defaultPath && defaultPath.trim() !== '' ? defaultPath : undefined,
      });
      return typeof selected === 'string' && selected.trim() !== '' ? selected : null;
    } catch (err) {
      throw normalizeIpcError(err, 'backend');
    }
  },

  async rescheduleDownload(id: string, scheduledAt: string | null): Promise<void> {
    await withTimeout(
      invoke<void>('reschedule_download', { id, scheduledAt }),
      QUICK_IPC_TIMEOUT_MS,
      'Reschedule download'
    );
  },

  async getTasksSnapshotV2(): Promise<TaskSnapshotV2[]> {
    return withTimeout(
      invoke<TaskSnapshotV2[]>('get_tasks_snapshot_v2'),
      QUICK_IPC_TIMEOUT_MS,
      'Task snapshot resync'
    );
  },
};
