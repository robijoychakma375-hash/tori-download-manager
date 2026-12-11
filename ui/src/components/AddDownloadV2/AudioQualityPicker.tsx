import React, { useMemo } from 'react';
import type {
  CatalogFormatEntry,
  NormalizedFormatCatalog,
  ToolCapabilitiesSnapshot,
  ValidatedSelectionPlan,
} from '../../types/downloadV2';
import {
  formatAudioCodecLabel,
  formatResourceSizeLabel,
} from '../../types/downloadV2';
import type {
  AudioProfileChoice,
  AudioTabPreferences,
} from '../../state/downloadDiscovery';
import { AlertTriangleIcon } from './AddDownloadV2Icons';

export interface AudioQualityPickerProps {
  catalog: NormalizedFormatCatalog;
  tools: ToolCapabilitiesSnapshot | null;
  prefs: AudioTabPreferences;
  planned: ValidatedSelectionPlan | null;
  onChangePrefs: (patch: Partial<AudioTabPreferences>) => void;
}

function describeAudioEntry(entry: CatalogFormatEntry): string {
  const codec = formatAudioCodecLabel(entry.audio?.acodec_family);
  const br = entry.audio?.audio_bitrate_kbps ?? entry.total_bitrate_kbps;
  const ch =
    entry.audio?.channel_layout ||
    (entry.audio?.channels === 2
      ? 'Stereo'
      : entry.audio?.channels === 1
        ? 'Mono'
        : entry.audio?.channels
          ? `${entry.audio.channels} ch`
          : null);
  const lang = entry.audio?.language ? entry.audio.language.toUpperCase() : null;
  const flags = [
    entry.audio?.is_default ? 'Default' : null,
    entry.audio?.is_descriptive_commentary ? 'Commentary' : null,
  ].filter(Boolean);

  return [
    codec,
    br ? `${Math.round(br)} kbps` : null,
    ch,
    lang,
    entry.container.toUpperCase(),
    flags.length > 0 ? `(${flags.join(', ')})` : null,
  ]
    .filter(Boolean)
    .join(' · ');
}

export const AudioQualityPicker: React.FC<AudioQualityPickerProps> = ({
  catalog,
  tools,
  prefs,
  planned,
  onChangePrefs,
}) => {
  const audioEntries = useMemo(
    () => catalog.formats.filter((f) => f.media_kind === 'audio_only'),
    [catalog.formats]
  );

  const languageOptions = useMemo(() => {
    const map = new Map<string, { lang: string; isDefault: boolean; hasCommentary: boolean }>();
    for (const f of audioEntries) {
      const lang = f.audio?.language?.trim();
      if (!lang) continue;
      const existing = map.get(lang);
      map.set(lang, {
        lang,
        isDefault: Boolean(existing?.isDefault || f.audio?.is_default),
        hasCommentary: Boolean(existing?.hasCommentary || f.audio?.is_descriptive_commentary),
      });
    }
    for (const lang of catalog.audio_languages ?? []) {
      const clean = lang.trim();
      if (clean && !map.has(clean)) {
        map.set(clean, { lang: clean, isDefault: false, hasCommentary: false });
      }
    }
    return Array.from(map.values());
  }, [audioEntries, catalog.audio_languages]);

  const ffmpegTrusted =
    tools === null
      ? true
      : tools.ffmpeg_available &&
        ['managed_verified', 'bundled_verified', 'rollback_verified'].includes(tools.ffmpeg_trust);

  const hasEncoder = (enc: string): boolean => {
    if (!tools) return true;
    return ffmpegTrusted && tools.encoders.includes(enc);
  };

  const profiles: Array<{
    id: AudioProfileChoice;
    label: string;
    available: boolean;
    note: string;
  }> = [
    { id: 'original_audio', label: 'Original Audio', available: true, note: 'Stream copy' },
    { id: 'best_audio', label: 'Best Audio', available: true, note: 'Highest perceptual quality' },
    {
      id: 'mp3',
      label: 'MP3',
      available: hasEncoder('libmp3lame'),
      note: 'Converts via FFmpeg (libmp3lame)',
    },
    {
      id: 'm4a',
      label: 'M4A',
      available: ffmpegTrusted && (hasEncoder('aac') || tools === null),
      note: 'AAC stream copy or encode',
    },
    {
      id: 'opus',
      label: 'Opus',
      available: hasEncoder('libopus'),
      note: 'Opus stream copy or encode',
    },
    {
      id: 'flac',
      label: 'FLAC',
      available: hasEncoder('flac'),
      note: 'Lossless container via FFmpeg',
    },
  ];

  const needsBitrateControl =
    prefs.profileChoice === 'mp3' ||
    prefs.profileChoice === 'm4a' ||
    prefs.profileChoice === 'opus';

  const bitrateChoices =
    prefs.profileChoice === 'mp3'
      ? [128, 192, 256, 320]
      : prefs.profileChoice === 'opus'
        ? [96, 128, 160, 256]
        : [128, 192, 256];

  const audioPlan = planned?.audio_extraction ?? null;
  const showFlacLossyWarning =
    prefs.profileChoice === 'flac' &&
    (audioPlan ? audioPlan.source_was_lossy : true);

  return (
    <div className="addv2-section-card" data-testid="audio-quality-picker">
      <div className="addv2-label-row">
        <span className="addv2-label">Audio Output Profile</span>
        {audioPlan?.decision === 'TRANSCODE_REQUIRED' && (
          <span className="addv2-badge addv2-badge-warn">FFmpeg Conversion Required</span>
        )}
        {audioPlan?.decision === 'DIRECT_COPY' && (
          <span className="addv2-badge addv2-badge-ok">Zero Re-encoding</span>
        )}
      </div>

      <div className="addv2-profile-grid" role="group" aria-label="Audio output profile">
        {profiles.map((p) => (
          <button
            key={p.id}
            type="button"
            className="addv2-profile-btn"
            aria-pressed={prefs.profileChoice === p.id}
            disabled={!p.available}
            title={p.available ? p.note : `${p.label} requires verified FFmpeg encoder`}
            onClick={() => onChangePrefs({ profileChoice: p.id })}
          >
            <span>{p.label}</span>
          </button>
        ))}
      </div>

      {showFlacLossyWarning && (
        <div className="addv2-alert addv2-alert-warn" role="status" data-testid="flac-lossy-warning">
          <div className="addv2-alert-body">
            <AlertTriangleIcon className="addv2-alert-icon" />
            <div>
              FLAC output will not restore quality lost in the original lossy audio.
            </div>
          </div>
        </div>
      )}

      <div className="addv2-grid-2">
        <div className="addv2-field-group">
          <label htmlFor="aaudio-source-v2" className="addv2-label">
            Source Audio Track ({audioEntries.length} available)
          </label>
          <select
            id="aaudio-source-v2"
            className="addv2-select"
            value={prefs.sourceFormatKey}
            onChange={(e) => onChangePrefs({ sourceFormatKey: e.target.value })}
          >
            <option value="best_audio">Best Available Audio (Backend Ranked)</option>
            <option value="original_audio">Original Source Audio Track</option>
            {audioEntries.slice(0, 100).map((entry) => (
              <option
                key={entry.composite_key}
                value={`format:${entry.source_format_id}`}
                disabled={entry.availability.status !== 'available'}
              >
                {describeAudioEntry(entry)} — {formatResourceSizeLabel(entry.size)}
              </option>
            ))}
          </select>
        </div>

        {needsBitrateControl && (
          <div className="addv2-field-group">
            <label htmlFor="aaudio-bitrate-v2" className="addv2-label">
              Target Output Bitrate
            </label>
            <select
              id="aaudio-bitrate-v2"
              className="addv2-select"
              value={prefs.targetBitrateKbps}
              onChange={(e) =>
                onChangePrefs({ targetBitrateKbps: parseInt(e.target.value, 10) || 192 })
              }
            >
              {bitrateChoices.map((kbps) => (
                <option key={kbps} value={kbps}>
                  {kbps} kbps
                </option>
              ))}
            </select>
          </div>
        )}

        {languageOptions.length > 0 && (
          <div className="addv2-field-group">
            <label htmlFor="alang-v2" className="addv2-label">
              Audio Language
            </label>
            <select
              id="alang-v2"
              className="addv2-select"
              value={prefs.preferredLanguage ?? ''}
              onChange={(e) => onChangePrefs({ preferredLanguage: e.target.value || null })}
            >
              <option value="">Source default</option>
              {languageOptions.map((opt) => (
                <option key={opt.lang} value={opt.lang}>
                  {opt.lang}
                  {opt.isDefault ? ' (Default)' : ''}
                  {opt.hasCommentary ? ' · includes commentary' : ''}
                </option>
              ))}
            </select>
          </div>
        )}
      </div>

      {audioPlan && (
        <div className="addv2-hint" data-testid="audio-plan-summary">
          {audioPlan.explanation} · Estimated output:{' '}
          <strong>{formatResourceSizeLabel(audioPlan.estimated_output_size)}</strong>
        </div>
      )}
    </div>
  );
};
