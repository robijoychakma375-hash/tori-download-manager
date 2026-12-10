import { useEffect, useState, useMemo, useCallback, useRef } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import './App.css';
import type {
  AppSettings,
  DownloadEvent,
  DownloadFilterKey,
  DownloadJob,
  DownloadProgress,
  ExternalToolNotificationEvent,
  PendingPlaylistRequest,
  SortDirection,
  SortField,
  StatusFilterCounts,
} from './types';
import { TitleBar } from './components/TitleBar';
import { SideBar } from './components/SideBar';
import { DownloadTable } from './components/DownloadTable';
import { FooterBar } from './components/FooterBar';
import { SettingsPage, type SettingsSectionKey } from './components/SettingsPage';
import { AboutModal } from './components/AboutModal';
import { ToriIcon } from './components/Icons';
import { AddDownloadV2 } from './components/AddDownloadV2';
import { RescheduleModal } from './components/RescheduleModal';
import { DownloadToast } from './components/DownloadToast';
import { ContextMenu } from './components/ContextMenu';
import { DeleteConfirmModal } from './components/DeleteConfirmModal';
import { PlaylistModal } from './components/PlaylistModal';
import { Gate38_4VisualQaHarness } from './qa/Gate38_4VisualQaHarness';
import { tauriDownloadV2Client } from './ipc/tauriClient';
import {
  inspectPlaylistUrl,
  isInvalidDownloadDirFallback,
  isLegacyPlaceholderDownloadDir,
  isMediaPageUrl,
  loadStoredSettingsSafe,
  normalizeSettings,
  resolveStartupSettings,
} from './utils';
import {
  FALLBACK_APP_VERSION,
  checkForUpdate,
  downloadUpdate,
  fetchAppVersion,
  installUpdateSafe,
  type UpdateStatus,
} from './updater';
import type { Update } from '@tauri-apps/plugin-updater';
import type { TaskProgressEventV2, TaskSnapshotV2 } from './types/downloadV2';

const DEFAULT_SETTINGS: AppSettings = {
  dir: '',
  sort: true,
  con: 16,
  maxa: 4,
  limMode: 'off',
  limV: 256,
  limU: 'KiB/s',
  retries: 3,
  dyn: true,
  mps: 512,
  mpsU: 'KiB',
  ua: '',
  ssl: false,
  lm: false,
  track: true,
  dns: 'System DNS',
  proxy: 'none',
  port: 7070,
  key: 'tori_live_api_key_v2',
  cap: true,
  showSpeedGraph: true,
  compactRows: false,
  lowResourceMode: false,
  ultraFast: true,
  showDownloadPopup: 'always',
  alwaysOnTop: true,
  closeToTray: true,
};

function loadStoredSettings(): AppSettings {
  return loadStoredSettingsSafe((key) => localStorage.getItem(key), DEFAULT_SETTINGS);
}

const DEMO_DOWNLOADS: DownloadJob[] = [
  {
    id: 'demo-1',
    filename: 'Nature_Video_4K.mp4',
    url: 'https://download.example.com/files/Nature_Video_4K.mp4',
    resolved_url: null,
    target_path: 'Downloads\\Nature_Video_4K.mp4',
    temp_path: 'Downloads\\Nature_Video_4K.mp4.tdm-part',
    total_bytes: 1_288_490_188,
    downloaded_bytes: 886_046_720,
    state: 'downloading',
    job_type: 'http_file',
    etag: null,
    last_modified: null,
    is_resumable: true,
    chunk_count: 11,
    priority: 'normal',
    error_message: null,
    created_at: new Date().toISOString(),
    updated_at: new Date().toISOString(),
    speed_bps: 5_033_164,
    eta_seconds: 80,
  },
  {
    id: 'demo-2',
    filename: 'Project_Files.zip',
    url: 'https://download.example.com/files/Project_Files.zip',
    resolved_url: null,
    target_path: 'Downloads\\Project_Files.zip',
    temp_path: 'Downloads\\Project_Files.zip.tdm-part',
    total_bytes: 1_395_864_371,
    downloaded_bytes: 1_395_864_371,
    state: 'completed',
    job_type: 'http_file',
    etag: null,
    last_modified: null,
    is_resumable: true,
    chunk_count: 8,
    priority: 'normal',
    error_message: null,
    created_at: new Date().toISOString(),
    updated_at: new Date().toISOString(),
    speed_bps: 0,
    eta_seconds: null,
  },
  {
    id: 'demo-3',
    filename: 'Study_Material.pdf',
    url: 'https://download.example.com/files/Study_Material.pdf',
    resolved_url: null,
    target_path: 'Downloads\\Study_Material.pdf',
    temp_path: 'Downloads\\Study_Material.pdf.tdm-part',
    total_bytes: 268_435_456,
    downloaded_bytes: 0,
    state: 'failed',
    job_type: 'http_file',
    etag: null,
    last_modified: null,
    is_resumable: true,
    chunk_count: 8,
    priority: 'normal',
    error_message: 'Connection lost',
    created_at: new Date().toISOString(),
    updated_at: new Date().toISOString(),
    speed_bps: 0,
    eta_seconds: null,
  },
];

function computeJobPercent(job: DownloadJob): number {
  if (job.state === 'completed') return 100;
  if (job.overall_percent != null) return Math.min(99.9, Math.max(0, job.overall_percent));
  if (job.total_bytes != null && job.total_bytes > 0) {
    return Math.min(99.9, Math.max(0, ((job.downloaded_bytes || 0) / job.total_bytes) * 100));
  }
  return 0;
}

function parseJobDate(job: DownloadJob): number {
  const ts = Date.parse(job.updated_at || job.created_at || '');
  return Number.isNaN(ts) ? 0 : ts;
}

function matchesStatusFilter(job: DownloadJob, filter: DownloadFilterKey): boolean {
  switch (filter) {
    case 'all':
      return true;
    case 'run':
      return job.state === 'downloading' || job.state === 'probing' || job.state === 'verifying';
    case 'done':
      return job.state === 'completed';
    case 'pause':
      return (
        job.state === 'paused' ||
        job.state === 'queued' ||
        job.state === 'scheduled' ||
        job.state === 'pausing'
      );
    case 'fail':
      return job.state === 'failed' || job.state === 'cancelled';
  }
}

export function App() {
  const urlParams = useMemo(() => new URLSearchParams(window.location.search), []);
  const windowMode = urlParams.get('window');
  const windowJobId = urlParams.get('id');

  const qaScene = import.meta.env.DEV ? urlParams.get('qa_scene') : null;
  if (qaScene) {
    return <Gate38_4VisualQaHarness scene={qaScene} />;
  }

  if (windowMode === 'toast' || windowMode === 'progress') {
    document.documentElement.classList.add('toast-mode');
    return <DownloadToast initialId={windowJobId || undefined} />;
  }

  return <MainWindow urlParams={urlParams} />;
}

function MainWindow({ urlParams }: { urlParams: URLSearchParams }) {
  const isDemoMode = urlParams.get('demo') === '1';
  const [downloads, setDownloads] = useState<DownloadJob[]>(() =>
    isDemoMode ? DEMO_DOWNLOADS : []
  );
  const knownIdsRef = useRef<Set<string>>(new Set());
  const pendingProgressRef = useRef<Map<string, DownloadProgress>>(new Map());
  const pendingV2ProgressRef = useRef<Map<string, TaskProgressEventV2>>(new Map());
  const flushTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const lastFlushTimeRef = useRef<number>(0);
  const lastUnknownReloadRef = useRef<number>(0);
  const urlInputRef = useRef<HTMLInputElement | null>(null);

  const [activeView, setActiveView] = useState<'main' | 'settings'>(() =>
    urlParams.get('modal') === 'settings' ? 'settings' : 'main'
  );
  const [settingsSection, setSettingsSection] = useState<SettingsSectionKey>('engine');
  const [isAboutOpen, setIsAboutOpen] = useState(
    () => urlParams.get('modal') === 'about'
  );

  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => {
    if (!isDemoMode) return new Set();
    return new Set(DEMO_DOWNLOADS.length > 0 ? [DEMO_DOWNLOADS[0].id] : []);
  });
  const [lastFocusedId, setLastFocusedId] = useState<string | null>(null);
  const [currentFilter, setCurrentFilter] = useState<DownloadFilterKey>('all');
  const [sortField, setSortField] = useState<SortField | null>(null);
  const [sortDir, setSortDir] = useState<SortDirection>('desc');

  const [quickUrl, setQuickUrl] = useState('');
  const [quickUrlBad, setQuickUrlBad] = useState(false);
  const [quickSubmitting, setQuickSubmitting] = useState(false);

  const [settings, setSettings] = useState<AppSettings>(() => loadStoredSettings());
  const [defaultDirError, setDefaultDirError] = useState<string | null>(null);
  const settingsRef = useRef(settings);
  useEffect(() => {
    settingsRef.current = settings;
  }, [settings]);

  const [appVersion, setAppVersion] = useState<string>(FALLBACK_APP_VERSION);
  const [updateStatus, setUpdateStatus] = useState<UpdateStatus>({
    state: 'idle',
    currentVersion: FALLBACK_APP_VERSION,
    downloadedBytes: 0,
    totalBytes: 0,
  });
  const [currentUpdate, setCurrentUpdate] = useState<Update | null>(null);
  const [bannerDismissed, setBannerDismissed] = useState(false);

  const [isAddModalOpen, setIsAddModalOpen] = useState(() => {
    try {
      return urlParams.get('modal') === 'add';
    } catch {
      return false;
    }
  });
  const [addModalInitialUrl, setAddModalInitialUrl] = useState<string | undefined>(
    () => urlParams.get('url') || undefined
  );

  const playlistNonceRef = useRef(1);
  const handledPlaylistRequestIdsRef = useRef<Set<string>>(new Set());
  const [playlistModalState, setPlaylistModalState] = useState<{
    url: string;
    requestId?: string;
    supersededRequestIds?: string[];
    nonce: number;
  } | null>(() => {
    try {
      if (urlParams.get('modal') === 'playlist') {
        return {
          url: 'https://www.youtube.com/playlist?list=PL6B3937A5D230E335',
          nonce: 1,
        };
      }
    } catch {
      // ignore
    }
    return null;
  });

  const [deleteConfirmJobs, setDeleteConfirmJobs] = useState<DownloadJob[] | null>(() => {
    try {
      if (urlParams.get('modal') === 'delete') {
        return DEMO_DOWNLOADS.slice(0, 2);
      }
    } catch {
      // ignore
    }
    return null;
  });
  const [rescheduleJob, setRescheduleJob] = useState<DownloadJob | null>(null);
  const [contextMenu, setContextMenu] = useState<{
    x: number;
    y: number;
    job: DownloadJob;
  } | null>(null);
  const [toastMessage, setToastMessage] = useState<string | null>(null);

  const showToast = useCallback((msg: string) => {
    setToastMessage(msg);
    setTimeout(() => {
      setToastMessage((prev) => (prev === msg ? null : prev));
    }, 2400);
  }, []);

  // Single dark theme root classes: low-resource glow toggle & compact rows
  useEffect(() => {
    document.documentElement.classList.toggle('lite', Boolean(settings.lowResourceMode));
    document.documentElement.classList.toggle('compact', Boolean(settings.compactRows));
    document.documentElement.style.backgroundColor = '#0a0710';
  }, [settings.lowResourceMode, settings.compactRows]);

  useEffect(() => {
    fetchAppVersion().then((ver) => {
      setAppVersion(ver);
      setUpdateStatus((prev) => ({ ...prev, currentVersion: ver }));
    });
  }, []);

  const settingsWriteQueueRef = useRef<Promise<void>>(Promise.resolve());
  const handleUpdateSettings = useCallback((rawNext: AppSettings) => {
    const cleanNext = normalizeSettings(rawNext as unknown as Record<string, unknown>, DEFAULT_SETTINGS);
    settingsRef.current = cleanNext;
    setSettings(cleanNext);
    if (
      !isInvalidDownloadDirFallback(cleanNext.dir) &&
      !isLegacyPlaceholderDownloadDir(cleanNext.dir)
    ) {
      setDefaultDirError(null);
    }
    try {
      localStorage.setItem('tori_settings_v2', JSON.stringify(cleanNext));
    } catch (err) {
      console.error('Failed to store settings:', err);
    }
    settingsWriteQueueRef.current = settingsWriteQueueRef.current
      .then(() => invoke<void>('update_engine_settings', { settings: cleanNext }))
      .catch((err) => {
        console.error('Failed to push settings to Rust engine:', err);
      });
  }, []);

  // Deterministic startup settings sync, legacy placeholder cleanup & default directory resolution
  useEffect(() => {
    let active = true;
    const syncSettings = async () => {
      if (isDemoMode) return;
      try {
        const res = await resolveStartupSettings(DEFAULT_SETTINGS, settingsRef.current, {
          getEngineSettings: () =>
            invoke<Record<string, unknown> | null>('get_engine_settings'),
          updateEngineSettings: (next) =>
            invoke<void>('update_engine_settings', { settings: next }),
          getDefaultDownloadDir: () => invoke<string>('get_default_download_dir'),
          storageGet: (key) => {
            try {
              return localStorage.getItem(key);
            } catch {
              return null;
            }
          },
          storageSet: (key, value) => {
            try {
              localStorage.setItem(key, value);
            } catch {
              // ignore
            }
          },
        });
        if (!active) return;
        settingsRef.current = res.settings;
        setSettings(res.settings);
        setDefaultDirError(res.dirResolutionError);
        if (res.dirResolutionError) {
          showToast('Could not resolve default Downloads folder — check Settings');
        }
      } catch (err) {
        console.error('Failed to sync engine settings:', err);
      }
    };
    void syncSettings();
    return () => {
      active = false;
    };
  }, [isDemoMode, showToast]);

  // Unified App Updater logic
  useEffect(() => {
    if (isDemoMode || settings.autoCheckUpdates === false) return;
    const now = Date.now();
    const lastCheck = settings.lastUpdateCheck || 0;
    const remindUntil = settings.remindLaterUntil || 0;
    const oneDayMs = 24 * 60 * 60 * 1000;
    if (now - lastCheck > oneDayMs && now >= remindUntil) {
      checkForUpdate()
        .then((res) => {
          if (res.available && res.update) {
            setCurrentUpdate(res.update);
            setBannerDismissed(false);
            setUpdateStatus((prev) => ({
              ...prev,
              state: 'available',
              newVersion: res.update?.version,
              releaseDate: res.update?.date,
              releaseNotes: res.update?.body,
            }));
          }
        })
        .catch(() => {});
    }
  }, [isDemoMode, settings.autoCheckUpdates, settings.lastUpdateCheck, settings.remindLaterUntil]);

  const handleCheckForUpdates = useCallback(async () => {
    setUpdateStatus((prev) => ({ ...prev, state: 'checking', errorMessage: undefined }));
    handleUpdateSettings({ ...settingsRef.current, lastUpdateCheck: Date.now() });

    const res = await checkForUpdate();
    if (res.error) {
      setUpdateStatus((prev) => ({
        ...prev,
        state: 'error',
        errorMessage: res.error,
      }));
      return;
    }

    if (res.available && res.update) {
      setCurrentUpdate(res.update);
      setBannerDismissed(false);
      setUpdateStatus((prev) => ({
        ...prev,
        state: 'available',
        newVersion: res.update?.version,
        releaseDate: res.update?.date,
        releaseNotes: res.update?.body,
      }));
    } else {
      setCurrentUpdate(null);
      setUpdateStatus((prev) => ({ ...prev, state: 'up_to_date' }));
    }
  }, [handleUpdateSettings]);

  const handleUpdateNow = useCallback(async () => {
    if (!currentUpdate) return;
    setUpdateStatus((prev) => ({
      ...prev,
      state: 'downloading',
      downloadedBytes: 0,
      totalBytes: 0,
    }));
    try {
      await downloadUpdate(currentUpdate, (downloaded, total) => {
        setUpdateStatus((prev) => ({
          ...prev,
          state: 'downloading',
          downloadedBytes: downloaded,
          totalBytes: total,
        }));
      });
      setUpdateStatus((prev) => ({ ...prev, state: 'ready' }));
    } catch (err) {
      setUpdateStatus((prev) => ({
        ...prev,
        state: 'error',
        errorMessage: String(err),
      }));
    }
  }, [currentUpdate]);

  const handleRestartToUpdate = useCallback(async () => {
    if (!currentUpdate) return;
    const installRes = await installUpdateSafe(currentUpdate);
    if (!installRes.success) {
      if (installRes.activeDownloads && installRes.activeDownloads > 0) {
        setUpdateStatus((prev) => ({
          ...prev,
          state: 'blocked_active_downloads',
          activeDownloadsCount: installRes.activeDownloads,
        }));
        showToast('Pause active downloads before restarting to install the update');
      } else {
        setUpdateStatus((prev) => ({
          ...prev,
          state: 'error',
          errorMessage: installRes.error || 'Failed to install update',
        }));
      }
    }
  }, [currentUpdate, showToast]);

  const handleDismissBanner = useCallback(() => {
    setBannerDismissed(true);
    handleUpdateSettings({
      ...settingsRef.current,
      remindLaterUntil: Date.now() + 24 * 60 * 60 * 1000,
    });
  }, [handleUpdateSettings]);

  // Download State Synchronization
  useEffect(() => {
    knownIdsRef.current = new Set(downloads.map((d) => d.id));
  }, [downloads]);

  const loadDownloads = useCallback(async () => {
    if (isDemoMode) {
      setDownloads(DEMO_DOWNLOADS);
      return;
    }
    try {
      const [list, snapshots] = await Promise.all([
        invoke<DownloadJob[]>('list_downloads'),
        invoke<TaskSnapshotV2[]>('get_tasks_snapshot_v2').catch(() => [] as TaskSnapshotV2[]),
      ]);
      const snapMap = new Map((snapshots || []).map((s) => [s.task_id, s]));
      const resolved = (list || []).map((job) => {
        const snap = snapMap.get(job.id);
        if (!snap) return job;
        return {
          ...job,
          v2_stage: snap.stage,
          stage_label: snap.stage_label,
          run_id: snap.run_id,
          seq: snap.seq,
          overall_percent: snap.overall_percent,
          processing_percent: snap.processing_percent,
          speed_bps: snap.speed_bps,
          eta_seconds: snap.eta_seconds,
        };
      });
      knownIdsRef.current = new Set(resolved.map((d) => d.id));
      setDownloads(resolved);
    } catch (err) {
      console.error('Failed to load downloads from SQLite:', err);
      setDownloads([]);
    }
  }, [isDemoMode]);

  const flushPendingProgress = useCallback(() => {
    if (flushTimerRef.current !== null) {
      clearTimeout(flushTimerRef.current);
      flushTimerRef.current = null;
    }
    if (pendingProgressRef.current.size === 0 && pendingV2ProgressRef.current.size === 0) return;

    const batch = new Map(pendingProgressRef.current);
    const v2Batch = new Map(pendingV2ProgressRef.current);
    pendingProgressRef.current.clear();
    pendingV2ProgressRef.current.clear();
    lastFlushTimeRef.current = Date.now();

    setDownloads((prev) => {
      let anyChanged = false;
      const next = prev.map((job) => {
        const v2 = v2Batch.get(job.id);
        if (v2) {
          const currentRunId = job.run_id ?? 0;
          const currentSeq = job.seq ?? 0;
          if (v2.run_id > currentRunId || (v2.run_id === currentRunId && v2.seq > currentSeq)) {
            anyChanged = true;
            return {
              ...job,
              v2_stage: v2.stage,
              stage_label: v2.stage_label,
              seq: v2.seq,
              run_id: v2.run_id,
              downloaded_bytes: v2.downloaded_bytes,
              total_bytes: v2.total_bytes ?? job.total_bytes,
              speed_bps: v2.smoothed_bps,
              eta_seconds: v2.eta_seconds,
              overall_percent: v2.overall_percent,
              processing_percent: v2.processing_percent,
              error_message: v2.error ? v2.error.user_message : job.error_message,
              state:
                v2.stage === 'COMPLETED'
                  ? 'completed'
                  : v2.stage === 'FAILED'
                    ? 'failed'
                    : v2.stage === 'PAUSED'
                      ? 'paused'
                      : v2.stage === 'CANCELED'
                        ? 'cancelled'
                        : job.state,
            };
          }
        }

        const p = batch.get(job.id);
        if (!p) return job;

        const nextTotal = p.total_bytes ?? job.total_bytes;
        const nextErr = p.error_message ?? job.error_message;
        if (
          job.downloaded_bytes === p.downloaded_bytes &&
          job.total_bytes === nextTotal &&
          job.speed_bps === p.speed_bps &&
          job.eta_seconds === p.eta_seconds &&
          job.state === p.state &&
          job.error_message === nextErr
        ) {
          return job;
        }
        anyChanged = true;
        return {
          ...job,
          downloaded_bytes: p.downloaded_bytes,
          total_bytes: nextTotal,
          speed_bps: p.speed_bps,
          eta_seconds: p.eta_seconds,
          state: p.state,
          error_message: nextErr,
        };
      });
      return anyChanged ? next : prev;
    });
  }, []);

  const scheduleProgressFlush = useCallback(() => {
    const intervalMs = document.hidden ? 1500 : 1000;
    const elapsed = Date.now() - lastFlushTimeRef.current;
    if (elapsed >= intervalMs) {
      flushPendingProgress();
      return;
    }
    if (flushTimerRef.current === null) {
      flushTimerRef.current = setTimeout(() => {
        flushTimerRef.current = null;
        flushPendingProgress();
      }, Math.max(16, intervalMs - elapsed));
    }
  }, [flushPendingProgress]);

  const openPlaylistDialog = useCallback(
    (url: string, requestId?: string, supersededRequestIds?: string[]) => {
      const cleanUrl = (url || '').trim();
      if (!cleanUrl) return;
      if (requestId) {
        if (handledPlaylistRequestIdsRef.current.has(requestId)) return;
        handledPlaylistRequestIdsRef.current.add(requestId);
        if (handledPlaylistRequestIdsRef.current.size > 100) {
          const oldest = handledPlaylistRequestIdsRef.current.values().next().value;
          if (oldest) handledPlaylistRequestIdsRef.current.delete(oldest);
        }
      }
      if (supersededRequestIds && supersededRequestIds.length > 0) {
        for (const id of supersededRequestIds) {
          handledPlaylistRequestIdsRef.current.add(id);
        }
      }
      setIsAddModalOpen(false);
      setIsAboutOpen(false);
      setDeleteConfirmJobs(null);
      setContextMenu(null);
      setPlaylistModalState({
        url: cleanUrl,
        requestId,
        supersededRequestIds,
        nonce: ++playlistNonceRef.current,
      });
    },
    []
  );

  const syncPendingPlaylistRequests = useCallback(async () => {
    try {
      const pending = await invoke<PendingPlaylistRequest[]>('take_pending_playlist_requests');
      if (!Array.isArray(pending) || pending.length === 0) return;
      const fresh = pending.filter(
        (req) => req?.request_id && !handledPlaylistRequestIdsRef.current.has(req.request_id)
      );
      if (fresh.length === 0) return;
      const latest = fresh[fresh.length - 1];
      const superseded = fresh.slice(0, -1).map((r) => r.request_id);
      openPlaylistDialog(latest.url, latest.request_id, superseded);
    } catch {
      // ignore outside Tauri
    }
  }, [openPlaylistDialog]);

  useEffect(() => {
    let disposed = false;
    if (!isDemoMode) {
      void (async () => {
        if (!disposed) await loadDownloads();
      })();
    }

    const handleVisibilityChange = () => {
      if (!document.hidden) {
        flushPendingProgress();
        loadDownloads();
        syncPendingPlaylistRequests();
      }
    };
    document.addEventListener('visibilitychange', handleVisibilityChange);

    const unlistenPromise = listen<DownloadEvent>('download-event', (event) => {
      const payload = event.payload;
      if (payload.type === 'V2Progress') {
        const p = payload.payload;
        if (!knownIdsRef.current.has(p.task_id)) {
          const now = Date.now();
          if (now - lastUnknownReloadRef.current > 500) {
            lastUnknownReloadRef.current = now;
            loadDownloads();
          }
        }
        pendingV2ProgressRef.current.set(p.task_id, p);
        scheduleProgressFlush();
      } else if (payload.type === 'Progress') {
        const p = payload.payload;
        if (!knownIdsRef.current.has(p.id)) {
          const now = Date.now();
          if (now - lastUnknownReloadRef.current > 500) {
            lastUnknownReloadRef.current = now;
            loadDownloads();
          }
        }
        pendingProgressRef.current.set(p.id, p);
        scheduleProgressFlush();
      } else if (payload.type === 'StateChanged') {
        const sc = payload.payload;
        const buffered = pendingProgressRef.current.get(sc.id);
        pendingProgressRef.current.delete(sc.id);

        if (!knownIdsRef.current.has(sc.id)) {
          loadDownloads();
        } else {
          setDownloads((prev) =>
            prev.map((job) => {
              if (job.id !== sc.id) return job;
              const isDone = sc.state === 'completed';
              const isPaused = sc.state === 'paused' || sc.state === 'cancelled';
              const baseTotal = buffered?.total_bytes ?? job.total_bytes;
              const baseDownloaded = buffered?.downloaded_bytes ?? job.downloaded_bytes;
              return {
                ...job,
                state: sc.state,
                error_message: sc.error,
                total_bytes: baseTotal,
                speed_bps: isDone || isPaused ? 0 : (buffered?.speed_bps ?? job.speed_bps),
                eta_seconds: isDone || isPaused ? null : (buffered?.eta_seconds ?? job.eta_seconds),
                downloaded_bytes:
                  isDone && baseTotal && baseTotal > 0 ? baseTotal : baseDownloaded,
              };
            })
          );
          if (sc.state === 'completed' || sc.state === 'failed' || sc.state === 'downloading') {
            loadDownloads();
          }
        }
      } else if (payload.type === 'Deleted') {
        const { id } = payload.payload;
        pendingProgressRef.current.delete(id);
        setDownloads((prev) => prev.filter((j) => j.id !== id));
        setSelectedIds((prev) => {
          if (!prev.has(id)) return prev;
          const next = new Set(prev);
          next.delete(id);
          return next;
        });
      } else if (payload.type === 'OpenPlaylistModal') {
        syncPendingPlaylistRequests();
      }
    });

    const unlistenDeletedPromise = listen<string>('download-deleted', (event) => {
      const id = event.payload;
      if (id) {
        pendingProgressRef.current.delete(id);
        setDownloads((prev) => prev.filter((j) => j.id !== id));
      }
    });

    const unlistenPlaylistRequestPromise = listen<PendingPlaylistRequest>(
      'open-playlist-modal-request',
      (event) => {
        if (event.payload?.url) openPlaylistDialog(event.payload.url, event.payload.request_id);
      }
    );

    const unlistenPlaylistModalPromise = listen<string>('open-playlist-modal', (event) => {
      if (event.payload) openPlaylistDialog(event.payload);
    });

    const unlistenNotifyPromise = listen<{ id: string; filename: string }>(
      'download-complete-notification',
      (event) => {
        if (event.payload?.filename) {
          showToast(`Download complete: ${event.payload.filename}`);
        }
      }
    );

    const unlistenToolNotifyPromise = listen<ExternalToolNotificationEvent>(
      'external-tools-notification',
      (event) => {
        if (event.payload?.title) {
          showToast(`${event.payload.title}: ${event.payload.body}`);
        }
      }
    );

    const unlistenResyncPromise = listen('tasks-resync-required', () => {
      pendingProgressRef.current.clear();
      pendingV2ProgressRef.current.clear();
      loadDownloads();
    });

    const allListeners = Promise.all([
      unlistenPromise,
      unlistenDeletedPromise,
      unlistenPlaylistRequestPromise,
      unlistenPlaylistModalPromise,
      unlistenNotifyPromise,
      unlistenToolNotifyPromise,
      unlistenResyncPromise,
    ]);

    allListeners
      .then(async () => {
        if (disposed) return;
        await invoke('frontend_ready').catch(() => {
          invoke('show_main_window').catch(() => {});
        });
        if (!disposed) await syncPendingPlaylistRequests();
      })
      .catch(() => {});

    return () => {
      disposed = true;
      if (flushTimerRef.current !== null) {
        clearTimeout(flushTimerRef.current);
        flushTimerRef.current = null;
      }
      document.removeEventListener('visibilitychange', handleVisibilityChange);
      allListeners.then((unlisteners) => {
        for (const unlisten of unlisteners) {
          try {
            unlisten();
          } catch {
            // ignore
          }
        }
      });
    };
  }, [
    flushPendingProgress,
    isDemoMode,
    loadDownloads,
    openPlaylistDialog,
    scheduleProgressFlush,
    showToast,
    syncPendingPlaylistRequests,
  ]);

  // Derived counters, totals, and live speed graph samples (timer active ONLY while downloading & visible)
  const {
    filterCounts,
    activeCount,
    completedCount,
    pausedCount,
    totalSpeedBps,
    totalDownloadedBytes,
    totalQueueBytes,
  } = useMemo(() => {
    let run = 0;
    let done = 0;
    let pause = 0;
    let fail = 0;
    let speed = 0;
    let totalDone = 0;
    let totalSize = 0;

    for (let i = 0; i < downloads.length; i++) {
      const d = downloads[i];
      if (d.state === 'downloading' || d.state === 'probing' || d.state === 'verifying') {
        run++;
        if (d.state === 'downloading' || d.state === 'probing') {
          speed += d.speed_bps || 0;
        }
      } else if (d.state === 'completed') {
        done++;
      } else if (
        d.state === 'paused' ||
        d.state === 'queued' ||
        d.state === 'scheduled' ||
        d.state === 'pausing'
      ) {
        pause++;
      } else if (d.state === 'failed' || d.state === 'cancelled') {
        fail++;
      }

      const itemTotal = d.total_bytes || d.downloaded_bytes || 0;
      const itemDone = d.state === 'completed' ? itemTotal : d.downloaded_bytes || 0;
      totalDone += itemDone;
      totalSize += itemTotal;
    }

    return {
      filterCounts: {
        all: downloads.length,
        run,
        done,
        pause,
        fail,
      } satisfies StatusFilterCounts,
      activeCount: run,
      completedCount: done,
      pausedCount: pause,
      totalSpeedBps: speed,
      totalDownloadedBytes: totalDone,
      totalQueueBytes: totalSize,
    };
  }, [downloads]);

  const [waveSamples, setWaveSamples] = useState<number[]>(() => Array(40).fill(0));
  const totalSpeedRef = useRef(0);
  useEffect(() => {
    totalSpeedRef.current = totalSpeedBps;
  }, [totalSpeedBps]);

  useEffect(() => {
    if (activeCount === 0) {
      return;
    }
    const pushSample = () => {
      if (document.hidden) return;
      const mbps = totalSpeedRef.current / 1_048_576;
      setWaveSamples((prev) => [...prev.slice(1), mbps]);
    };
    const timerId = window.setInterval(pushSample, 1000);
    return () => window.clearInterval(timerId);
  }, [activeCount]);

  const displayWaveSamples = useMemo(() => {
    if (activeCount > 0 && totalSpeedBps > 0 && waveSamples[waveSamples.length - 1] === 0) {
      return [...waveSamples.slice(1), totalSpeedBps / 1_048_576];
    }
    return waveSamples;
  }, [activeCount, totalSpeedBps, waveSamples]);

  const selectedJobs = useMemo(() => {
    return downloads.filter((d) => selectedIds.has(d.id));
  }, [downloads, selectedIds]);

  const filteredDownloads = useMemo(() => {
    const filtered = downloads.filter((d) => matchesStatusFilter(d, currentFilter));
    if (!sortField) return filtered;

    const dir = sortDir === 'asc' ? 1 : -1;
    return [...filtered].sort((a, b) => {
      switch (sortField) {
        case 'filename':
          return dir * a.filename.localeCompare(b.filename, undefined, { sensitivity: 'base' });
        case 'size':
          return (
            dir *
            ((a.total_bytes ?? a.downloaded_bytes ?? 0) -
              (b.total_bytes ?? b.downloaded_bytes ?? 0))
          );
        case 'status':
          return dir * (computeJobPercent(a) - computeJobPercent(b));
        case 'eta': {
          const ae =
            a.state === 'downloading' && a.eta_seconds != null
              ? a.eta_seconds
              : Number.MAX_SAFE_INTEGER;
          const be =
            b.state === 'downloading' && b.eta_seconds != null
              ? b.eta_seconds
              : Number.MAX_SAFE_INTEGER;
          return dir * (ae - be);
        }
        case 'speed':
          return dir * ((a.speed_bps || 0) - (b.speed_bps || 0));
        case 'date': {
          const dt = parseJobDate(a) - parseJobDate(b);
          if (dt !== 0) return dir * dt;
          return dir * (a.updated_at || a.created_at).localeCompare(b.updated_at || b.created_at);
        }
      }
    });
  }, [downloads, currentFilter, sortField, sortDir]);

  const handleSortHeaderClick = useCallback(
    (field: SortField) => {
      if (sortField === field) {
        setSortDir((prev) => (prev === 'asc' ? 'desc' : 'asc'));
      } else {
        setSortField(field);
        setSortDir(field === 'filename' || field === 'eta' ? 'asc' : 'desc');
      }
    },
    [sortField]
  );

  // Quick Download bar: dispatches Playlists -> PlaylistModal, Media URLs -> AddDownloadV2,
  // Direct HTTP links -> real V2 direct submission + opens native Download Popup automatically
  const effectiveQuickConnections = useMemo(() => {
    return settings.ultraFast !== false
      ? Math.max(8, Math.min(32, settings.con || 16))
      : Math.max(1, Math.min(4, settings.con || 4));
  }, [settings.ultraFast, settings.con]);

  const handleQuickStartDownload = useCallback(async () => {
    if (quickSubmitting) return;
    const raw = quickUrl.trim();
    if (!/^https?:\/\//i.test(raw)) {
      setQuickUrlBad(true);
      urlInputRef.current?.focus();
      showToast('Paste a valid link first (https://…)');
      return;
    }

    const playlistCheck = inspectPlaylistUrl(raw);
    if (playlistCheck.isPlaylist) {
      if (playlistCheck.isSupported) {
        setQuickUrl('');
        openPlaylistDialog(playlistCheck.canonicalUrl || raw);
      } else {
        setAddModalInitialUrl(raw);
        setIsAddModalOpen(true);
        setQuickUrl('');
      }
      return;
    }

    if (isMediaPageUrl(raw)) {
      setAddModalInitialUrl(raw);
      setIsAddModalOpen(true);
      setQuickUrl('');
      return;
    }

    setQuickSubmitting(true);
    try {
      const classified = await tauriDownloadV2Client.classifyDownloadInputV2(raw);
      if (classified.preliminary_kind !== 'direct_http') {
        setAddModalInitialUrl(raw);
        setIsAddModalOpen(true);
        setQuickUrl('');
        return;
      }

      let targetDir = settingsRef.current.dir?.trim() || '';
      if (isInvalidDownloadDirFallback(targetDir) || isLegacyPlaceholderDownloadDir(targetDir)) {
        try {
          const resolved = (await invoke<string>('get_default_download_dir'))?.trim() || '';
          if (isInvalidDownloadDirFallback(resolved)) {
            throw new Error('Default download folder could not be resolved.');
          }
          targetDir = resolved;
          setDefaultDirError(null);
          setSettings((prev) => {
            if (
              !isInvalidDownloadDirFallback(prev.dir) &&
              !isLegacyPlaceholderDownloadDir(prev.dir)
            ) {
              return prev;
            }
            const updated = { ...prev, dir: resolved };
            settingsRef.current = updated;
            return updated;
          });
        } catch (dirErr) {
          setDefaultDirError(
            `Could not resolve default Downloads folder: ${dirErr instanceof Error ? dirErr.message : String(dirErr)}`
          );
          showToast('Choose a default Downloads folder in Settings before starting a download');
          setSettingsSection('engine');
          setActiveView('settings');
          return;
        }
      }

      const job = await tauriDownloadV2Client.submitDirectDownloadV2({
        url: classified.canonical_url,
        destination: targetDir,
        max_connections: effectiveQuickConnections,
        priority: 'normal',
        start_immediately: true,
      });

      setQuickUrl('');
      setQuickUrlBad(false);
      if (currentFilter === 'done' || currentFilter === 'fail') {
        setCurrentFilter('all');
      }
      await loadDownloads();
      showToast(`Started download: ${job.filename}`);
      invoke('open_progress_window', { id: job.id, force: true }).catch(() => {});
    } catch {
      // Fallback to AddDownloadV2 dialog when discovery/metadata interaction is needed
      setAddModalInitialUrl(raw);
      setIsAddModalOpen(true);
      setQuickUrl('');
    } finally {
      setQuickSubmitting(false);
    }
  }, [
    quickSubmitting,
    quickUrl,
    openPlaylistDialog,
    effectiveQuickConnections,
    currentFilter,
    loadDownloads,
    showToast,
  ]);

  // Actions
  const handleAddV2Submitted = useCallback(
    async (job: DownloadJob, started: boolean) => {
      if (currentFilter === 'done' || currentFilter === 'fail') {
        setCurrentFilter('all');
      }
      await loadDownloads();
      showToast(
        job.scheduled_at
          ? `Scheduled download: ${job.filename}`
          : started
            ? `Started download: ${job.filename}`
            : `Added to queue: ${job.filename}`
      );
      if (started) {
        invoke('open_progress_window', { id: job.id, force: true }).catch(() => {});
      }
    },
    [currentFilter, loadDownloads, showToast]
  );

  const handleTogglePause = useCallback(
    async (job: DownloadJob) => {
      try {
        if (job.state === 'downloading' || job.state === 'probing' || job.state === 'verifying') {
          await invoke('pause_download', { id: job.id });
          showToast(`Paused ${job.filename}`);
        } else {
          await invoke('resume_download', { id: job.id });
          showToast(`Resumed ${job.filename}`);
        }
      } catch (err) {
        showToast(`Action failed: ${String(err)}`);
      }
    },
    [showToast]
  );

  const handleCancelJob = useCallback(
    async (job: DownloadJob) => {
      try {
        await invoke('cancel_download', { id: job.id });
        showToast(`Cancelled ${job.filename}`);
      } catch (err) {
        showToast(`Cancel failed: ${String(err)}`);
      }
    },
    [showToast]
  );

  const handleBulkTogglePause = useCallback(
    async (jobsToToggle: DownloadJob[], forceAction?: 'pause' | 'resume') => {
      if (jobsToToggle.length === 0) return;
      const shouldPause =
        forceAction === 'pause'
          ? true
          : forceAction === 'resume'
            ? false
            : jobsToToggle.some((j) => j.state === 'downloading' || j.state === 'probing');

      let affected = 0;
      for (const job of jobsToToggle) {
        try {
          if (shouldPause) {
            if (job.state === 'downloading' || job.state === 'probing') {
              await invoke('pause_download', { id: job.id });
              affected++;
            }
          } else if (['paused', 'queued', 'failed', 'cancelled'].includes(job.state)) {
            await invoke('resume_download', { id: job.id });
            affected++;
          }
        } catch (err) {
          console.error(err);
        }
      }
      if (affected > 0) {
        showToast(
          shouldPause ? `Paused ${affected} download(s)` : `Resumed ${affected} download(s)`
        );
      }
    },
    [showToast]
  );

  const handleReschedule = useCallback((job: DownloadJob) => {
    setRescheduleJob(job);
  }, []);

  const handleConfirmReschedule = useCallback(
    async (job: DownloadJob, isoScheduled: string | null) => {
      await invoke('reschedule_download', { id: job.id, scheduledAt: isoScheduled });
      await loadDownloads();
      showToast(
        isoScheduled
          ? `Rescheduled ${job.filename}`
          : `Schedule cleared — queued ${job.filename}`
      );
    },
    [loadDownloads, showToast]
  );

  const handleOpenProgress = useCallback(
    async (job: DownloadJob) => {
      try {
        await invoke('open_progress_window', { id: job.id, force: true });
      } catch (err) {
        showToast(`Could not open progress window: ${String(err)}`);
      }
    },
    [showToast]
  );

  const handleBulkDelete = async (jobsToDelete: DownloadJob[], deleteFiles: boolean) => {
    const ids = jobsToDelete.map((j) => j.id);
    if (ids.length === 0) return;
    try {
      if (ids.length === 1) {
        await invoke('delete_download', { id: ids[0], deleteFiles });
      } else {
        await invoke('delete_downloads', { ids, deleteFiles });
      }
      const idSet = new Set(ids);
      setDownloads((prev) => prev.filter((d) => !idSet.has(d.id)));
      setSelectedIds((prev) => {
        const next = new Set(prev);
        ids.forEach((id) => next.delete(id));
        return next;
      });
      showToast(`Deleted ${ids.length} download(s)`);
    } catch (err) {
      showToast(`Delete failed: ${String(err)}`);
    }
  };

  const handleRetry = useCallback(
    async (job: DownloadJob) => {
      try {
        await invoke('retry_download', { id: job.id });
        showToast(`Restarted ${job.filename}`);
      } catch (err) {
        showToast(`Retry failed: ${String(err)}`);
      }
    },
    [showToast]
  );

  const handleOpenFile = useCallback(
    async (path: string) => {
      try {
        await invoke('open_file', { path });
      } catch (err) {
        showToast(`Could not open file: ${String(err)}`);
      }
    },
    [showToast]
  );

  const handleOpenFolder = useCallback(
    async (path: string) => {
      try {
        await invoke('open_folder', { path });
      } catch (err) {
        showToast(`Could not open folder: ${String(err)}`);
      }
    },
    [showToast]
  );

  const handleVerifyChecksum = useCallback(
    async (path: string) => {
      showToast('Calculating SHA-256 checksum...');
      try {
        const hash = await invoke<string>('verify_checksum', { path });
        showToast(`SHA-256: ${hash.substring(0, 16)}...`);
      } catch (err) {
        showToast(`Checksum error: ${String(err)}`);
      }
    },
    [showToast]
  );

  const handleCopyUrl = useCallback(
    (url: string) => {
      try {
        navigator.clipboard.writeText(url);
        showToast('Address copied to clipboard');
      } catch {
        showToast('Could not copy to clipboard');
      }
    },
    [showToast]
  );

  const handleOpenDataFolder = useCallback(async () => {
    try {
      await invoke('open_data_folder');
    } catch (err) {
      showToast(`Could not open folder: ${String(err)}`);
    }
  }, [showToast]);

  const handleExitApp = useCallback(async () => {
    try {
      await invoke('exit_app', { force: false });
    } catch (err) {
      if (String(err).includes('active_downloads')) {
        const confirmed = window.confirm(
          'Active downloads are still in progress. Exit TORI Download Manager anyway?'
        );
        if (confirmed) {
          await invoke('exit_app', { force: true }).catch(() => {});
        }
      } else {
        showToast(`Exit failed: ${String(err)}`);
      }
    }
  }, [showToast]);

  const handleRowSelect = useCallback(
    (e: React.MouseEvent, id: string) => {
      setSelectedIds((prev) => {
        const next = new Set(prev);
        if (e.shiftKey && lastFocusedId && filteredDownloads.some((d) => d.id === lastFocusedId)) {
          const fromIdx = filteredDownloads.findIndex((d) => d.id === lastFocusedId);
          const toIdx = filteredDownloads.findIndex((d) => d.id === id);
          const rangeSet = e.ctrlKey || e.metaKey ? next : new Set<string>();
          const start = Math.min(fromIdx, toIdx);
          const end = Math.max(fromIdx, toIdx);
          for (let i = start; i <= end; i++) {
            rangeSet.add(filteredDownloads[i].id);
          }
          return rangeSet;
        }

        if (e.ctrlKey || e.metaKey) {
          if (next.has(id)) next.delete(id);
          else next.add(id);
          return next;
        }

        return new Set([id]);
      });

      setLastFocusedId(id);
    },
    [lastFocusedId, filteredDownloads]
  );

  const handleRowContextMenu = useCallback((e: React.MouseEvent, job: DownloadJob) => {
    e.preventDefault();
    setSelectedIds((prev) => {
      if (prev.has(job.id)) return prev;
      setLastFocusedId(job.id);
      return new Set([job.id]);
    });
    setContextMenu({ x: e.clientX, y: e.clientY, job });
  }, []);

  const handleTableBackgroundClick = useCallback((e: React.MouseEvent) => {
    if ((e.target as HTMLElement).closest('.rw')) return;
    setSelectedIds(new Set());
    setLastFocusedId(null);
  }, []);

  // Keyboard shortcuts
  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && (e.key === 'n' || e.key === 'N')) {
        e.preventDefault();
        setAddModalInitialUrl(quickUrl.trim() || undefined);
        setIsAddModalOpen(true);
        return;
      }

      if ((e.ctrlKey || e.metaKey) && e.key === ',') {
        e.preventDefault();
        setSettingsSection('engine');
        setActiveView('settings');
        return;
      }

      if (e.key === 'Escape' && activeView === 'settings' && !isAboutOpen) {
        setActiveView('main');
        return;
      }

      if (/INPUT|TEXTAREA|SELECT/.test((e.target as HTMLElement)?.tagName)) {
        return;
      }

      if ((e.ctrlKey || e.metaKey) && (e.key === 'a' || e.key === 'A')) {
        e.preventDefault();
        setSelectedIds(new Set(filteredDownloads.map((d) => d.id)));
        return;
      }

      if (e.key === ' ' && selectedJobs.length > 0 && activeView === 'main') {
        e.preventDefault();
        handleBulkTogglePause(selectedJobs);
      } else if (e.key === 'Delete' && selectedJobs.length > 0 && activeView === 'main') {
        e.preventDefault();
        setDeleteConfirmJobs(selectedJobs);
      }
    };

    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [activeView, filteredDownloads, handleBulkTogglePause, isAboutOpen, quickUrl, selectedJobs]);

  const hasUpdateNotification =
    updateStatus.state === 'available' ||
    updateStatus.state === 'downloading' ||
    updateStatus.state === 'ready' ||
    updateStatus.state === 'blocked_active_downloads';

  const updatePillText =
    updateStatus.state === 'ready'
      ? 'Restart to update'
      : updateStatus.state === 'available'
        ? 'Update available'
        : null;

  const showBanner =
    activeView === 'main' &&
    hasUpdateNotification &&
    !(bannerDismissed && updateStatus.state === 'available');

  const bannerPct =
    updateStatus.totalBytes > 0
      ? Math.min(100, Math.round((updateStatus.downloadedBytes / updateStatus.totalBytes) * 100))
      : 0;

  return (
    <div className="win" id="main">
      <TitleBar
        title="Download Manager"
        brandTitle
        updatePillText={updatePillText}
        onUpdatePillClick={() => setIsAboutOpen(true)}
      />

      <div className="body">
        <SideBar
          activeView={activeView}
          currentFilter={currentFilter}
          counts={filterCounts}
          hasUpdateNotification={hasUpdateNotification}
          onSelectFilter={(filter) => {
            setCurrentFilter(filter);
            setActiveView('main');
          }}
          onOpenSettings={() => {
            setSettingsSection('engine');
            setActiveView('settings');
          }}
          onOpenAbout={() => setIsAboutOpen(true)}
          onExit={handleExitApp}
        />

        <main className="main">
          {activeView === 'settings' ? (
            <SettingsPage
              settings={settings}
              defaultDirError={defaultDirError}
              appVersion={appVersion}
              updateStatus={updateStatus}
              initialSection={settingsSection}
              onUpdateSettings={handleUpdateSettings}
              onCheckForUpdates={handleCheckForUpdates}
              onUpdateNow={handleUpdateNow}
              onRestartNow={handleRestartToUpdate}
              onOpenAbout={() => setIsAboutOpen(true)}
              onFlash={showToast}
            />
          ) : (
            <>
              {/* Update notification banner */}
              {showBanner && (
                <div className="ban" role="status">
                  {updateStatus.state === 'available' && (
                    <>
                      <i className="ch" aria-hidden="true">
                        <ToriIcon name="up" />
                      </i>
                      <div className="t">
                        <b>Tori {updateStatus.newVersion} is available</b>
                        <small>
                          {updateStatus.releaseNotes
                            ? updateStatus.releaseNotes.split(/\r?\n/)[0]
                            : 'A new verified TORI release is ready to download.'}
                        </small>
                      </div>
                      <button type="button" className="bt" onClick={() => setIsAboutOpen(true)}>
                        What&apos;s new
                      </button>
                      <button type="button" className="bt" onClick={handleDismissBanner}>
                        Later
                      </button>
                      <button type="button" className="bt def" onClick={handleUpdateNow}>
                        Update now
                      </button>
                    </>
                  )}

                  {updateStatus.state === 'downloading' && (
                    <>
                      <i className="ch" aria-hidden="true">
                        <ToriIcon name="up" />
                      </i>
                      <div className="t">
                        <b>Downloading update {updateStatus.newVersion || ''}…</b>
                        <div className="ubar">
                          <i style={{ width: `${bannerPct}%` }} />
                        </div>
                      </div>
                      <b>{bannerPct}%</b>
                    </>
                  )}

                  {(updateStatus.state === 'ready' ||
                    updateStatus.state === 'blocked_active_downloads') && (
                    <>
                      <i
                        className="ch"
                        style={{ '--c': '#22c55e' } as React.CSSProperties}
                        aria-hidden="true"
                      >
                        <ToriIcon name="done" />
                      </i>
                      <div className="t">
                        <b>Update {updateStatus.newVersion || ''} is ready</b>
                        <small>
                          {updateStatus.state === 'blocked_active_downloads'
                            ? `Finish or pause ${updateStatus.activeDownloadsCount} active download(s) before restarting.`
                            : 'Restart Tori to finish installing.'}
                        </small>
                      </div>
                      <button type="button" className="bt" onClick={handleDismissBanner}>
                        Later
                      </button>
                      <button type="button" className="bt def" onClick={handleRestartToUpdate}>
                        Restart now
                      </button>
                    </>
                  )}
                </div>
              )}

              {/* Top row: Link input + Start Download + Ultra Fast */}
              <div className="top">
                <div className={`url ${quickUrlBad ? 'bad' : ''}`}>
                  <ToriIcon name="lnk" />
                  <input
                    ref={urlInputRef}
                    value={quickUrl}
                    placeholder="Paste your download link here..."
                    aria-label="Paste your download link here"
                    onChange={(e) => {
                      setQuickUrl(e.target.value);
                      if (quickUrlBad) setQuickUrlBad(false);
                    }}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
                        e.preventDefault();
                        void handleQuickStartDownload();
                      }
                    }}
                  />
                </div>

                <button
                  type="button"
                  className="go"
                  disabled={quickSubmitting}
                  onClick={() => void handleQuickStartDownload()}
                >
                  <ToriIcon name="play" filled />
                  <span>Start Download</span>
                </button>

                <button
                  type="button"
                  className={`ul ${settings.ultraFast !== false ? '' : 'off'}`}
                  aria-pressed={settings.ultraFast !== false}
                  onClick={() =>
                    handleUpdateSettings({
                      ...settingsRef.current,
                      ultraFast: settings.ultraFast === false,
                    })
                  }
                  title="Toggle multi-thread acceleration"
                >
                  <ToriIcon name="bolt" filled />
                  <span>{settings.ultraFast !== false ? 'Ultra Fast' : 'Normal'}</span>
                </button>
              </div>

              {/* 4 Stat cards */}
              <div className="stats">
                <div className="st" style={{ '--c': 'var(--red-1)' } as React.CSSProperties}>
                  <div className="ic" aria-hidden="true">
                    <ToriIcon name="run" />
                  </div>
                  <div>
                    <b>{activeCount}</b>
                    <span>Active</span>
                  </div>
                </div>

                <div className="st" style={{ '--c': 'var(--green)' } as React.CSSProperties}>
                  <div className="ic" aria-hidden="true">
                    <ToriIcon name="done" />
                  </div>
                  <div>
                    <b>{completedCount}</b>
                    <span>Completed</span>
                  </div>
                </div>

                <div className="st" style={{ '--c': 'var(--purple)' } as React.CSSProperties}>
                  <div className="ic" aria-hidden="true">
                    <ToriIcon name="pause" />
                  </div>
                  <div>
                    <b>{pausedCount}</b>
                    <span>Paused</span>
                  </div>
                </div>

                <div className="st" style={{ '--c': 'var(--blue)' } as React.CSSProperties}>
                  <div className="ic" aria-hidden="true">
                    <ToriIcon name="db" />
                  </div>
                  <div>
                    <b>{totalDownloadedBytes > 0 ? `${Math.round(totalDownloadedBytes / 1048576) >= 1024 ? (totalDownloadedBytes / 1073741824).toFixed(1) + ' GB' : Math.round(totalDownloadedBytes / 1048576) + ' MB'}` : '0 MB'}</b>
                    <span>Total Downloaded</span>
                  </div>
                </div>
              </div>

              {/* Download list */}
              <DownloadTable
                downloads={filteredDownloads}
                selectedIds={selectedIds}
                focusedId={lastFocusedId}
                sortField={sortField}
                sortDir={sortDir}
                compactRows={Boolean(settings.compactRows)}
                onSortChange={handleSortHeaderClick}
                onSelect={handleRowSelect}
                onOpenProgress={handleOpenProgress}
                onPauseResume={handleTogglePause}
                onCancel={handleCancelJob}
                onRetry={handleRetry}
                onOpenFolder={handleOpenFolder}
                onDelete={(jobsToDelete) => setDeleteConfirmJobs(jobsToDelete)}
                onContextMenu={handleRowContextMenu}
                onBackgroundClick={handleTableBackgroundClick}
              />

              {/* Footer */}
              <FooterBar
                totalSpeedBps={totalSpeedBps}
                downloadedBytes={totalDownloadedBytes}
                totalBytes={totalQueueBytes}
                showSpeedGraph={settings.showSpeedGraph !== false}
                waveSamples={displayWaveSamples}
              />
            </>
          )}
        </main>
      </div>

      {/* Modals & Popups */}
      <AboutModal
        isOpen={isAboutOpen}
        appVersion={appVersion}
        updateStatus={updateStatus}
        onClose={() => setIsAboutOpen(false)}
        onCheckForUpdates={handleCheckForUpdates}
        onUpdateNow={handleUpdateNow}
        onRestartNow={handleRestartToUpdate}
        onOpenDataFolder={handleOpenDataFolder}
      />

      {isAddModalOpen && (
        <AddDownloadV2
          initialUrl={addModalInitialUrl}
          defaultDir={settings.dir}
          defaultConnections={effectiveQuickConnections}
          onClose={() => {
            setIsAddModalOpen(false);
            setAddModalInitialUrl(undefined);
          }}
          onSubmitted={(job, started) => {
            void handleAddV2Submitted(job, started);
          }}
          onOpenPlaylist={(url) => {
            openPlaylistDialog(url);
          }}
        />
      )}

      {rescheduleJob !== null && (
        <RescheduleModal
          job={rescheduleJob}
          onClose={() => setRescheduleJob(null)}
          onConfirm={handleConfirmReschedule}
        />
      )}

      {playlistModalState !== null && (
        <PlaylistModal
          initialUrl={playlistModalState.url}
          requestId={playlistModalState.requestId}
          supersededRequestIds={playlistModalState.supersededRequestIds}
          requestNonce={playlistModalState.nonce}
          defaultDir={settings.dir}
          onClose={() => setPlaylistModalState(null)}
          onEnqueued={(count) => {
            loadDownloads();
            showToast(`Enqueued ${count} videos from playlist`);
          }}
        />
      )}

      {deleteConfirmJobs && (
        <DeleteConfirmModal
          jobs={deleteConfirmJobs}
          onConfirm={handleBulkDelete}
          onClose={() => setDeleteConfirmJobs(null)}
        />
      )}

      {contextMenu && (
        <ContextMenu
          x={contextMenu.x}
          y={contextMenu.y}
          job={contextMenu.job}
          selectedJobs={selectedJobs}
          onClose={() => setContextMenu(null)}
          onOpenProgress={handleOpenProgress}
          onTogglePause={handleTogglePause}
          onBulkTogglePause={handleBulkTogglePause}
          onOpenFolder={handleOpenFolder}
          onOpenFile={handleOpenFile}
          onCopyUrl={handleCopyUrl}
          onRetry={handleRetry}
          onVerifyChecksum={handleVerifyChecksum}
          onDelete={(jobsToDelete) => setDeleteConfirmJobs(jobsToDelete)}
          onReschedule={handleReschedule}
        />
      )}

      {toastMessage && <div className="toast">{toastMessage}</div>}
    </div>
  );
}

export default App;
