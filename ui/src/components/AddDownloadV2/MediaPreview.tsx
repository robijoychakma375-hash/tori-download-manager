import React, { useState } from 'react';
import type {
  DiscoveryResult,
  NormalizedFormatCatalog,
  ValidatedSelectionPlan,
} from '../../types/downloadV2';
import {
  formatDurationHonest,
  formatOutputContainerExtension,
  formatResourceSizeLabel,
} from '../../types/downloadV2';
import { isSafeRasterDataUri } from '../../ipc/tauriClient';
import { AudioIcon, FileIcon, PlaylistIcon, VideoIcon } from './AddDownloadV2Icons';

export interface MediaPreviewProps {
  discovery: DiscoveryResult;
  catalog: NormalizedFormatCatalog | null;
  planned: ValidatedSelectionPlan | null;
  thumbnailDataUri: string | null;
}

function resourceKindLabel(kind: DiscoveryResult['resource_kind']): string {
  switch (kind) {
    case 'direct_file':
      return 'Direct File';
    case 'single_video':
      return 'Video';
    case 'audio_resource':
      return 'Audio';
    case 'playlist':
      return 'Playlist';
    case 'dynamic_mix_radio':
      return 'YouTube Mix / Radio';
    case 'hls_stream':
      return 'HLS Stream';
    case 'dash_stream':
      return 'DASH Stream';
    case 'live_stream':
      return 'Live Stream';
    case 'unsupported':
      return 'Unsupported';
  }
}

export const MediaPreview: React.FC<MediaPreviewProps> = ({
  discovery,
  catalog,
  planned,
  thumbnailDataUri,
}) => {
  const [imgFailed, setImgFailed] = useState(false);
  const meta = discovery.metadata;
  const title =
    meta?.title ||
    catalog?.title ||
    meta?.direct_probe?.suggested_filename ||
    discovery.playlist_context?.playlist_title ||
    'Untitled Resource';

  const creator = meta?.channel || meta?.creator_uploader || null;
  const platform = meta?.source_platform || discovery.source.platform || null;
  const isDirect = discovery.resource_kind === 'direct_file';
  const durationLabel = isDirect ? null : formatDurationHonest(meta?.duration_secs ?? catalog?.duration_secs);
  const safeThumb = !imgFailed && isSafeRasterDataUri(thumbnailDataUri) ? thumbnailDataUri : null;

  const selectedSummary = planned
    ? `${formatOutputContainerExtension(planned.task_plan.output_plan.container).toUpperCase()} · ${formatResourceSizeLabel(
        planned.task_plan.format_selection.expected_size
      )}`
    : null;

  const renderFallbackIcon = () => {
    if (isDirect) return <FileIcon size={24} />;
    if (discovery.resource_kind === 'audio_resource') return <AudioIcon size={24} />;
    if (discovery.resource_kind === 'playlist') return <PlaylistIcon size={24} />;
    return <VideoIcon size={24} />;
  };

  return (
    <div className="addv2-preview-card" data-testid="media-preview-card">
      <div className="addv2-thumb-box" aria-hidden="true">
        {safeThumb ? (
          <img
            src={safeThumb}
            alt=""
            className="addv2-thumb-img"
            onError={() => setImgFailed(true)}
          />
        ) : (
          renderFallbackIcon()
        )}
      </div>

      <div className="addv2-preview-meta">
        <p className="addv2-preview-title" title={title}>
          {title}
        </p>

        <div className="addv2-preview-sub">
          {creator && <span>{creator}</span>}
          {durationLabel && <span>{durationLabel}</span>}
          {platform && <span>{platform}</span>}
          <span className="addv2-badge">{resourceKindLabel(discovery.resource_kind)}</span>
          {discovery.live_status === 'live_now' && (
            <span className="addv2-badge addv2-badge-bad">LIVE NOW</span>
          )}
          {discovery.live_status === 'upcoming' && (
            <span className="addv2-badge addv2-badge-warn">UPCOMING LIVE</span>
          )}
          {selectedSummary && (
            <span className="addv2-badge addv2-badge-accent">{selectedSummary}</span>
          )}
        </div>
      </div>
    </div>
  );
};
