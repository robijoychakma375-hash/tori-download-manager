import React, { useMemo } from 'react';
import type {
  CatalogFormatEntry,
  ExactSelectionUnavailable,
  NormalizedFormatCatalog,
  ValidatedSelectionPlan,
} from '../../types/downloadV2';
import {
  formatResourceSizeLabel,
  formatVideoCodecLabel,
} from '../../types/downloadV2';
import type { VideoTabPreferences } from '../../state/downloadDiscovery';
import { AlertTriangleIcon } from './AddDownloadV2Icons';

export interface VideoQualityPickerProps {
  catalog: NormalizedFormatCatalog;
  prefs: VideoTabPreferences;
  preferredLanguage: string | null;
  planned: ValidatedSelectionPlan | null;
  unavailable: ExactSelectionUnavailable | null;
  onChangePrefs: (patch: Partial<VideoTabPreferences>) => void;
  onChangeLanguage: (lang: string | null) => void;
}

const MAX_RENDERED_VIDEO_ROWS = 120;

function formatVideoEntryLabel(entry: CatalogFormatEntry): string {
  const res =
    entry.video?.display_resolution ||
    (entry.video?.height ? `${entry.video.height}p` : 'Video');
  const fps = entry.video?.fps ? `${Math.round(entry.video.fps)} FPS` : null;
  const codec = formatVideoCodecLabel(entry.video?.vcodec_family);
  const parts = [res, fps, codec, entry.container.toUpperCase()].filter(Boolean);
  return parts.join(' · ');
}

function formatAudioTrackBadge(entry: CatalogFormatEntry): { text: string; tone: string } {
  if (entry.availability.status !== 'available') {
    if (entry.availability.status === 'requires_tool') {
      return { text: 'Requires tool', tone: 'addv2-badge-warn' };
    }
    return { text: 'Unavailable', tone: 'addv2-badge-bad' };
  }
  if (entry.media_kind === 'progressive_video_audio') {
    return { text: 'Video + Audio', tone: 'addv2-badge-ok' };
  }
  return { text: 'Video only (muxes audio via FFmpeg)', tone: '' };
}

export const VideoQualityPicker: React.FC<VideoQualityPickerProps> = ({
  catalog,
  prefs,
  preferredLanguage,
  planned,
  unavailable,
  onChangePrefs,
  onChangeLanguage,
}) => {
  const videoEntries = useMemo(
    () =>
      catalog.formats.filter(
        (f) => f.media_kind === 'progressive_video_audio' || f.media_kind === 'video_only'
      ),
    [catalog.formats]
  );

  const audioLanguages = useMemo(() => {
    const langs = new Set<string>();
    for (const lang of catalog.audio_languages ?? []) {
      if (lang.trim()) langs.add(lang.trim());
    }
    for (const f of catalog.formats) {
      if (f.audio?.language?.trim()) langs.add(f.audio.language.trim());
    }
    return Array.from(langs);
  }, [catalog.audio_languages, catalog.formats]);

  const visibleVideos = videoEntries.slice(0, MAX_RENDERED_VIDEO_ROWS);
  const hiddenCount = Math.max(0, videoEntries.length - visibleVideos.length);

  const recommendedSummary =
    planned && prefs.selectionKey === 'best_quality'
      ? planned.stream_pair?.video_quality_summary ||
        planned.explanation.policy_summary
      : 'Backend deterministic ranking (no frontend re-ranking)';

  return (
    <div className="addv2-section-card" data-testid="video-quality-picker">
      <div className="addv2-label-row">
        <span className="addv2-label">Video Quality ({videoEntries.length} available)</span>
        {planned?.stream_pair?.requires_mux && (
          <span className="addv2-badge addv2-badge-warn">FFmpeg Mux Required</span>
        )}
      </div>

      {unavailable && (
        <div className="addv2-alert addv2-alert-warn" role="alert" data-testid="strict-reselect-banner">
          <div className="addv2-alert-body">
            <AlertTriangleIcon className="addv2-alert-icon" />
            <div>
              <strong>Requested quality unavailable ({unavailable.requested}).</strong>{' '}
              {unavailable.reason} Please select one of the actual available formats below.
            </div>
          </div>
        </div>
      )}

      {videoEntries.length === 0 ? (
        <div className="addv2-hint">
          No video streams were reported by the backend for this resource. Try the Audio Only tab.
        </div>
      ) : (
        <div className="addv2-quality-list" role="group" aria-label="Available video qualities">
          <button
            type="button"
            className="addv2-quality-option"
            aria-pressed={prefs.selectionKey === 'best_quality'}
            onClick={() => onChangePrefs({ selectionKey: 'best_quality' })}
          >
            <span className="addv2-quality-main">
              <strong>Best Quality (Recommended)</strong>
              <span className="addv2-badge addv2-badge-accent">Auto</span>
            </span>
            <span className="addv2-quality-right">{recommendedSummary}</span>
          </button>

          <button
            type="button"
            className="addv2-quality-option"
            aria-pressed={prefs.selectionKey === 'best_compatible'}
            onClick={() => onChangePrefs({ selectionKey: 'best_compatible' })}
          >
            <span className="addv2-quality-main">
              <strong>Best Compatible (MP4)</strong>
              <span className="addv2-badge">Auto</span>
            </span>
            <span className="addv2-quality-right">Prioritizes H.264/HEVC stream copy</span>
          </button>

          {visibleVideos.map((entry) => {
            const key = `format:${entry.source_format_id}`;
            const isSelected = prefs.selectionKey === key;
            const isDisabled = entry.availability.status !== 'available' || entry.drm_protected;
            const trackBadge = formatAudioTrackBadge(entry);
            const bitrate =
              entry.video?.video_bitrate_kbps ?? entry.total_bitrate_kbps ?? null;

            return (
              <button
                key={entry.composite_key}
                type="button"
                className="addv2-quality-option"
                aria-pressed={isSelected}
                disabled={isDisabled}
                onClick={() => onChangePrefs({ selectionKey: key })}
                data-format-id={entry.source_format_id}
              >
                <span className="addv2-quality-main">
                  <strong>{formatVideoEntryLabel(entry)}</strong>
                  <span className={`addv2-badge ${trackBadge.tone}`}>{trackBadge.text}</span>
                  {entry.video?.dynamic_range && entry.video.dynamic_range !== 'sdr' && (
                    <span className="addv2-badge addv2-badge-accent">
                      {entry.video.dynamic_range.toUpperCase()}
                    </span>
                  )}
                </span>
                <span className="addv2-quality-right">
                  {bitrate ? <span>{Math.round(bitrate)} kbps</span> : null}
                  <span>{formatResourceSizeLabel(entry.size)}</span>
                </span>
              </button>
            );
          })}

          {hiddenCount > 0 && (
            <div className="addv2-hint">
              Showing top {visibleVideos.length} of {videoEntries.length} backend-ranked streams to
              keep the dialog responsive.
            </div>
          )}
        </div>
      )}

      <div className="addv2-grid-2">
        {audioLanguages.length > 1 && (
          <div className="addv2-field-group">
            <label htmlFor="avideo-lang-v2" className="addv2-label">
              Paired Audio Language
            </label>
            <select
              id="avideo-lang-v2"
              className="addv2-select"
              value={preferredLanguage ?? ''}
              onChange={(e) => onChangeLanguage(e.target.value || null)}
            >
              <option value="">Source default</option>
              {audioLanguages.map((lang) => (
                <option key={lang} value={lang}>
                  {lang}
                </option>
              ))}
            </select>
          </div>
        )}

        <div className="addv2-field-group">
          <label className="cb" style={{ marginTop: audioLanguages.length > 1 ? 18 : 2, fontSize: 12 }}>
            <input
              type="checkbox"
              checked={prefs.videoOnly}
              onChange={(e) => onChangePrefs({ videoOnly: e.target.checked })}
            />
            <span>Video stream only (do not mux audio)</span>
          </label>
        </div>
      </div>

      {planned?.stream_pair && (
        <div className="addv2-hint" data-testid="stream-pair-summary">
          <strong>Selected Pair:</strong> {planned.stream_pair.video_quality_summary}
          {planned.stream_pair.audio_quality_summary
            ? ` + ${planned.stream_pair.audio_quality_summary}`
            : prefs.videoOnly
              ? ' (video only)'
              : ''}
          {planned.stream_pair.requires_mux ? ' · Final size may differ due to mux overhead.' : ''}
        </div>
      )}
    </div>
  );
};
