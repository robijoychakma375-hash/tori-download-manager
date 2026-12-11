import React from 'react';
import type { DiscoveryResult, ValidatedDownloadInput } from '../../types/downloadV2';
import { formatDurationHonest } from '../../types/downloadV2';
import { AlertTriangleIcon, PlaylistIcon } from './AddDownloadV2Icons';

export interface ResourceTypeBannerProps {
  classification: ValidatedDownloadInput | null;
  discovery: DiscoveryResult | null;
  onUseCurrentVideo: () => void;
  onInspectPlaylist: () => void;
  onOpenPlaylistModal?: (url: string) => void;
}

export const ResourceTypeBanner: React.FC<ResourceTypeBannerProps> = ({
  classification,
  discovery,
  onUseCurrentVideo,
  onInspectPlaylist,
  onOpenPlaylistModal,
}) => {
  const isDynamicMix =
    discovery?.resource_kind === 'dynamic_mix_radio' ||
    discovery?.playlist_context?.is_dynamic_mix_radio === true ||
    classification?.preliminary_kind === 'dynamic_mix_radio';

  const isAmbiguousBoth =
    discovery?.ambiguity.kind === 'video_and_playlist' ||
    classification?.ambiguity.kind === 'video_and_playlist';

  const playlistCtx = discovery?.playlist_context ?? discovery?.metadata?.playlist_context ?? null;
  const isStandardPlaylist = discovery?.resource_kind === 'playlist' && !isDynamicMix;

  if (isDynamicMix) {
    return (
      <div className="addv2-alert addv2-alert-warn" role="status" data-testid="mix-radio-banner">
        <div className="addv2-alert-body">
          <AlertTriangleIcon className="addv2-alert-icon" />
          <div>
            <strong>YouTube Mix/Radio detected.</strong> This is a dynamic queue. You can download
            the current video, but not treat the Mix as a fixed batch playlist.
          </div>
        </div>
        <div className="addv2-alert-actions">
          <button
            type="button"
            className="btn def addv2-btn-compact"
            onClick={onUseCurrentVideo}
          >
            Use Current Video
          </button>
        </div>
      </div>
    );
  }

  if (isAmbiguousBoth) {
    const playlistUrl =
      (discovery?.ambiguity.kind === 'video_and_playlist'
        ? discovery.ambiguity.playlist_canonical_url
        : null) ||
      classification?.youtube?.playlist_canonical_url ||
      discovery?.source.source_url ||
      '';

    return (
      <div className="addv2-alert addv2-alert-info" role="status" data-testid="ambiguous-banner">
        <div className="addv2-alert-body">
          <PlaylistIcon className="addv2-alert-icon" />
          <div>
            <strong>Link contains both a single video and a playlist.</strong> Choose how you want
            to inspect it. TORI will not automatically expand the playlist.
          </div>
        </div>
        <div className="addv2-alert-actions">
          <button
            type="button"
            className="btn def addv2-btn-compact"
            onClick={onUseCurrentVideo}
          >
            Use Current Video
          </button>
          <button
            type="button"
            className="btn addv2-btn-compact"
            onClick={onInspectPlaylist}
          >
            Preview Playlist
          </button>
          {onOpenPlaylistModal && playlistUrl && (
            <button
              type="button"
              className="btn addv2-btn-compact"
              onClick={() => onOpenPlaylistModal(playlistUrl)}
            >
              Playlist Downloader
            </button>
          )}
        </div>
      </div>
    );
  }

  if (isStandardPlaylist) {
    const items = playlistCtx?.items ?? [];
    const totalCount =
      playlistCtx?.reported_item_count ??
      discovery?.metadata?.playlist_item_count ??
      items.length;
    const playlistUrl =
      classification?.youtube?.playlist_canonical_url || discovery?.source.canonical_url || '';

    return (
      <div className="addv2-section-card" data-testid="standard-playlist-panel">
        <div className="addv2-label-row">
          <div className="addv2-inline-row">
            <PlaylistIcon />
            <strong>
              {playlistCtx?.playlist_title || discovery?.metadata?.title || 'Standard Playlist'}
            </strong>
            <span className="addv2-badge addv2-badge-accent">
              {totalCount} {totalCount === 1 ? 'item' : 'items'}
            </span>
          </div>
          {onOpenPlaylistModal && playlistUrl && (
            <button
              type="button"
              className="btn def addv2-btn-compact"
              onClick={() => onOpenPlaylistModal(playlistUrl)}
            >
              Open Playlist Downloader
            </button>
          )}
        </div>

        <div className="addv2-hint">
          Bounded preview ({items.length} shown, cap {playlistCtx?.max_items_limit ?? 50}
          {playlistCtx?.truncated ? ' — truncated for safety' : ''}). Playlists are never
          auto-expanded into unbounded tasks.
        </div>

        {items.length > 0 && (
          <div className="addv2-playlist-list" role="list" aria-label="Playlist preview items">
            {items.slice(0, 20).map((item) => (
              <div key={`${item.index}-${item.id}`} className="addv2-playlist-item" role="listitem">
                <span className="addv2-mono">#{item.index}</span>
                <span className="addv2-playlist-item-title" title={item.title}>
                  {item.title}
                </span>
                <span className="addv2-hint">
                  {item.available ? formatDurationHonest(item.duration_secs) : 'Unavailable'}
                </span>
              </div>
            ))}
          </div>
        )}
      </div>
    );
  }

  return null;
};
