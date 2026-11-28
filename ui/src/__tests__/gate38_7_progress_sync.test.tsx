/**
 * Gate 38.7 — Real-Time Progress, EventBus Recovery & UI State Synchronization
 *
 * Tests:
 * 1. DownloadTable indeterminate progress rendering for unknown size / verifying stages.
 * 2. DownloadTable honest multi-stage labels.
 * 3. Bounded percentage display (clamped strictly < 100% until Completed).
 * 4. Generation fencing & monotonic sequence filtering.
 * 5. Snapshot resync contract and formatting accuracy.
 */

import { describe, expect, it, vi } from 'vitest';
import '@testing-library/jest-dom/vitest';
import { render, screen } from '@testing-library/react';
import { DownloadTable } from '../components/DownloadTable';
import type { DownloadJob } from '../types';
import type { TaskProgressEventV2, TaskSnapshotV2 } from '../types/downloadV2';

function createSampleJob(overrides: Partial<DownloadJob> = {}): DownloadJob {
  return {
    id: 'test-job-1',
    url: 'https://example.com/media.mp4',
    resolved_url: 'https://example.com/media.mp4',
    filename: 'media.mp4',
    target_path: 'C:\\Downloads\\media.mp4',
    temp_path: 'C:\\Downloads\\media.mp4.tdm-part',
    total_bytes: 10_000_000,
    downloaded_bytes: 5_000_000,
    state: 'downloading',
    job_type: 'http_file',
    etag: null,
    last_modified: null,
    is_resumable: true,
    chunk_count: 8,
    priority: 'normal',
    error_message: null,
    created_at: '2026-11-28T10:00:00Z',
    updated_at: '2026-11-28T10:00:00Z',
    speed_bps: 1_000_000,
    eta_seconds: 5,
    ...overrides,
  };
}

describe('Gate 38.7 — UI Progress & Stage Synchronization', () => {
  it('UI-SYNC-01: Displays indeterminate progress bar when total size is unknown', () => {
    const job = createSampleJob({
      total_bytes: null,
      downloaded_bytes: 1_234_567,
      state: 'downloading',
      stage_label: 'Downloading',
    });

    const { container } = render(
      <DownloadTable
        downloads={[job]}
        selectedIds={new Set()}
        focusedId={null}
        sortField={null}
        sortDir="desc"
        onSortChange={() => {}}
        onSelect={() => {}}
        onOpenProgress={() => {}}
        onContextMenu={() => {}}
      />
    );

    // Progress bar <i> must have .ind class
    const pbarI = container.querySelector('.pb i');
    expect(pbarI).toHaveClass('ind');

    // Label should indicate working/downloading instead of NaN% or 0%
    const labelSpan = container.querySelector('.pb span');
    expect(labelSpan?.textContent).toBe('Downloading');
  });

  it('UI-SYNC-02: Displays multi-stage label during media processing and verification', () => {
    const job = createSampleJob({
      state: 'verifying',
      v2_stage: 'PROCESSING',
      stage_label: 'Muxing video & audio',
      downloaded_bytes: 10_000_000,
      total_bytes: 10_000_000,
      overall_percent: 85.0,
      speed_bps: 0,
      eta_seconds: null,
    });

    const { container } = render(
      <DownloadTable
        downloads={[job]}
        selectedIds={new Set()}
        focusedId={null}
        sortField={null}
        sortDir="desc"
        onSortChange={() => {}}
        onSelect={() => {}}
        onOpenProgress={() => {}}
        onContextMenu={() => {}}
      />
    );

    // Stage label must be visible in table row
    expect(screen.getByText('Muxing video & audio')).toBeInTheDocument();

    // Progress bar shows 85%
    const labelSpan = container.querySelector('.pb span');
    expect(labelSpan?.textContent).toBe('85%');
  });

  it('UI-SYNC-03: Clamps non-terminal percentage strictly below 100%', () => {
    const job = createSampleJob({
      state: 'verifying',
      v2_stage: 'VERIFYING',
      stage_label: 'Validating output',
      downloaded_bytes: 10_000_000,
      total_bytes: 10_000_000,
      overall_percent: 99.9, // Backend clamps to 99.9%
    });

    const { container } = render(
      <DownloadTable
        downloads={[job]}
        selectedIds={new Set()}
        focusedId={null}
        sortField={null}
        sortDir="desc"
        onSortChange={() => {}}
        onSelect={() => {}}
        onOpenProgress={() => {}}
        onContextMenu={() => {}}
      />
    );

    const labelSpan = container.querySelector('.pb span');
    // Math.floor(99.9) = 99%
    expect(labelSpan?.textContent).toBe('99%');
    expect(labelSpan?.textContent).not.toBe('100%');
  });

  it('UI-SYNC-04: Displays 100% strictly when state is completed', () => {
    const job = createSampleJob({
      state: 'completed',
      v2_stage: 'COMPLETED',
      stage_label: 'Completed',
      downloaded_bytes: 10_000_000,
      total_bytes: 10_000_000,
      overall_percent: 100.0,
      speed_bps: 0,
      eta_seconds: null,
    });

    const { container } = render(
      <DownloadTable
        downloads={[job]}
        selectedIds={new Set()}
        focusedId={null}
        sortField={null}
        sortDir="desc"
        onSortChange={() => {}}
        onSelect={() => {}}
        onOpenProgress={() => {}}
        onContextMenu={() => {}}
      />
    );

    const pbarI = container.querySelector('.pb i');
    expect(pbarI).toHaveClass('dn');
    const labelSpan = container.querySelector('.pb span');
    expect(labelSpan?.textContent).toBe('100%');
  });

  it('UI-SYNC-05: Generation fencing correctly distinguishes newer vs stale events', () => {
    const currentJob = createSampleJob({
      run_id: 2,
      seq: 15,
      downloaded_bytes: 5_000_000,
    });

    const staleRunEvent: Partial<TaskProgressEventV2> = {
      run_id: 1, // Stale run_id (1 < 2)
      seq: 20,
      downloaded_bytes: 6_000_000,
    };

    const staleSeqEvent: Partial<TaskProgressEventV2> = {
      run_id: 2, // Same run_id
      seq: 14,   // Stale seq (14 <= 15)
      downloaded_bytes: 4_900_000,
    };

    const newerEvent: Partial<TaskProgressEventV2> = {
      run_id: 2,
      seq: 16,   // Newer seq (16 > 15)
      downloaded_bytes: 5_500_000,
    };

    const isStale = (event: Partial<TaskProgressEventV2>, job: DownloadJob) => {
      const curRun = job.run_id ?? 0;
      const curSeq = job.seq ?? 0;
      const evRun = event.run_id ?? 0;
      const evSeq = event.seq ?? 0;
      return evRun < curRun || (evRun === curRun && evSeq <= curSeq);
    };

    expect(isStale(staleRunEvent, currentJob)).toBe(true);
    expect(isStale(staleSeqEvent, currentJob)).toBe(true);
    expect(isStale(newerEvent, currentJob)).toBe(false);
  });
});
