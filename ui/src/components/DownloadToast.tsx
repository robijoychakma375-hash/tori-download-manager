import React, { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
import type {
  AppSettings,
  ChunkRecord,
  DownloadCompletionOptions,
  DownloadEvent,
  DownloadJob,
  DownloadProgress,
  DownloadStatusDetails,
  JobState,
} from '../types';
import { fmtBExact, fmtSp, fmtT } from '../utils';
import { ToriIcon, ToriLogo } from './Icons';
import { ToggleSwitch } from './ToggleSwitch';
import './DownloadToast.css';

type PopupTab = 'status' | 'limiter' | 'completion';

interface DownloadToastProps {
  initialId?: string;
}

const DEFAULT_SPEED_KBPS = 512;

function applyDocumentFlags(lowResourceMode?: boolean) {
  document.documentElement.classList.toggle('lite', Boolean(lowResourceMode));
  document.documentElement.style.backgroundColor = '#140d14';
  if (document.body) {
    document.body.style.backgroundColor = '#140d14';
  }
}

function readLowResourceMode(): boolean {
  try {
    const raw = localStorage.getItem('tori_settings_v2');
    if (raw) {
      const parsed = JSON.parse(raw);
      return Boolean(parsed?.lowResourceMode);
    }
  } catch {
    // ignore storage failure
  }
  return false;
}

function isTransferActive(state: JobState): boolean {
  return state === 'downloading' || state === 'probing' || state === 'verifying';
}

function parentFolderLabel(targetPath: string): string {
  if (!targetPath) return '';
  const idx = Math.max(targetPath.lastIndexOf('\\'), targetPath.lastIndexOf('/'));
  if (idx <= 0) return targetPath;
  return targetPath.slice(0, idx);
}

function formatStatusLabel(job: DownloadJob): { text: string; cls: string } {
  if (job.stage_label && job.state !== 'completed') {
    if (job.state === 'failed' || job.state === 'cancelled') {
      return { text: job.stage_label, cls: 'er' };
    }
    if (job.state === 'paused' || job.state === 'queued' || job.state === 'scheduled') {
      return { text: job.stage_label, cls: 'am' };
    }
    return { text: job.stage_label, cls: 'ac2' };
  }
  switch (job.state) {
    case 'downloading':
      return { text: 'Downloading…', cls: 'ac2' };
    case 'probing':
      return { text: 'Connecting…', cls: 'ac2' };
    case 'created':
    case 'queued':
      return { text: 'Queued', cls: 'am' };
    case 'scheduled':
      return {
        text: job.scheduled_at ? `Scheduled (${job.scheduled_at})` : 'Scheduled',
        cls: 'am',
      };
    case 'pausing':
      return { text: 'Pausing…', cls: 'am' };
    case 'paused':
      return { text: 'Paused', cls: 'am' };
    case 'verifying':
      return { text: 'Verifying & finalizing…', cls: 'ac2' };
    case 'completed':
      return { text: 'Complete', cls: 'ok' };
    case 'failed':
      return { text: 'Failed – connection error', cls: 'er' };
    case 'cancelled':
      return { text: 'Cancelled', cls: 'er' };
    default:
      return { text: String(job.state), cls: 'ac2' };
  }
}

function formatWindowTitle(job: DownloadJob | null, pctKnown: number | null): string {
  if (!job) return 'Tori Download';
  const pctStr = pctKnown !== null ? `${Math.floor(pctKnown)}% ` : '';
  switch (job.state) {
    case 'completed':
      return 'Download complete';
    case 'failed':
      return 'Download failed';
    case 'cancelled':
      return 'Download cancelled';
    case 'paused':
      return `${pctStr}${job.filename}`.trim();
    case 'pausing':
      return `${pctStr}${job.filename} (Pausing)`.trim();
    case 'verifying':
      return `${pctStr || '99% '}${job.filename}`;
    case 'queued':
      return `Queued · ${job.filename}`;
    case 'scheduled':
      return `Scheduled · ${job.filename}`;
    case 'probing':
      return `Connecting · ${job.filename}`;
    default:
      return pctKnown !== null ? `${Math.floor(pctKnown)}% ${job.filename}` : job.filename;
  }
}

function getStateColor(state?: JobState): string {
  switch (state) {
    case 'completed':
      return 'var(--green)';
    case 'paused':
    case 'pausing':
    case 'queued':
    case 'scheduled':
      return 'var(--purple)';
    case 'failed':
    case 'cancelled':
      return 'var(--pink)';
    default:
      return 'var(--red-1)';
  }
}

export const DownloadToast: React.FC<DownloadToastProps> = ({ initialId }) => {
  const [targetId, setTargetId] = useState<string | null>(() => {
    if (initialId) return initialId;
    try {
      return new URLSearchParams(window.location.search).get('id');
    } catch {
      return null;
    }
  });

  const [job, setJob] = useState<DownloadJob | null>(null);
  const [details, setDetails] = useState<DownloadStatusDetails | null>(null);
  const [activeTab, setActiveTab] = useState<PopupTab>('status');
  const [compact, setCompact] = useState(false);
  const [actionBusy, setActionBusy] = useState(false);
  const [isVisible, setIsVisible] = useState(() =>
    typeof document !== 'undefined' ? document.visibilityState === 'visible' : true
  );

  const [limiterEnabled, setLimiterEnabled] = useState(false);
  const [limiterKbpsInput, setLimiterKbpsInput] = useState<string>(String(DEFAULT_SPEED_KBPS));
  const limiterInitializedRef = useRef(false);
  const limiterEditingRef = useRef(false);
  const limiterDebounceRef = useRef<number | null>(null);

  const [completionOpts, setCompletionOpts] = useState<DownloadCompletionOptions>({
    close_on_complete: false,
    notify_on_complete: false,
    open_on_complete: false,
  });

  const winRef = useRef<HTMLDivElement>(null);
  const lastMeasuredHeightRef = useRef<number>(0);
  const pendingProgressRef = useRef<DownloadProgress | null>(null);
  const actionLockRef = useRef(false);
  const targetIdRef = useRef<string | null>(targetId);
  const compactRef = useRef(compact);
  const activeTabRef = useRef(activeTab);

  useEffect(() => {
    targetIdRef.current = targetId;
  }, [targetId]);
  useEffect(() => {
    compactRef.current = compact;
  }, [compact]);
  useEffect(() => {
    activeTabRef.current = activeTab;
  }, [activeTab]);

  // Apply single red neon dark surface + low-resource glow preference
  useEffect(() => {
    applyDocumentFlags(readLowResourceMode());

    invoke<AppSettings | null>('get_engine_settings')
      .then((s) => {
        if (s) {
          applyDocumentFlags(Boolean(s.lowResourceMode));
        }
      })
      .catch(() => {});

    const onStorage = (e: StorageEvent) => {
      if (e.key === 'tori_settings_v2' && e.newValue) {
        try {
          const parsed = JSON.parse(e.newValue);
          applyDocumentFlags(Boolean(parsed?.lowResourceMode));
        } catch {
          // ignore
        }
      }
    };
    window.addEventListener('storage', onStorage);

    const unlistenSettings = listen<AppSettings>('settings-updated', (ev) => {
      if (ev.payload) {
        applyDocumentFlags(Boolean(ev.payload.lowResourceMode));
      }
    });

    return () => {
      window.removeEventListener('storage', onStorage);
      unlistenSettings.then((fn) => fn()).catch(() => {});
    };
  }, []);

  const syncDetailsFromBackend = useCallback((d: DownloadStatusDetails) => {
    setDetails(d);
    if (!limiterEditingRef.current) {
      if (d.job_speed_limit_bps > 0) {
        setLimiterEnabled(true);
        setLimiterKbpsInput(String(Math.max(1, Math.round(d.job_speed_limit_bps / 1000))));
      } else if (!limiterInitializedRef.current) {
        setLimiterEnabled(false);
        setLimiterKbpsInput(String(DEFAULT_SPEED_KBPS));
      } else {
        setLimiterEnabled(false);
      }
      limiterInitializedRef.current = true;
    }
  }, []);

  const refreshFullState = useCallback(
    async (id: string) => {
      try {
        const [fetchedJob, fetchedDetails, fetchedOpts] = await Promise.all([
          invoke<DownloadJob | null>('get_download', { id }),
          invoke<DownloadStatusDetails>('get_download_status_details', { id }).catch(() => null),
          invoke<DownloadCompletionOptions>('get_download_completion_options', { id }).catch(
            () => null
          ),
        ]);

        if (!fetchedJob) return;
        setJob(fetchedJob);
        if (fetchedDetails) syncDetailsFromBackend(fetchedDetails);
        if (fetchedOpts) setCompletionOpts(fetchedOpts);
      } catch (err) {
        console.error('Failed to refresh progress window state:', err);
      }
    },
    [syncDetailsFromBackend]
  );

  const closePopupWindow = useCallback(async () => {
    try {
      await getCurrentWebviewWindow().close();
    } catch {
      invoke('hide_toast_window').catch(() => {});
    }
  }, []);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      let id = targetIdRef.current;
      if (!id) {
        try {
          const all = await invoke<DownloadJob[]>('list_downloads');
          const preferred = all.find((j) => isTransferActive(j.state)) || all[0];
          if (preferred && !cancelled) {
            id = preferred.id;
            setTargetId(id);
          }
        } catch {
          // ignore
        }
      }
      if (id && !cancelled) {
        await refreshFullState(id);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [refreshFullState]);

  useEffect(() => {
    let disposed = false;

    const unlistenDownload = listen<DownloadEvent>('download-event', (event) => {
      if (disposed) return;
      const ev = event.payload;
      const curId = targetIdRef.current;
      if (!curId) return;

      if (ev.type === 'Progress' && ev.payload.id === curId) {
        pendingProgressRef.current = ev.payload;
      } else if (ev.type === 'V2Progress' && ev.payload.task_id === curId) {
        const v2 = ev.payload;
        setJob((prev) => {
          if (!prev) return prev;
          const curRun = prev.run_id ?? 0;
          const curSeq = prev.seq ?? 0;
          if (v2.run_id < curRun || (v2.run_id === curRun && v2.seq <= curSeq)) {
            return prev;
          }
          return {
            ...prev,
            v2_stage: v2.stage,
            stage_label: v2.stage_label,
            seq: v2.seq,
            run_id: v2.run_id,
            downloaded_bytes: v2.downloaded_bytes,
            total_bytes: v2.total_bytes ?? prev.total_bytes,
            speed_bps: v2.smoothed_bps,
            eta_seconds: v2.eta_seconds,
            overall_percent: v2.overall_percent,
            processing_percent: v2.processing_percent,
            error_message: v2.error ? v2.error.user_message : prev.error_message,
            state:
              v2.stage === 'COMPLETED'
                ? 'completed'
                : v2.stage === 'FAILED'
                  ? 'failed'
                  : v2.stage === 'PAUSED'
                    ? 'paused'
                    : v2.stage === 'CANCELED'
                      ? 'cancelled'
                      : prev.state,
          };
        });
      } else if (ev.type === 'StateChanged' && ev.payload.id === curId) {
        pendingProgressRef.current = null;
        const { state, error } = ev.payload;
        setJob((prev) =>
          prev
            ? {
                ...prev,
                state,
                error_message: error,
                speed_bps: state === 'downloading' ? prev.speed_bps : 0,
              }
            : prev
        );
        refreshFullState(curId);
      } else if (ev.type === 'Deleted' && ev.payload.id === curId) {
        closePopupWindow();
      }
    });

    const unlistenDeleted = listen<string>('download-deleted', (event) => {
      if (!disposed && event.payload === targetIdRef.current) {
        closePopupWindow();
      }
    });

    const unlistenRestore = listen<string>('progress-restore-full', (event) => {
      if (!disposed && event.payload === targetIdRef.current) {
        setCompact(false);
      }
    });

    const onVisibility = () => {
      const visible = document.visibilityState === 'visible';
      setIsVisible(visible);
      if (visible && targetIdRef.current) {
        pendingProgressRef.current = null;
        refreshFullState(targetIdRef.current);
      }
    };
    document.addEventListener('visibilitychange', onVisibility);

    return () => {
      disposed = true;
      document.removeEventListener('visibilitychange', onVisibility);
      unlistenDownload.then((fn) => fn()).catch(() => {});
      unlistenDeleted.then((fn) => fn()).catch(() => {});
      unlistenRestore.then((fn) => fn()).catch(() => {});
    };
  }, [closePopupWindow, refreshFullState]);

  const jobState = job?.state;
  useEffect(() => {
    if (!targetId || !isVisible || !jobState || !isTransferActive(jobState)) {
      return;
    }

    const flushTick = async () => {
      const p = pendingProgressRef.current;
      if (p && p.id === targetId) {
        pendingProgressRef.current = null;
        setJob((prev) =>
          prev
            ? {
                ...prev,
                downloaded_bytes: p.downloaded_bytes,
                total_bytes: p.total_bytes,
                speed_bps: p.speed_bps,
                eta_seconds: p.eta_seconds,
                state: p.state,
                error_message: p.error_message,
              }
            : prev
        );
      }

      if (!compactRef.current && activeTabRef.current === 'status') {
        try {
          const d = await invoke<DownloadStatusDetails>('get_download_status_details', {
            id: targetId,
          });
          syncDetailsFromBackend(d);
        } catch {
          // ignore transient read errors
        }
      }
    };

    const timerId = window.setInterval(flushTick, 1000);
    return () => {
      window.clearInterval(timerId);
    };
  }, [targetId, isVisible, jobState, syncDetailsFromBackend]);

  useEffect(() => {
    let unlistenMove: (() => void) | undefined;
    let moveTimer: number | null = null;
    try {
      const win = getCurrentWebviewWindow();
      win
        .onMoved((ev) => {
          if (moveTimer !== null) window.clearTimeout(moveTimer);
          moveTimer = window.setTimeout(async () => {
            try {
              const scale = await win.scaleFactor();
              const x = ev.payload.x / (scale || 1);
              const y = ev.payload.y / (scale || 1);
              await invoke('save_toast_position', { x, y });
            } catch {
              // ignore
            }
          }, 250);
        })
        .then((fn) => {
          unlistenMove = fn;
        })
        .catch(() => {});
    } catch {
      // ignore outside Tauri
    }
    return () => {
      if (moveTimer !== null) window.clearTimeout(moveTimer);
      if (unlistenMove) unlistenMove();
    };
  }, []);

  useLayoutEffect(() => {
    const syncWindowHeight = () => {
      if (!winRef.current) return;
      const measured = Math.ceil(winRef.current.getBoundingClientRect().height);
      const targetHeight = Math.max(39, measured);
      if (Math.abs(lastMeasuredHeightRef.current - targetHeight) >= 1) {
        lastMeasuredHeightRef.current = targetHeight;
        invoke('update_toast_bounds', { width: 480, height: targetHeight }).catch(() => {});
      }
    };

    syncWindowHeight();
    if (!winRef.current) return;
    const ro = new ResizeObserver(syncWindowHeight);
    ro.observe(winRef.current);
    return () => ro.disconnect();
  }, [compact, activeTab, job?.state, job?.error_message, details?.chunks.length]);

  const pctKnown = useMemo<number | null>(() => {
    if (!job) return null;
    if (job.state === 'completed') return 100;
    if (job.overall_percent != null) return job.overall_percent;
    if (job.total_bytes != null && job.total_bytes > 0) {
      return Math.min(99.9, Math.max(0, (job.downloaded_bytes / job.total_bytes) * 100));
    }
    return null;
  }, [job]);

  const windowTitle = useMemo(() => formatWindowTitle(job, pctKnown), [job, pctKnown]);

  useEffect(() => {
    try {
      getCurrentWebviewWindow().setTitle(windowTitle).catch(() => {});
    } catch {
      // ignore
    }
  }, [windowTitle]);

  const runAction = useCallback(async (fn: () => Promise<void>) => {
    if (actionLockRef.current) return;
    actionLockRef.current = true;
    setActionBusy(true);
    try {
      await fn();
    } catch (err) {
      console.error('Progress window action failed:', err);
    } finally {
      actionLockRef.current = false;
      setActionBusy(false);
    }
  }, []);

  const handleTitleMouseDown = (e: React.MouseEvent) => {
    if (e.button !== 0) return;
    const el = e.target as HTMLElement;
    if (el.closest('.dl-wc') || el.closest('button')) return;
    try {
      getCurrentWebviewWindow().startDragging().catch(() => {});
    } catch {
      // ignore
    }
  };

  const commitSpeedLimit = useCallback(
    async (enabled: boolean, kbpsStr: string) => {
      if (!targetId) return;
      const parsed = parseInt(kbpsStr, 10);
      const safeKbps =
        Number.isFinite(parsed) && parsed > 0
          ? Math.min(parsed, 1_048_576)
          : DEFAULT_SPEED_KBPS;
      if (enabled && (!Number.isFinite(parsed) || parsed <= 0)) {
        setLimiterKbpsInput(String(safeKbps));
      }
      const limitBps = enabled ? safeKbps * 1000 : 0;
      try {
        await invoke('set_download_speed_limit', { id: targetId, limitBps });
        setDetails((prev) => (prev ? { ...prev, job_speed_limit_bps: limitBps } : prev));
      } catch (err) {
        console.error('Failed to set download speed limit:', err);
      }
    },
    [targetId]
  );

  const handleToggleLimiter = (checked: boolean) => {
    setLimiterEnabled(checked);
    if (limiterDebounceRef.current !== null) {
      window.clearTimeout(limiterDebounceRef.current);
      limiterDebounceRef.current = null;
    }
    commitSpeedLimit(checked, limiterKbpsInput);
  };

  const handleKbpsChange = (val: string) => {
    setLimiterKbpsInput(val);
    if (limiterDebounceRef.current !== null) {
      window.clearTimeout(limiterDebounceRef.current);
      limiterDebounceRef.current = null;
    }
    if (limiterEnabled) {
      const parsed = parseInt(val, 10);
      if (Number.isFinite(parsed) && parsed > 0) {
        limiterDebounceRef.current = window.setTimeout(() => {
          limiterDebounceRef.current = null;
          commitSpeedLimit(true, val);
        }, 200);
      }
    }
  };

  const handleCompletionOptionChange = async (
    key: keyof DownloadCompletionOptions,
    checked: boolean
  ) => {
    if (!targetId) return;
    const nextOpts: DownloadCompletionOptions = {
      ...completionOpts,
      [key]: checked,
    };
    setCompletionOpts(nextOpts);
    try {
      await invoke('set_download_completion_options', { id: targetId, options: nextOpts });
    } catch (err) {
      console.error('Failed to save completion options:', err);
    }
  };

  useEffect(() => {
    return () => {
      if (limiterDebounceRef.current !== null) {
        window.clearTimeout(limiterDebounceRef.current);
      }
    };
  }, []);

  const barWidthPct = pctKnown !== null ? pctKnown : job?.state === 'completed' ? 100 : 0;
  const totalBytesKnown = Boolean(job && job.total_bytes != null && job.total_bytes > 0);
  const isUnknownBar =
    Boolean(job) &&
    (!totalBytesKnown || job?.state === 'verifying') &&
    (job?.state === 'downloading' || job?.state === 'probing' || job?.state === 'verifying');
  const rcColor = getStateColor(job?.state);

  const segments = useMemo<ChunkRecord[]>(() => {
    if (!job) return [];
    const list = details?.chunks;
    if (list && list.length > 0) {
      return [...list].sort((a, b) => a.chunk_index - b.chunk_index);
    }
    return [
      {
        id: null,
        download_id: job.id,
        chunk_index: 0,
        start_byte: 0,
        end_byte: job.total_bytes && job.total_bytes > 0 ? job.total_bytes - 1 : 0,
        written_bytes: job.downloaded_bytes,
        is_complete: job.state === 'completed',
      },
    ];
  }, [details?.chunks, job]);

  const activeConnections = useMemo(() => {
    if (!job) return 0;
    if (details) return details.active_connections;
    return isTransferActive(job.state) ? Math.max(1, job.chunk_count || 1) : 0;
  }, [details, job]);

  const completedSegmentsCount = useMemo(
    () => segments.filter((s) => s.is_complete).length,
    [segments]
  );

  const statusMeta = job ? formatStatusLabel(job) : { text: 'Loading…', cls: 'ac2' };

  const downloadedText = useMemo(() => {
    if (!job) return '—';
    const dStr = fmtBExact(job.state === 'completed' && job.total_bytes ? job.total_bytes : job.downloaded_bytes);
    if (pctKnown !== null) {
      return `${dStr}  ( ${pctKnown.toFixed(2)} % )`;
    }
    return dStr;
  }, [job, pctKnown]);

  const transferRateText = useMemo(() => {
    if (!job) return '—';
    if (job.state === 'downloading' || job.state === 'probing') {
      return job.speed_bps && job.speed_bps > 0 ? fmtSp(job.speed_bps) : '0 KB/s';
    }
    return '—';
  }, [job]);

  const timeLeftText = useMemo(() => {
    if (!job) return '—';
    if (job.state === 'completed') return 'Finished';
    if (job.state === 'downloading') return fmtT(job.eta_seconds);
    return '—';
  }, [job]);

  const renderFooter = () => {
    if (!job) {
      return (
        <div className="dl-pf">
          <span className="dl-hint">Loading download details…</span>
          <button type="button" className="dl-bt" onClick={closePopupWindow}>
            Close
          </button>
          <button type="button" className="dl-bt" disabled>
            Pause
          </button>
        </div>
      );
    }

    const st = job.state;
    const folderLabel = parentFolderLabel(job.target_path);

    if (st === 'completed') {
      return (
        <div className="dl-pf">
          <button
            type="button"
            className="dl-gh"
            onClick={() => runAction(() => invoke('open_folder', { path: job.target_path }))}
            title={`Open folder: ${folderLabel}`}
          >
            <ToriIcon name="fd" />
            <span>Open folder</span>
          </button>
          <button
            type="button"
            className="dl-bt"
            disabled={actionBusy}
            onClick={closePopupWindow}
          >
            Close
          </button>
          <button
            type="button"
            className="dl-bt def"
            disabled={actionBusy}
            onClick={() => runAction(() => invoke('open_file', { path: job.target_path }))}
          >
            Open
          </button>
        </div>
      );
    }

    if (st === 'failed' || st === 'cancelled') {
      const hintTxt =
        st === 'failed'
          ? job.error_message || 'Connection lost'
          : 'Cancelled';
      return (
        <div className="dl-pf">
          <span className="dl-hint" title={hintTxt}>
            {hintTxt}
          </span>
          <button
            type="button"
            className="dl-bt"
            disabled={actionBusy}
            onClick={closePopupWindow}
          >
            Close
          </button>
          <button
            type="button"
            className="dl-bt def"
            disabled={actionBusy}
            onClick={() => runAction(() => invoke('retry_download', { id: job.id }))}
          >
            Retry
          </button>
        </div>
      );
    }

    if (st === 'paused') {
      return (
        <div className="dl-pf">
          <span className="dl-hint">Paused</span>
          <button
            type="button"
            className="dl-bt"
            disabled={actionBusy}
            onClick={() => runAction(() => invoke('cancel_download', { id: job.id }))}
          >
            Cancel
          </button>
          <button
            type="button"
            className="dl-bt def"
            disabled={actionBusy}
            onClick={() => runAction(() => invoke('resume_download', { id: job.id }))}
          >
            Resume
          </button>
        </div>
      );
    }

    if (st === 'verifying') {
      return (
        <div className="dl-pf">
          <span className="dl-hint">Finalizing file on disk…</span>
          <button
            type="button"
            className="dl-bt"
            disabled={actionBusy}
            onClick={closePopupWindow}
          >
            Close
          </button>
          <button type="button" className="dl-bt def" disabled>
            Saving…
          </button>
        </div>
      );
    }

    const activeLimitBps = details?.job_speed_limit_bps || 0;
    const activeHint =
      activeLimitBps > 0
        ? `Speed limit: ${Math.max(1, Math.round(activeLimitBps / 1000))} KB/s`
        : `${activeConnections} connections active`;

    return (
      <div className="dl-pf">
        <span className="dl-hint" title={activeHint}>
          {activeHint}
        </span>
        <button
          type="button"
          className="dl-bt"
          disabled={actionBusy}
          onClick={() => runAction(() => invoke('cancel_download', { id: job.id }))}
        >
          Cancel
        </button>
        <button
          type="button"
          className="dl-bt def"
          disabled={actionBusy || st === 'pausing'}
          onClick={() => runAction(() => invoke('pause_download', { id: job.id }))}
        >
          {st === 'pausing' ? 'Pausing…' : 'Pause'}
        </button>
      </div>
    );
  };

  return (
    <div className="dl-popup-root">
      <div
        ref={winRef}
        id="w"
        className={compact ? 'dl-pop m' : 'dl-pop'}
        style={{ '--rc': rcColor } as React.CSSProperties}
        data-job-id={job?.id || targetId || ''}
        data-state={job?.state || 'loading'}
      >
        <div
          className="dl-tbar"
          onMouseDown={handleTitleMouseDown}
          onDoubleClick={() => compact && setCompact(false)}
          title={job?.filename || windowTitle}
        >
          <ToriLogo size={20} variant="256" className="dl-sm" alt="" />
          <span id="wt" className="dl-tt">
            {windowTitle}
          </span>
          <span className="dl-wc">
            <button
              type="button"
              id="mn"
              className="dl-wcb"
              title={compact ? 'Restore Progress Window' : 'Minimize to thin progress bar'}
              aria-label={compact ? 'Restore Progress Window' : 'Minimize'}
              onClick={() => setCompact((c) => !c)}
            >
              {compact ? (
                <svg viewBox="0 0 10 10" aria-hidden="true">
                  <rect x="0.5" y="0.5" width="9" height="9" rx="1" />
                </svg>
              ) : (
                <svg viewBox="0 0 10 10" aria-hidden="true">
                  <path d="M0 5h10" />
                </svg>
              )}
            </button>
            <button
              type="button"
              id="cl"
              className="dl-wcb dl-cl"
              title="Close (download keeps running)"
              aria-label="Close"
              onClick={closePopupWindow}
            >
              <svg viewBox="0 0 10 10" aria-hidden="true">
                <path d="M0 0l10 10M10 0L0 10" />
              </svg>
            </button>
          </span>
        </div>

        <div className="dl-mini" aria-hidden={!compact}>
          <i
            className={isUnknownBar ? 'unknown' : ''}
            style={{ width: isUnknownBar ? '100%' : `${barWidthPct.toFixed(2)}%` }}
          />
        </div>

        <div className="dl-pm">
          <div className="dl-tabs" role="tablist">
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === 'status'}
              className={activeTab === 'status' ? 'on' : ''}
              onClick={() => setActiveTab('status')}
            >
              Download status
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === 'limiter'}
              className={activeTab === 'limiter' ? 'on' : ''}
              onClick={() => setActiveTab('limiter')}
            >
              Speed limiter
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === 'completion'}
              className={activeTab === 'completion' ? 'on' : ''}
              onClick={() => setActiveTab('completion')}
            >
              Options on completion
            </button>
          </div>

          {activeTab === 'status' && (
            <div className="dl-pane" data-pane="status">
              <div className="dl-pu" title={job?.url || ''}>
                {job?.url || '—'}
              </div>

              <div className="dl-r">
                <span>Status</span>
                <b className={statusMeta.cls} title={job?.error_message || statusMeta.text}>
                  {statusMeta.text}
                </b>
              </div>

              <div className="dl-r">
                <span>File size</span>
                <b>{job ? fmtBExact(job.total_bytes) : '—'}</b>
              </div>

              <div className="dl-r">
                <span>Downloaded</span>
                <b>{downloadedText}</b>
              </div>

              <div className="dl-r">
                <span>Transfer rate</span>
                <b>{transferRateText}</b>
              </div>

              <div className="dl-r">
                <span>Time left</span>
                <b>{timeLeftText}</b>
              </div>

              <div className="dl-r">
                <span>Resume capability</span>
                <b className={job?.is_resumable ? 'ok' : ''}>
                  {job ? (job.is_resumable ? 'Yes' : 'No') : '—'}
                </b>
              </div>

              {job?.state === 'failed' && job.error_message && (
                <div className="dl-err-banner" title={job.error_message}>
                  {job.error_message}
                </div>
              )}

              <div className="dl-pbw" aria-label="Overall progress">
                <i
                  className={isUnknownBar ? 'unknown' : ''}
                  style={{ width: isUnknownBar ? '100%' : `${barWidthPct.toFixed(2)}%` }}
                />
              </div>

              <div className="dl-sl">
                <span>
                  Connections : <b id="dl-conn-count">{activeConnections}</b>
                </span>
                {segments.length > 1 && (
                  <span>
                    {completedSegmentsCount} / {segments.length} parts complete
                  </span>
                )}
              </div>

              <div className="dl-seg">
                {segments.map((seg) => {
                  const span =
                    seg.end_byte >= seg.start_byte ? seg.end_byte - seg.start_byte + 1 : 0;
                  let segPct = 0;
                  if (seg.is_complete || job?.state === 'completed') {
                    segPct = 100;
                  } else if (span > 0) {
                    segPct = Math.min(100, Math.max(0, (seg.written_bytes / span) * 100));
                  } else if (seg.written_bytes > 0 && isTransferActive(job?.state || 'downloading')) {
                    segPct = 50;
                  }
                  return (
                    <div
                      key={seg.chunk_index}
                      className="dl-sg"
                      title={`Part ${seg.chunk_index + 1}: ${segPct.toFixed(0)}%`}
                    >
                      <i style={{ width: `${segPct.toFixed(1)}%` }} />
                    </div>
                  );
                })}
              </div>
            </div>
          )}

          {activeTab === 'limiter' && (
            <div className="dl-pane" data-pane="limiter">
              <div className="dl-ck">
                <ToggleSwitch
                  id="dl-lim-enable"
                  checked={limiterEnabled}
                  onChange={handleToggleLimiter}
                  ariaLabel="Use speed limiter"
                />
                <label htmlFor="dl-lim-enable">Use speed limiter</label>
              </div>

              <div className={`dl-r ${!limiterEnabled ? 'dis' : ''}`}>
                <span>Maximum speed</span>
                <b>
                  <input
                    id="dl-lim-value"
                    className="dl-fi"
                    type="number"
                    min={1}
                    max={1048576}
                    disabled={!limiterEnabled}
                    value={limiterKbpsInput}
                    onFocus={() => {
                      limiterEditingRef.current = true;
                    }}
                    onChange={(e) => handleKbpsChange(e.target.value)}
                    onBlur={() => {
                      limiterEditingRef.current = false;
                      if (limiterEnabled) {
                        if (limiterDebounceRef.current !== null) {
                          window.clearTimeout(limiterDebounceRef.current);
                          limiterDebounceRef.current = null;
                        }
                        commitSpeedLimit(true, limiterKbpsInput);
                      }
                    }}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter' && limiterEnabled) {
                        if (limiterDebounceRef.current !== null) {
                          window.clearTimeout(limiterDebounceRef.current);
                          limiterDebounceRef.current = null;
                        }
                        commitSpeedLimit(true, limiterKbpsInput);
                      }
                    }}
                  />{' '}
                  KB/s
                </b>
              </div>

              <div className="dl-note">
                {limiterEnabled
                  ? `Throttles this download immediately to ${Math.max(
                      1,
                      parseInt(limiterKbpsInput, 10) || DEFAULT_SPEED_KBPS
                    )} KB/s without affecting global settings.`
                  : 'Enable to cap bandwidth for this download without affecting other active transfers.'}
                {details && details.global_speed_limit_bps > 0 && (
                  <div>
                    Global Settings limiter is active at{' '}
                    {Math.max(1, Math.round(details.global_speed_limit_bps / 1024))} KB/s.
                  </div>
                )}
              </div>
            </div>
          )}

          {activeTab === 'completion' && (
            <div className="dl-pane" data-pane="completion">
              <div className="dl-ck">
                <ToggleSwitch
                  id="dl-opt-close"
                  checked={completionOpts.close_on_complete}
                  onChange={(checked) => handleCompletionOptionChange('close_on_complete', checked)}
                  ariaLabel="Close this window when the download completes"
                />
                <label htmlFor="dl-opt-close">Close this window when the download completes</label>
              </div>

              <div className="dl-ck">
                <ToggleSwitch
                  id="dl-opt-notify"
                  checked={completionOpts.notify_on_complete}
                  onChange={(checked) => handleCompletionOptionChange('notify_on_complete', checked)}
                  ariaLabel="Show a notification when complete"
                />
                <label htmlFor="dl-opt-notify">Show a notification when complete</label>
              </div>

              <div className="dl-ck">
                <ToggleSwitch
                  id="dl-opt-open"
                  checked={completionOpts.open_on_complete}
                  onChange={(checked) => handleCompletionOptionChange('open_on_complete', checked)}
                  ariaLabel="Open the file when complete"
                />
                <label htmlFor="dl-opt-open">Open the file when complete</label>
              </div>

              <div className="dl-note">
                Saved automatically for this download and enforced even if you close this window.
              </div>
            </div>
          )}
        </div>

        {renderFooter()}
      </div>
    </div>
  );
};
