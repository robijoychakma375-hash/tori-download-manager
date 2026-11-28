import React from 'react';
import type {
  NormalizedFormatCatalog,
  ResumeCapability,
  ValidatedSelectionPlan,
} from '../../types/downloadV2';
import {
  formatOutputContainerExtension,
  formatResourceSizeLabel,
} from '../../types/downloadV2';
import { ChevronIcon } from './AddDownloadV2Icons';

export interface FormatDetailsProps {
  catalog: NormalizedFormatCatalog;
  planned: ValidatedSelectionPlan;
}

function resumeLabel(cap: ResumeCapability): string {
  switch (cap) {
    case 'byte_exact_range':
      return 'Byte-exact HTTP Range';
    case 'segment_checkpoint':
      return 'Segment checkpoint';
    case 'restart_only':
      return 'Restart only';
    case 'not_supported':
      return 'Not supported';
  }
}

export const FormatDetails: React.FC<FormatDetailsProps> = ({ catalog, planned }) => {
  const fs = planned.task_plan.format_selection;
  const proc = planned.processing_plan;
  const videoEntry = fs.video_format_id
    ? catalog.formats.find((f) => f.source_format_id === fs.video_format_id) ?? null
    : null;
  const audioEntry = fs.audio_format_id
    ? catalog.formats.find((f) => f.source_format_id === fs.audio_format_id) ?? null
    : null;

  const sourceIds = [fs.video_format_id, fs.audio_format_id].filter(Boolean).join(' + ') || '—';
  const resolution =
    videoEntry?.video?.width && videoEntry.video.height
      ? `${videoEntry.video.width}×${videoEntry.video.height}`
      : videoEntry?.video?.display_resolution || '—';
  const fps = videoEntry?.video?.fps ? `${Math.round(videoEntry.video.fps)} FPS` : '—';
  const bitrate =
    videoEntry?.video?.video_bitrate_kbps ||
    audioEntry?.audio?.audio_bitrate_kbps ||
    videoEntry?.total_bitrate_kbps ||
    audioEntry?.total_bitrate_kbps;
  const audioLang =
    audioEntry?.audio?.language ||
    videoEntry?.audio?.language ||
    planned.stream_pair?.audio_language ||
    'Not reported';
  const availability = videoEntry?.availability.status || audioEntry?.availability.status || 'available';

  return (
    <details className="addv2-details" data-testid="format-details-disclosure">
      <summary>
        <span>Technical Format &amp; Processing Details</span>
        <ChevronIcon />
      </summary>
      <div className="addv2-details-body">
        <div className="addv2-kv-grid">
          <div className="addv2-kv">
            <span className="addv2-kv-k">Source Format ID</span>
            <span className="addv2-kv-v addv2-mono">{sourceIds}</span>
          </div>
          <div className="addv2-kv">
            <span className="addv2-kv-k">Output Container</span>
            <span className="addv2-kv-v">
              .{formatOutputContainerExtension(planned.task_plan.output_plan.container)}
            </span>
          </div>
          <div className="addv2-kv">
            <span className="addv2-kv-k">Video Codec</span>
            <span className="addv2-kv-v">{fs.video_codec || 'None'}</span>
          </div>
          <div className="addv2-kv">
            <span className="addv2-kv-k">Audio Codec</span>
            <span className="addv2-kv-v">{fs.audio_codec || 'None'}</span>
          </div>
          <div className="addv2-kv">
            <span className="addv2-kv-k">Resolution</span>
            <span className="addv2-kv-v">{resolution}</span>
          </div>
          <div className="addv2-kv">
            <span className="addv2-kv-k">Frame Rate</span>
            <span className="addv2-kv-v">{fps}</span>
          </div>
          <div className="addv2-kv">
            <span className="addv2-kv-k">Bitrate</span>
            <span className="addv2-kv-v">{bitrate ? `${Math.round(bitrate)} kbps` : 'Unknown'}</span>
          </div>
          <div className="addv2-kv">
            <span className="addv2-kv-k">File Size</span>
            <span className="addv2-kv-v">{formatResourceSizeLabel(fs.expected_size)}</span>
          </div>
          <div className="addv2-kv">
            <span className="addv2-kv-k">Audio Language</span>
            <span className="addv2-kv-v">{audioLang}</span>
          </div>
          <div className="addv2-kv">
            <span className="addv2-kv-k">FFmpeg Processing</span>
            <span className="addv2-kv-v">{proc.decision}</span>
          </div>
          <div className="addv2-kv">
            <span className="addv2-kv-k">Availability</span>
            <span className="addv2-kv-v">{availability}</span>
          </div>
          <div className="addv2-kv">
            <span className="addv2-kv-k">Resume Capability</span>
            <span className="addv2-kv-v">{resumeLabel(planned.task_plan.resume_capability)}</span>
          </div>
        </div>

        {fs.requires_mux && (
          <div className="addv2-hint">
            Video and audio streams are downloaded separately and muxed; final file size may differ
            slightly due to container overhead.
          </div>
        )}
      </div>
    </details>
  );
};
