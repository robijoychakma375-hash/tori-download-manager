import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { DownloadJob, SortDirection, SortField } from '../types';
import {
  fileTypeBadge,
  fmtB,
  fmtSp,
  fmtT,
  stateLabel,
} from '../utils';
import { ToriIcon } from './Icons';

const STANDARD_ROW_HEIGHT = 66;
const COMPACT_ROW_HEIGHT = 52;
const OVERSCAN = 6;

interface DownloadTableProps {
  downloads: DownloadJob[];
  selectedIds: Set<string>;
  focusedId: string | null;
  sortField: SortField | null;
  sortDir: SortDirection;
  compactRows?: boolean;
  onSortChange: (field: SortField) => void;
  onSelect: (e: React.MouseEvent, id: string) => void;
  onOpenProgress: (job: DownloadJob) => void;
  onPauseResume?: (job: DownloadJob) => void;
  onCancel?: (job: DownloadJob) => void;
  onRetry?: (job: DownloadJob) => void;
  onOpenFolder?: (path: string) => void;
  onDelete?: (jobs: DownloadJob[]) => void;
  onContextMenu: (e: React.MouseEvent, job: DownloadJob) => void;
  onBackgroundClick?: (e: React.MouseEvent) => void;
}

interface TableRowProps {
  job: DownloadJob;
  rowIndex: number;
  isSelected: boolean;
  onSelect: (e: React.MouseEvent, id: string) => void;
  onOpenProgress: (job: DownloadJob) => void;
  onPauseResume: (job: DownloadJob) => void;
  onCancel: (job: DownloadJob) => void;
  onRetry: (job: DownloadJob) => void;
  onOpenFolder: (path: string) => void;
  onDelete: (jobs: DownloadJob[]) => void;
  onContextMenu: (e: React.MouseEvent, job: DownloadJob) => void;
}

function getStateColor(state: DownloadJob['state']): string {
  switch (state) {
    case 'completed':
      return 'var(--green)';
    case 'paused':
    case 'queued':
    case 'scheduled':
    case 'pausing':
      return 'var(--purple)';
    case 'failed':
    case 'cancelled':
      return 'var(--pink)';
    default:
      return 'var(--red-1)';
  }
}

const TableRow = React.memo<TableRowProps>(
  ({
    job,
    rowIndex,
    isSelected,
    onSelect,
    onOpenProgress,
    onPauseResume,
    onCancel,
    onRetry,
    onOpenFolder,
    onDelete,
    onContextMenu,
  }) => {
    const badge = fileTypeBadge(job);
    const total = job.total_bytes || 0;
    const downloaded = job.downloaded_bytes || 0;
    const isComplete = job.state === 'completed';
    const isDownloading = job.state === 'downloading' || job.state === 'probing';
    const isVerifying = job.state === 'verifying';
    const isPaused =
      job.state === 'paused' ||
      job.state === 'queued' ||
      job.state === 'scheduled' ||
      job.state === 'pausing';
    const isFailed = job.state === 'failed' || job.state === 'cancelled';

    const hasKnownTotal = total > 0;
    const isIndeterminate =
      (!hasKnownTotal && (isDownloading || isVerifying)) ||
      (isVerifying && job.overall_percent == null);

    const percent = isComplete
      ? 100
      : job.overall_percent != null
        ? Math.min(99.9, Math.max(0, job.overall_percent))
        : hasKnownTotal
          ? Math.min(99.9, Math.max(0, (downloaded / total) * 100))
          : 0;

    const pctDisplay = isIndeterminate
      ? job.stage_label && isVerifying
        ? job.stage_label
        : 'Downloading'
      : `${Math.floor(percent)}%`;

    const stateColor = getStateColor(job.state);
    const statusText =
      isVerifying && job.stage_label
        ? job.stage_label
        : stateLabel(job.state);

    const sizeSub = isComplete
      ? hasKnownTotal
        ? fmtB(total)
        : fmtB(downloaded)
      : hasKnownTotal
        ? `${fmtB(downloaded)} / ${fmtB(total)}`
        : downloaded > 0
          ? `${fmtB(downloaded)} / Unknown`
          : 'Waiting';

    const showStageSub =
      Boolean(job.stage_label) &&
      job.state !== 'completed' &&
      job.stage_label !== statusText;

    return (
      <div
        className={`gr rw ${isSelected ? 'sel' : ''}`}
        data-id={job.id}
        data-idx={rowIndex}
        role="row"
        aria-selected={isSelected}
        onClick={(e) => onSelect(e, job.id)}
        onDoubleClick={() => onOpenProgress(job)}
        onContextMenu={(e) => onContextMenu(e, job)}
      >
        {/* File Name + Colored Thumbnail + Size Subtitle */}
        <div className="fn" role="gridcell">
          <span
            className="th"
            style={
              {
                '--c1': badge.c1,
                '--c2': badge.c2,
                color: badge.isDarkText ? badge.darkTextColor : '#fff',
              } as React.CSSProperties
            }
            aria-hidden="true"
          >
            {badge.isVideoIcon ? (
              <svg viewBox="0 0 24 24">
                <path d="M8 5v14l11-7z" />
              </svg>
            ) : (
              badge.label
            )}
          </span>
          <div className="fn-meta">
            <button
              type="button"
              className="fn-link"
              data-o="1"
              title="Click to open the download popup"
              onClick={(e) => {
                e.stopPropagation();
                onOpenProgress(job);
              }}
            >
              {job.filename}
            </button>
            <span className="fn-sub">
              {sizeSub}
              {showStageSub ? ` · ${job.stage_label}` : ''}
            </span>
          </div>
        </div>

        {/* Progress Bar + Percentage */}
        <div
          className="pg"
          style={{ '--c': stateColor } as React.CSSProperties}
          role="gridcell"
          onClick={(e) => {
            e.stopPropagation();
            onOpenProgress(job);
          }}
          title="Click to open the download popup"
        >
          <div className="pb">
            <i
              className={
                isIndeterminate
                  ? 'ind'
                  : isComplete
                    ? 'dn'
                    : isPaused
                      ? 'pz'
                      : isFailed
                        ? 'fl'
                        : ''
              }
              style={{
                width: isIndeterminate ? '42%' : `${percent}%`,
              }}
            />
            <span className="pb-sr">{pctDisplay}</span>
          </div>
          <b className="pg-num">{isIndeterminate ? '—' : `${Math.floor(percent)}%`}</b>
        </div>

        {/* Speed */}
        <div className="sd" role="gridcell">
          {isDownloading ? (
            <>
              <ToriIcon name="run" style={{ color: 'var(--red-1)' }} />
              <span>{job.speed_bps && job.speed_bps > 0 ? fmtSp(job.speed_bps) : '0 KB/s'}</span>
            </>
          ) : isComplete ? (
            <>
              <ToriIcon name="done" style={{ color: 'var(--green)' }} />
              <span className="ok">Finished</span>
            </>
          ) : (
            <span className="mut">—</span>
          )}
        </div>

        {/* Time Left */}
        <div className="sd" role="gridcell">
          {isDownloading ? (
            <>
              <ToriIcon name="clk" />
              <span>{fmtT(job.eta_seconds)}</span>
            </>
          ) : (
            <span className="mut">—</span>
          )}
        </div>

        {/* Status Pill */}
        <div role="gridcell">
          <span
            className="pill"
            style={{ '--c': stateColor } as React.CSSProperties}
            title={job.error_message || statusText}
          >
            {statusText}
          </span>
        </div>

        {/* Actions */}
        <div className="ac" role="gridcell" onClick={(e) => e.stopPropagation()}>
          {(isDownloading || isVerifying) && (
            <>
              <button
                type="button"
                className="ib"
                title="Pause download"
                aria-label={`Pause ${job.filename}`}
                onClick={() => onPauseResume(job)}
              >
                <ToriIcon name="pause" />
              </button>
              <button
                type="button"
                className="ib"
                title="Cancel download"
                aria-label={`Cancel ${job.filename}`}
                onClick={() => onCancel(job)}
              >
                <ToriIcon name="x" />
              </button>
            </>
          )}

          {isComplete && (
            <>
              <button
                type="button"
                className="ib"
                title="Open containing folder"
                aria-label={`Open folder for ${job.filename}`}
                onClick={() => onOpenFolder(job.target_path)}
              >
                <ToriIcon name="fd" />
              </button>
              <button
                type="button"
                className="ib"
                title="Delete download"
                aria-label={`Delete ${job.filename}`}
                onClick={() => onDelete([job])}
              >
                <ToriIcon name="tr" />
              </button>
            </>
          )}

          {isPaused && (
            <>
              <button
                type="button"
                className="ib"
                title="Resume download"
                aria-label={`Resume ${job.filename}`}
                onClick={() => onPauseResume(job)}
              >
                <ToriIcon name="play" />
              </button>
              <button
                type="button"
                className="ib"
                title="Delete download"
                aria-label={`Delete ${job.filename}`}
                onClick={() => onDelete([job])}
              >
                <ToriIcon name="tr" />
              </button>
            </>
          )}

          {isFailed && (
            <>
              <button
                type="button"
                className="ib"
                title="Retry download"
                aria-label={`Retry ${job.filename}`}
                onClick={() => onRetry(job)}
              >
                <ToriIcon name="rt" />
              </button>
              <button
                type="button"
                className="ib"
                title="Delete download"
                aria-label={`Delete ${job.filename}`}
                onClick={() => onDelete([job])}
              >
                <ToriIcon name="tr" />
              </button>
            </>
          )}
        </div>
      </div>
    );
  }
);
TableRow.displayName = 'TableRow';

export const DownloadTable: React.FC<DownloadTableProps> = ({
  downloads,
  selectedIds,
  focusedId,
  sortField,
  sortDir,
  compactRows = false,
  onSortChange,
  onSelect,
  onOpenProgress,
  onPauseResume = () => { },
  onCancel = () => { },
  onRetry = () => { },
  onOpenFolder = () => { },
  onDelete = () => { },
  onContextMenu,
  onBackgroundClick,
}) => {
  const rowHeight = compactRows ? COMPACT_ROW_HEIGHT : STANDARD_ROW_HEIGHT;
  const scrollContainerRef = useRef<HTMLDivElement>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportHeight, setViewportHeight] = useState(500);

  useEffect(() => {
    const el = scrollContainerRef.current;
    if (!el) return;

    const updateSize = () => {
      setViewportHeight(el.clientHeight || 500);
    };
    updateSize();

    if (typeof ResizeObserver !== 'undefined') {
      const ro = new ResizeObserver(updateSize);
      ro.observe(el);
      return () => ro.disconnect();
    }
    window.addEventListener('resize', updateSize);
    return () => window.removeEventListener('resize', updateSize);
  }, []);

  useEffect(() => {
    if (!focusedId || !scrollContainerRef.current) return;
    const idx = downloads.findIndex((d) => d.id === focusedId);
    if (idx === -1) return;

    const el = scrollContainerRef.current;
    const rowTop = idx * rowHeight;
    const rowBottom = rowTop + rowHeight;
    if (rowTop < el.scrollTop) {
      el.scrollTop = rowTop;
    } else if (rowBottom > el.scrollTop + el.clientHeight) {
      el.scrollTop = rowBottom - el.clientHeight;
    }
  }, [focusedId, downloads, rowHeight]);

  const handleScroll = useCallback((e: React.UIEvent<HTMLDivElement>) => {
    setScrollTop(e.currentTarget.scrollTop);
  }, []);

  const { startIndex, visibleItems, topPad, bottomPad } = useMemo(() => {
    const totalCount = downloads.length;
    if (totalCount === 0) {
      return { startIndex: 0, visibleItems: [] as DownloadJob[], topPad: 0, bottomPad: 0 };
    }
    const start = Math.max(0, Math.floor(scrollTop / rowHeight) - OVERSCAN);
    const visibleCount = Math.ceil(viewportHeight / rowHeight) + OVERSCAN * 2;
    const end = Math.min(totalCount, start + visibleCount);

    return {
      startIndex: start,
      visibleItems: downloads.slice(start, end),
      topPad: start * rowHeight,
      bottomPad: Math.max(0, (totalCount - end) * rowHeight),
    };
  }, [downloads, scrollTop, viewportHeight, rowHeight]);

  const sortIndicator = (field: SortField) => {
    if (sortField !== field) return null;
    return sortDir === 'asc' ? ' ▲' : ' ▼';
  };

  return (
    <div className="lst" role="grid" aria-label="Downloads">
      <div className="gr hd" role="row">
        <button
          type="button"
          className="col-sort"
          onClick={() => onSortChange('filename')}
        >
          File Name{sortIndicator('filename')}
        </button>
        <button
          type="button"
          className="col-sort"
          onClick={() => onSortChange('status')}
        >
          Progress{sortIndicator('status')}
        </button>
        <button
          type="button"
          className="col-sort"
          onClick={() => onSortChange('speed')}
        >
          Speed{sortIndicator('speed')}
        </button>
        <button
          type="button"
          className="col-sort"
          onClick={() => onSortChange('eta')}
        >
          Time Left{sortIndicator('eta')}
        </button>
        <span>Status</span>
        <span>Actions</span>
      </div>

      <div
        className="rows"
        ref={scrollContainerRef}
        onScroll={handleScroll}
        onClick={onBackgroundClick}
      >
        {downloads.length === 0 ? (
          <div className="emp">No downloads here</div>
        ) : (
          <div className="rows-inner" style={{ paddingTop: topPad, paddingBottom: bottomPad }}>
            {visibleItems.map((job, idx) => (
              <TableRow
                key={job.id}
                job={job}
                rowIndex={startIndex + idx}
                isSelected={selectedIds.has(job.id)}
                onSelect={onSelect}
                onOpenProgress={onOpenProgress}
                onPauseResume={onPauseResume}
                onCancel={onCancel}
                onRetry={onRetry}
                onOpenFolder={onOpenFolder}
                onDelete={onDelete}
                onContextMenu={onContextMenu}
              />
            ))}
          </div>
        )}
      </div>
    </div>
  );
};
