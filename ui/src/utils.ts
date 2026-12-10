import type { AppSettings, DownloadJob } from './types';

export interface FileTypeBadgeSpec {
  c1: string;
  c2: string;
  label: string;
  isVideoIcon?: boolean;
  isDarkText?: boolean;
  darkTextColor?: string;
}

const TY_MAP: Record<string, string> = {
  dmg: 'Programs',
  exe: 'Programs',
  msi: 'Programs',
  bat: 'Programs',
  cmd: 'Programs',
  sh: 'Programs',
  apk: 'Programs',
  iso: 'Compressed',
  zip: 'Compressed',
  rar: 'Compressed',
  '7z': 'Compressed',
  tar: 'Compressed',
  gz: 'Compressed',
  bz2: 'Compressed',
  xz: 'Compressed',
  mp4: 'Video',
  mkv: 'Video',
  webm: 'Video',
  mov: 'Video',
  avi: 'Video',
  flv: 'Video',
  wmv: 'Video',
  m4v: 'Video',
  ts: 'Video',
  mp3: 'Music',
  m4a: 'Music',
  aac: 'Music',
  flac: 'Music',
  ogg: 'Music',
  opus: 'Music',
  wav: 'Music',
  pdf: 'Documents',
  doc: 'Documents',
  docx: 'Documents',
  xls: 'Documents',
  xlsx: 'Documents',
  ppt: 'Documents',
  pptx: 'Documents',
  txt: 'Documents',
  csv: 'Documents',
  md: 'Documents',
};

const MIB = 1048576;
const GIB = 1024 * MIB;
const KIB = 1024;

export function typeOfJob(job: DownloadJob): string {
  if (
    job.job_type === 'live_stream' ||
    job.job_type === 'hls_vod' ||
    job.job_type === 'dash_vod'
  ) {
    return 'Video';
  }
  const ext = job.filename.split('.').pop()?.toLowerCase() || '';
  if (job.job_type === 'managed_media' && !TY_MAP[ext]) {
    return 'Video';
  }
  return TY_MAP[ext] || 'Other';
}

export function fileTypeBadge(job: DownloadJob): FileTypeBadgeSpec {
  const category = typeOfJob(job);
  const ext = (job.filename.split('.').pop() || '').toUpperCase().slice(0, 4);

  if (category === 'Video') {
    return { c1: '#3b82f6', c2: '#0ea5e9', label: '', isVideoIcon: true };
  }
  if (category === 'Music') {
    return { c1: '#ec4899', c2: '#a855f7', label: '♪' };
  }
  if (ext === 'PDF') {
    return {
      c1: '#f5f5f7',
      c2: '#d4d4d8',
      label: 'PDF',
      isDarkText: true,
      darkTextColor: '#e11d48',
    };
  }
  if (category === 'Compressed') {
    return { c1: '#f59e0b', c2: '#dc2626', label: ext || 'ZIP' };
  }
  if (category === 'Programs') {
    return { c1: '#0ea5e9', c2: '#2563eb', label: ext || 'EXE' };
  }
  if (category === 'Documents') {
    return { c1: '#3b82f6', c2: '#1d4ed8', label: ext || 'DOC' };
  }
  return { c1: '#64748b', c2: '#334155', label: ext || 'FILE' };
}

export function fmtB(bytes: number | null | undefined): string {
  if (bytes == null || isNaN(bytes) || bytes < 0) return 'Unknown';
  if (bytes >= GIB) {
    return (bytes / GIB).toFixed(1) + ' GB';
  }
  if (bytes >= MIB) {
    return Math.round(bytes / MIB) + ' MB';
  }
  if (bytes >= KIB) {
    return Math.round(bytes / KIB) + ' KB';
  }
  return bytes + ' B';
}

export function fmtBExact(bytes: number | null | undefined): string {
  if (bytes == null || isNaN(bytes) || bytes < 0) return 'Unknown';
  if (bytes >= GIB) {
    return (bytes / GIB).toFixed(2) + ' GB';
  }
  return (bytes / MIB).toFixed(3) + ' MB';
}

/** Format transfer rate: MB/s for >= 1 MB/s, KB/s only below 1 MB/s (per DESIGN.md). */
export function fmtSp(bps: number | undefined): string {
  if (!bps || bps <= 0) return '';
  if (bps >= MIB) {
    return (bps / MIB).toFixed(1) + ' MB/s';
  }
  return Math.max(1, Math.round(bps / KIB)) + ' KB/s';
}

export function fmtT(seconds: number | null | undefined): string {
  if (seconds == null || isNaN(seconds) || seconds < 0) return '—';
  const s = Math.max(0, Math.ceil(seconds));
  if (s >= 3600) {
    const hrs = Math.floor(s / 3600);
    const mins = Math.round((s % 3600) / 60);
    return `${hrs} hr ${mins} min`;
  }
  if (s >= 60) {
    const mins = Math.ceil(s / 60);
    return `${mins} min`;
  }
  return `${s} sec`;
}

export function formatAdded(isoDate: string): string {
  if (!isoDate) return '';
  try {
    const d = new Date(isoDate);
    if (isNaN(d.getTime())) return isoDate;
    const now = new Date();
    const isToday =
      d.getDate() === now.getDate() &&
      d.getMonth() === now.getMonth() &&
      d.getFullYear() === now.getFullYear();

    const timeStr = d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false });
    if (isToday) {
      return `Today ${timeStr}`;
    }

    const yesterday = new Date(now);
    yesterday.setDate(now.getDate() - 1);
    const isYesterday =
      d.getDate() === yesterday.getDate() &&
      d.getMonth() === yesterday.getMonth() &&
      d.getFullYear() === yesterday.getFullYear();

    if (isYesterday) {
      return 'Yesterday';
    }

    return d.toLocaleDateString([], { month: 'short', day: 'numeric' });
  } catch {
    return isoDate;
  }
}

export function stateLabel(state: string): string {
  switch (state) {
    case 'downloading':
      return 'Downloading';
    case 'paused':
      return 'Paused';
    case 'queued':
      return 'Queued';
    case 'scheduled':
      return 'Scheduled';
    case 'completed':
      return 'Completed';
    case 'failed':
      return 'Failed';
    case 'cancelled':
      return 'Cancelled';
    case 'probing':
      return 'Connecting';
    case 'verifying':
      return 'Verifying';
    case 'pausing':
      return 'Pausing';
    default:
      return state;
  }
}

export function formatScheduledTime(isoDate?: string | null): string {
  if (!isoDate) return '';
  try {
    const d = new Date(isoDate);
    return d.toLocaleString([], {
      month: 'short',
      day: 'numeric',
      hour: '2-digit',
      minute: '2-digit',
    });
  } catch {
    return isoDate;
  }
}

export function normalizeWindowsPathForCompare(raw: string): string {
  let norm = raw.trim().replace(/\//g, '\\').toLowerCase();
  while (norm.length > 3 && norm.endsWith('\\')) {
    norm = norm.slice(0, -1);
  }
  return norm;
}

const LEGACY_PLACEHOLDER_DOWNLOAD_DIR_KEY = ['c:', 'users', 'user', 'downloads'].join('\\');

export function isLegacyPlaceholderDownloadDir(raw: unknown): boolean {
  if (typeof raw !== 'string') return false;
  return normalizeWindowsPathForCompare(raw) === LEGACY_PLACEHOLDER_DOWNLOAD_DIR_KEY;
}

export function isInvalidDownloadDirFallback(raw: unknown): boolean {
  if (typeof raw !== 'string') return true;
  const trimmed = raw.trim();
  return trimmed === '' || trimmed === '.';
}

/**
 * Load cached frontend settings safely without trusting historical hardcoded placeholders.
 */
export function loadStoredSettingsSafe(
  storageGet: (key: string) => string | null,
  defaults: AppSettings
): AppSettings {
  try {
    const raw = storageGet('tori_settings_v2');
    if (raw) {
      const parsed = JSON.parse(raw) as Record<string, unknown>;
      const normalized = normalizeSettings(parsed, defaults);
      if (
        isLegacyPlaceholderDownloadDir(normalized.dir) ||
        isInvalidDownloadDirFallback(normalized.dir)
      ) {
        return { ...normalized, dir: '' };
      }
      return normalized;
    }
  } catch (err) {
    console.error('Failed to parse stored settings:', err);
  }
  return { ...defaults };
}

export interface StartupSettingsIo {
  getEngineSettings: () => Promise<Record<string, unknown> | null>;
  updateEngineSettings: (settings: AppSettings) => Promise<void>;
  getDefaultDownloadDir: () => Promise<string>;
  storageGet: (key: string) => string | null;
  storageSet: (key: string, value: string) => void;
}

export interface StartupSettingsResolutionResult {
  settings: AppSettings;
  persistedToBackend: boolean;
  dirResolutionError: string | null;
}

function formatDirResolutionError(err: unknown): string {
  const msg = err instanceof Error ? err.message : String(err || 'Unknown directory error');
  return msg.trim() || 'Could not resolve default Downloads directory.';
}

/**
 * Deterministic startup resolution of persisted engine settings + default download folder.
 * - Preserves valid existing v1.0.9 / user-configured paths untouched.
 * - Replaces missing or leaked legacy placeholder paths via native `getDefaultDownloadDir`.
 * - Resolves fresh installs BEFORE calling `updateEngineSettings`.
 * - Never persists an invalid placeholder when directory resolution fails.
 */
export async function resolveStartupSettings(
  defaults: AppSettings,
  currentLocalSettings: AppSettings,
  io: StartupSettingsIo
): Promise<StartupSettingsResolutionResult> {
  const migratedKey = 'tori_settings_v104_tray_migrated';
  const singleThemeKey = 'tori_single_theme_migrated_v2';
  const hasTrayMigrated = io.storageGet(migratedKey) === 'true';
  const hasThemeMigrated = io.storageGet(singleThemeKey) === 'true';

  const backendRaw = await io.getEngineSettings();
  if (backendRaw) {
    const hadLegacyKeys =
      'theme' in backendRaw || 'accent' in backendRaw || 'motion' in backendRaw;
    const normalized = normalizeSettings(backendRaw, defaults);
    let needsPersist = !hasTrayMigrated || !hasThemeMigrated || hadLegacyKeys;
    let dirResolutionError: string | null = null;

    if (!hasTrayMigrated) {
      normalized.closeToTray = true;
      io.storageSet(migratedKey, 'true');
    }
    io.storageSet(singleThemeKey, 'true');

    const rawBackendDir = typeof normalized.dir === 'string' ? normalized.dir.trim() : '';
    const isPlaceholder = isLegacyPlaceholderDownloadDir(rawBackendDir);
    const isMissingOrInvalid = isInvalidDownloadDirFallback(rawBackendDir);

    if (isPlaceholder || isMissingOrInvalid) {
      try {
        const resolved = (await io.getDefaultDownloadDir())?.trim() || '';
        if (isInvalidDownloadDirFallback(resolved)) {
          throw new Error('Backend returned an empty or invalid default download directory.');
        }
        const matchesResolved =
          !isMissingOrInvalid &&
          normalizeWindowsPathForCompare(rawBackendDir) ===
            normalizeWindowsPathForCompare(resolved);
        if (!matchesResolved) {
          normalized.dir = resolved;
          needsPersist = true;
        }
      } catch (err) {
        dirResolutionError = formatDirResolutionError(err);
        normalized.dir = '';
        if (isPlaceholder || isMissingOrInvalid) {
          // Refuse to persist an invalid or leaked placeholder directory back to SQLite.
          needsPersist = false;
        }
      }
    }

    try {
      io.storageSet('tori_settings_v2', JSON.stringify(normalized));
    } catch {
      // ignore storage quota errors
    }

    let persistedToBackend = false;
    if (needsPersist) {
      await io.updateEngineSettings(normalized);
      persistedToBackend = true;
    }

    return { settings: normalized, persistedToBackend, dirResolutionError };
  }

  // Fresh install (no backend engine settings in SQLite yet)
  const sanitizedLocal = {
    ...currentLocalSettings,
    dir:
      isLegacyPlaceholderDownloadDir(currentLocalSettings.dir) ||
      isInvalidDownloadDirFallback(currentLocalSettings.dir)
        ? ''
        : currentLocalSettings.dir.trim(),
    closeToTray: true,
  };
  const initial = normalizeSettings(
    sanitizedLocal as unknown as Record<string, unknown>,
    defaults
  );

  let dirResolutionError: string | null = null;
  try {
    const resolved = (await io.getDefaultDownloadDir())?.trim() || '';
    if (isInvalidDownloadDirFallback(resolved)) {
      throw new Error('Backend returned an empty or invalid default download directory.');
    }
    initial.dir = resolved;
  } catch (err) {
    dirResolutionError = formatDirResolutionError(err);
    initial.dir = '';
    return {
      settings: initial,
      persistedToBackend: false,
      dirResolutionError,
    };
  }

  io.storageSet(migratedKey, 'true');
  io.storageSet(singleThemeKey, 'true');
  try {
    io.storageSet('tori_settings_v2', JSON.stringify(initial));
  } catch {
    // ignore storage quota errors
  }

  await io.updateEngineSettings(initial);
  return {
    settings: initial,
    persistedToBackend: true,
    dirResolutionError: null,
  };
}

/**
 * Strip obsolete multi-theme/accent settings while preserving all download & engine preferences.
 */
export function normalizeSettings(
  raw: Record<string, unknown> | null | undefined,
  defaults: AppSettings
): AppSettings {
  if (!raw || typeof raw !== 'object') {
    return { ...defaults };
  }
  const rest = { ...raw } as Record<string, unknown>;
  const legacyMotion = rest.motion;
  delete rest.theme;
  delete rest.accent;
  delete rest.motion;

  return {
    ...defaults,
    ...(rest as Partial<AppSettings>),
    showSpeedGraph:
      typeof rest.showSpeedGraph === 'boolean'
        ? rest.showSpeedGraph
        : defaults.showSpeedGraph ?? true,
    compactRows:
      typeof rest.compactRows === 'boolean'
        ? rest.compactRows
        : defaults.compactRows ?? false,
    lowResourceMode:
      typeof rest.lowResourceMode === 'boolean'
        ? rest.lowResourceMode
        : legacyMotion === true
          ? true
          : (defaults.lowResourceMode ?? false),
    ultraFast:
      typeof rest.ultraFast === 'boolean'
        ? rest.ultraFast
        : defaults.ultraFast ?? true,
    alwaysOnTop: typeof rest.alwaysOnTop === 'boolean' ? rest.alwaysOnTop : true,
    closeToTray: typeof rest.closeToTray === 'boolean' ? rest.closeToTray : true,
  };
}

export function isMediaPageUrl(url: string): boolean {
  if (!url) return false;
  const u = url.trim().toLowerCase();
  return (
    u.includes('youtube.com/watch') ||
    u.includes('youtu.be/') ||
    u.includes('youtube.com/shorts/') ||
    u.includes('facebook.com/reel/') ||
    u.includes('facebook.com/watch') ||
    (u.includes('facebook.com/') && (u.includes('/videos/') || u.includes('/reel/'))) ||
    u.includes('fb.watch/') ||
    u.includes('instagram.com/reel/') ||
    u.includes('instagram.com/p/') ||
    u.includes('vimeo.com/') ||
    u.includes('twitch.tv/') ||
    u.includes('soundcloud.com/') ||
    u.includes('bilibili.com/video/') ||
    u.includes('dailymotion.com/video/') ||
    u.includes('tiktok.com/') ||
    u.includes('twitter.com/') ||
    u.includes('x.com/') ||
    u.includes('reddit.com/r/')
  );
}

export function isTransientCdnUrl(url: string): boolean {
  if (!url) return false;
  const u = url.trim().toLowerCase();
  return (
    u.includes('.fbcdn.net') ||
    u.includes('.cdninstagram.com') ||
    u.includes('.tiktokcdn.com') ||
    u.includes('.googlevideo.com') ||
    u.includes('video.twimg.com') ||
    (u.includes('oe=') && u.includes('oh='))
  );
}

export interface PlaylistInspection {
  isPlaylist: boolean;
  isSupported: boolean;
  type: 'regular' | 'mix' | 'unsupported' | 'none';
  playlistId?: string;
  message?: string;
  canonicalUrl?: string;
}

export function inspectPlaylistUrl(rawUrl: string): PlaylistInspection {
  if (!rawUrl) return { isPlaylist: false, isSupported: false, type: 'none' };
  try {
    const u = new URL(rawUrl);
    const host = u.hostname.toLowerCase();

    if (host.includes('youtube.com') || host.includes('youtu.be')) {
      const listParam = u.searchParams.get('list');
      const startRadio = u.searchParams.get('start_radio');

      if (!listParam) {
        return { isPlaylist: false, isSupported: false, type: 'none' };
      }

      const cleanList = listParam.trim();

      if (
        cleanList.startsWith('RD') ||
        cleanList.startsWith('UL') ||
        startRadio === '1'
      ) {
        return {
          isPlaylist: true,
          isSupported: false,
          type: 'mix',
          playlistId: cleanList,
          message:
            'YouTube Mix/Radio queues are auto-generated dynamic playlists and cannot be downloaded as a fixed batch.',
        };
      }

      if (cleanList === 'WL' || cleanList === 'LL') {
        return {
          isPlaylist: true,
          isSupported: false,
          type: 'unsupported',
          playlistId: cleanList,
          message:
            'Watch Later and Liked Videos are private collections requiring platform authorization.',
        };
      }

      if (
        cleanList.startsWith('PL') ||
        cleanList.startsWith('OLAK') ||
        cleanList.startsWith('UU') ||
        cleanList.startsWith('FL')
      ) {
        return {
          isPlaylist: true,
          isSupported: true,
          type: 'regular',
          playlistId: cleanList,
          canonicalUrl: `https://www.youtube.com/playlist?list=${cleanList}`,
        };
      }

      if (u.pathname === '/playlist' || cleanList.length >= 10) {
        return {
          isPlaylist: true,
          isSupported: true,
          type: 'regular',
          playlistId: cleanList,
          canonicalUrl: `https://www.youtube.com/playlist?list=${cleanList}`,
        };
      }

      return {
        isPlaylist: true,
        isSupported: false,
        type: 'unsupported',
        playlistId: cleanList,
        message: 'Unsupported YouTube playlist collection.',
      };
    }

    if (
      host.includes('soundcloud.com') &&
      u.pathname.includes('/sets/')
    ) {
      return {
        isPlaylist: true,
        isSupported: true,
        type: 'regular',
        canonicalUrl: rawUrl,
      };
    }
  } catch {
    // ignore malformed URL
  }
  return { isPlaylist: false, isSupported: false, type: 'none' };
}
