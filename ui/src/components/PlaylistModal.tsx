import React, { useState, useEffect, useMemo, useRef } from 'react';
import { TitleBar } from './TitleBar';
import type { PlaylistMetadata } from '../types';
import { invoke } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';

interface PlaylistModalProps {
  initialUrl?: string;
  requestId?: string;
  supersededRequestIds?: string[];
  requestNonce?: number;
  defaultDir: string;
  onClose: () => void;
  onEnqueued?: (count: number) => void;
}

const DEMO_PLAYLIST: PlaylistMetadata = {
  id: 'PL6B3937A5D230E335',
  title: 'Official Blender Open Movies',
  webpage_url: 'https://www.youtube.com/playlist?list=PL6B3937A5D230E335',
  thumbnail_url: 'https://i.ytimg.com/vi/WhWc3b3KhnY/hqdefault.jpg',
  extractor: 'youtube:tab',
  channel: 'Blender Studio',
  item_count: 5,
  items: [
    {
      id: 'l5OZu-IrXpw',
      title: 'SINGULARITY - Painterly Space Adventure',
      url: 'https://www.youtube.com/watch?v=l5OZu-IrXpw',
      duration_seconds: 391,
      thumbnail_url: 'https://i.ytimg.com/vi/l5OZu-IrXpw/hqdefault.jpg',
      channel: 'Blender Studio',
      index: 1,
    },
    {
      id: 'u9lj-c29dxI',
      title: 'WING IT! - Blender Open Movie',
      url: 'https://www.youtube.com/watch?v=u9lj-c29dxI',
      duration_seconds: 238,
      thumbnail_url: 'https://i.ytimg.com/vi/u9lj-c29dxI/hqdefault.jpg',
      channel: 'Blender Studio',
      index: 2,
    },
    {
      id: 'aqz-KE-bpKQ',
      title: 'Big Buck Bunny 4K 60fps',
      url: 'https://www.youtube.com/watch?v=aqz-KE-bpKQ',
      duration_seconds: 596,
      thumbnail_url: 'https://i.ytimg.com/vi/aqz-KE-bpKQ/hqdefault.jpg',
      channel: 'Blender Foundation',
      index: 3,
    },
    {
      id: 'eRsGyueVLvQ',
      title: 'Sintel - Open-Source Animated Film',
      url: 'https://www.youtube.com/watch?v=eRsGyueVLvQ',
      duration_seconds: 888,
      thumbnail_url: 'https://i.ytimg.com/vi/eRsGyueVLvQ/hqdefault.jpg',
      channel: 'Blender Foundation',
      index: 4,
    },
    {
      id: 'R6MlUcmOul8',
      title: 'Tears of Steel - Sci-Fi VFX Short Film',
      url: 'https://www.youtube.com/watch?v=R6MlUcmOul8',
      duration_seconds: 734,
      thumbnail_url: 'https://i.ytimg.com/vi/R6MlUcmOul8/hqdefault.jpg',
      channel: 'Blender Foundation',
      index: 5,
    },
  ],
};

function formatDuration(sec: number | null): string {
  if (sec == null || isNaN(sec) || sec <= 0) return '--:--';
  const m = Math.floor(sec / 60);
  const s = Math.floor(sec % 60);
  return `${m}:${s < 10 ? '0' : ''}${s}`;
}

export const PlaylistModal: React.FC<PlaylistModalProps> = ({
  initialUrl = '',
  requestId,
  supersededRequestIds,
  requestNonce,
  defaultDir,
  onClose,
  onEnqueued,
}) => {
  const [urlInput, setUrlInput] = useState(initialUrl);
  const [playlist, setPlaylist] = useState<PlaylistMetadata | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [selectedIds, setSelectedIds] = useState<Set<string>>(new Set());
  const [searchFilter, setSearchFilter] = useState('');
  const [formatId, setFormatId] = useState('best');
  const [saveDirOverride, setSaveDirOverride] = useState<string | null>(null);
  const [fetchedDefaultDir, setFetchedDefaultDir] = useState('');
  const saveDir = saveDirOverride ?? (defaultDir || fetchedDefaultDir);

  useEffect(() => {
    if (saveDirOverride !== null || defaultDir?.trim()) return;
    let active = true;
    invoke<string>('get_default_download_dir')
      .then((dir) => {
        if (active && dir?.trim()) {
          setFetchedDefaultDir(dir.trim());
        }
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [defaultDir, saveDirOverride]);
  const [submitting, setSubmitting] = useState(false);
  const resolveTokenRef = useRef(0);

  // Acknowledge backend playlist handoff requests only once the dialog component is mounted
  useEffect(() => {
    const ids = [requestId, ...(supersededRequestIds || [])].filter(
      (id): id is string => typeof id === 'string' && id.trim().length > 0
    );
    if (ids.length === 0) return;
    for (const id of ids) {
      invoke('acknowledge_playlist_modal', { requestId: id }).catch((err) => {
        console.error('Failed to acknowledge playlist modal mount:', err);
      });
    }
  }, [requestId, supersededRequestIds]);

  // Check URL query parameters for demo mode or resolve target URL cleanly on new requests
  useEffect(() => {
    try {
      const sp = new URLSearchParams(window.location.search);
      if (sp.get('demo') === '1' && (sp.get('modal') === 'playlist' || !initialUrl)) {
        setPlaylist(DEMO_PLAYLIST);
        setSelectedIds(new Set(DEMO_PLAYLIST.items.map((i) => i.id)));
        return;
      }
    } catch {}

    setUrlInput(initialUrl);
    setPlaylist(null);
    setSelectedIds(new Set());
    setSearchFilter('');
    setSubmitting(false);
    setError(null);

    if (initialUrl.trim()) {
      handleResolve(initialUrl.trim());
    }
  }, [initialUrl, requestNonce]);

  const handleResolve = async (targetUrl: string) => {
    if (!targetUrl.trim()) return;
    const token = ++resolveTokenRef.current;
    setLoading(true);
    setError(null);
    try {
      const res = await invoke<PlaylistMetadata>('resolve_playlist', {
        url: targetUrl.trim(),
        limit: 100,
      });
      if (token !== resolveTokenRef.current) return;
      setPlaylist(res);
      // Select only available, non-deleted items by default
      const availableIds = res.items
        .filter(
          (i) =>
            i.is_available !== false &&
            !i.title.includes('[Private') &&
            !i.title.includes('[Deleted') &&
            !i.title.includes('[Unavailable')
        )
        .map((i) => i.id);
      setSelectedIds(new Set(availableIds));
    } catch (err: unknown) {
      if (token !== resolveTokenRef.current) return;
      console.error('Failed to resolve playlist:', err);
      setError(String(err));
    } finally {
      if (token === resolveTokenRef.current) {
        setLoading(false);
      }
    }
  };

  const availableItems = useMemo(() => {
    if (!playlist) return [];
    return playlist.items.filter(
      (i) =>
        i.is_available !== false &&
        !i.title.includes('[Private') &&
        !i.title.includes('[Deleted') &&
        !i.title.includes('[Unavailable')
    );
  }, [playlist]);

  const toggleSelectAll = () => {
    if (!playlist) return;
    if (selectedIds.size === availableItems.length) {
      setSelectedIds(new Set());
    } else {
      setSelectedIds(new Set(availableItems.map((i) => i.id)));
    }
  };

  const toggleItem = (id: string, isUnavailable: boolean) => {
    if (isUnavailable) return;
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) {
        next.delete(id);
      } else {
        next.add(id);
      }
      return next;
    });
  };

  const filteredItems = useMemo(() => {
    if (!playlist) return [];
    const q = searchFilter.trim().toLowerCase();
    if (!q) return playlist.items;
    return playlist.items.filter((item) =>
      item.title.toLowerCase().includes(q)
    );
  }, [playlist, searchFilter]);

  const handleEnqueue = async () => {
    if (!playlist || selectedIds.size === 0) return;
    setSubmitting(true);
    setError(null);
    try {
      const selectedItems = playlist.items
        .filter((item) => selectedIds.has(item.id))
        .map((item) => ({
          url: item.url,
          title: item.title,
          thumbnail_url: item.thumbnail_url,
        }));

      const createdIds = await invoke<string[]>('enqueue_playlist_items', {
        items: selectedItems,
        destination: saveDir || null,
        formatId: formatId || 'best',
      });

      if (onEnqueued) {
        onEnqueued(createdIds.length);
      }
      onClose();
    } catch (err: unknown) {
      console.error('Failed to enqueue playlist items:', err);
      setError(String(err));
      setSubmitting(false);
    }
  };

  return (
    <>
      <div className="dim on" onClick={onClose} aria-hidden="true" />
      <div
        className="pop on"
        id="playlist-modal"
        role="dialog"
        aria-modal="true"
        style={{
          width: 'min(660px, calc(100vw - 32px))',
          maxHeight: 'min(620px, calc(100vh - 32px))',
          display: 'flex',
          flexDirection: 'column',
          zIndex: 60,
        }}
      >
        <TitleBar title="Download Playlist" onClose={onClose} isModal />

        <div style={{ padding: '16px 20px', flex: 1, overflowY: 'auto' }}>
          {error && (
            <div
              className="bad"
              role="alert"
              style={{
                marginBottom: 12,
                padding: '8px 12px',
                borderRadius: 6,
                background: 'var(--bad-bg)',
                border: '1px solid var(--bad-border)',
                color: 'var(--bad)',
                fontSize: 12,
              }}
            >
              {error}
            </div>
          )}

          {/* URL Input Bar if no playlist resolved yet */}
          {!playlist && (
            <div style={{ marginBottom: 16 }}>
              <div style={{ fontSize: 13, color: 'var(--txt)', marginBottom: 6 }}>
                Enter Playlist Address:
              </div>
              <div style={{ display: 'flex', gap: 8 }}>
                <input
                  className="in"
                  style={{ flex: 1 }}
                  placeholder="https://www.youtube.com/playlist?list=..."
                  value={urlInput}
                  onChange={(e) => setUrlInput(e.target.value)}
                  onKeyDown={(e) => e.key === 'Enter' && handleResolve(urlInput)}
                  autoFocus
                />
                <button
                  type="button"
                  className="btn def"
                  onClick={() => handleResolve(urlInput)}
                  disabled={loading || !urlInput.trim()}
                >
                  {loading ? 'Resolving...' : 'Fetch Playlist'}
                </button>
              </div>
            </div>
          )}

          {loading && (
            <div
              role="status"
              style={{
                display: 'flex',
                flexDirection: 'column',
                alignItems: 'center',
                justifyContent: 'center',
                padding: '32px 0',
                gap: 10,
                color: 'var(--mut)',
                fontSize: 13,
              }}
            >
              <progress style={{ width: 220, height: 6, accentColor: 'var(--a3)' }} aria-label="Fetching playlist" />
              <div>Fetching playlist information and video entries...</div>
            </div>
          )}

          {/* Playlist Metadata Header */}
          {playlist && (
            <>
              <div
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  gap: 14,
                  padding: '10px 14px',
                  background: 'var(--panel)',
                  border: '1px solid var(--pline)',
                  borderRadius: 8,
                  marginBottom: 14,
                }}
              >
                {playlist.thumbnail_url ? (
                  <img
                    src={playlist.thumbnail_url}
                    alt={playlist.title}
                    style={{
                      width: 52,
                      height: 38,
                      borderRadius: 4,
                      objectFit: 'cover',
                      flexShrink: 0,
                    }}
                  />
                ) : (
                  <div
                    aria-hidden="true"
                    style={{
                      width: 52,
                      height: 38,
                      borderRadius: 4,
                      background: 'var(--surface-sub)',
                      border: '1px solid var(--pline)',
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'center',
                      color: 'var(--blue)',
                      flexShrink: 0,
                    }}
                  >
                    <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
                      <path d="M4 6h12M4 12h12M4 18h8M17 14l4 3-4 3z" />
                    </svg>
                  </div>
                )}
                <div style={{ flex: 1, minWidth: 0 }}>
                  <div
                    style={{
                      fontSize: 14,
                      fontWeight: 600,
                      color: 'var(--txt)',
                      overflow: 'hidden',
                      textOverflow: 'ellipsis',
                      whiteSpace: 'nowrap',
                    }}
                    title={playlist.title}
                  >
                    {playlist.title}
                  </div>
                  <div
                    style={{
                      fontSize: 12,
                      color: 'var(--mut)',
                      marginTop: 2,
                    }}
                  >
                    {playlist.channel ? `${playlist.channel} • ` : ''}
                    {playlist.items.length} {playlist.items.length === 1 ? 'video' : 'videos'}
                  </div>
                </div>
              </div>

              {/* Action Toolbar */}
              <div
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  gap: 10,
                  marginBottom: 10,
                  flexWrap: 'wrap',
                }}
              >
                <input
                  className="in"
                  style={{ flex: 1, minWidth: 140, height: 30, fontSize: 12 }}
                  placeholder="Filter videos..."
                  value={searchFilter}
                  onChange={(e) => setSearchFilter(e.target.value)}
                />

                <button
                  type="button"
                  className="btn"
                  style={{ height: 30, fontSize: 12, padding: '0 10px' }}
                  onClick={toggleSelectAll}
                >
                  {selectedIds.size === playlist.items.length ? 'Deselect All' : 'Select All'}
                </button>

                <div
                  style={{
                    fontSize: 12,
                    color: 'var(--mut)',
                    whiteSpace: 'nowrap',
                  }}
                >
                  Selected: <b style={{ color: 'var(--blue)' }}>{selectedIds.size}</b> / {playlist.items.length}
                </div>

                <select
                  className="in"
                  style={{ height: 30, fontSize: 12, padding: '0 8px' }}
                  value={formatId}
                  onChange={(e) => setFormatId(e.target.value)}
                >
                  <optgroup label="Video Downloads">
                    <option value="best">Best Quality Video (MP4 / MKV)</option>
                    <option value="1080p">1080p Full HD Video</option>
                    <option value="720p">720p HD Video</option>
                    <option value="480p">480p Standard Video</option>
                  </optgroup>
                  <optgroup label="Audio-Only Downloads">
                    <option value="audio_only">Audio Only (Best Quality)</option>
                    <option value="audio_mp3">Audio Only (MP3)</option>
                    <option value="audio_m4a">Audio Only (M4A)</option>
                  </optgroup>
                </select>
              </div>

              {/* Scrollable Video List */}
              <div
                style={{
                  maxHeight: 240,
                  overflowY: 'auto',
                  border: '1px solid var(--pline)',
                  borderRadius: 6,
                  background: 'var(--field)',
                  marginBottom: 14,
                }}
              >
                {filteredItems.length === 0 ? (
                  <div
                    style={{
                      padding: 20,
                      textAlign: 'center',
                      color: 'var(--mut)',
                      fontSize: 12,
                    }}
                  >
                    No videos match your filter.
                  </div>
                ) : (
                  filteredItems.map((item) => {
                    const isUnavailable =
                      item.is_available === false ||
                      item.title.includes('[Private') ||
                      item.title.includes('[Deleted') ||
                      item.title.includes('[Unavailable') ||
                      !item.url;
                    const isSelected = !isUnavailable && selectedIds.has(item.id);
                    return (
                      <div
                        key={item.id}
                        onClick={() => toggleItem(item.id, isUnavailable)}
                        style={{
                          display: 'flex',
                          alignItems: 'center',
                          gap: 10,
                          padding: '6px 12px',
                          borderBottom: '1px solid var(--pline)',
                          background: isSelected
                            ? 'rgb(var(--ar) / 0.14)'
                            : isUnavailable
                            ? 'var(--bad-bg)'
                            : 'transparent',
                          cursor: isUnavailable ? 'not-allowed' : 'pointer',
                          opacity: isUnavailable ? 0.6 : 1,
                          userSelect: 'none',
                        }}
                      >
                        <input
                          type="checkbox"
                          checked={isSelected}
                          disabled={isUnavailable}
                          onChange={() => {}} // handled by parent div
                          style={{ cursor: isUnavailable ? 'not-allowed' : 'pointer', accentColor: 'var(--accent)' }}
                        />

                        <span
                          style={{
                            fontSize: 11,
                            color: 'var(--mut)',
                            width: 24,
                            textAlign: 'right',
                          }}
                        >
                          #{item.index}
                        </span>

                        {item.thumbnail_url ? (
                          <img
                            src={item.thumbnail_url}
                            alt=""
                            style={{
                              width: 36,
                              height: 22,
                              borderRadius: 3,
                              objectFit: 'cover',
                              flexShrink: 0,
                            }}
                          />
                        ) : (
                          <div
                            style={{
                              width: 36,
                              height: 22,
                              borderRadius: 3,
                              background: 'var(--surface-sub)',
                              flexShrink: 0,
                            }}
                          />
                        )}

                        <span
                          style={{
                            flex: 1,
                            fontSize: 12,
                            color: isUnavailable
                              ? 'var(--bad)'
                              : 'var(--txt)',
                            overflow: 'hidden',
                            textOverflow: 'ellipsis',
                            whiteSpace: 'nowrap',
                          }}
                          title={item.title}
                        >
                          {item.title}
                          {isUnavailable && (
                            <span
                              style={{
                                marginLeft: 8,
                                fontSize: 10,
                                padding: '1px 5px',
                                borderRadius: 4,
                                background: 'var(--bad-bg)',
                                color: 'var(--bad)',
                                fontWeight: 600,
                              }}
                            >
                              Unavailable
                            </span>
                          )}
                        </span>

                        <span
                          style={{
                            fontSize: 11,
                            color: 'var(--mut)',
                            fontFamily: 'monospace',
                            flexShrink: 0,
                          }}
                        >
                          {formatDuration(item.duration_seconds)}
                        </span>
                      </div>
                    );
                  })
                )}
              </div>

              {/* Destination folder */}
              <div
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  gap: 8,
                  marginBottom: 16,
                  fontSize: 12,
                }}
              >
                <span style={{ color: 'var(--mut)', width: 60 }}>Save to:</span>
                <input
                  className="in"
                  style={{ flex: 1, height: 28, fontSize: 12 }}
                  value={saveDir}
                  onChange={(e) => setSaveDirOverride(e.target.value)}
                />
                <button
                  type="button"
                  className="btn"
                  style={{ minWidth: 0, height: 28, padding: '0 10px', fontSize: 12 }}
                  onClick={async () => {
                    try {
                      const selected = await open({
                        directory: true,
                        multiple: false,
                        defaultPath: saveDir && saveDir.trim() !== '' ? saveDir : undefined,
                      });
                      if (selected && typeof selected === 'string') {
                        setSaveDirOverride(selected);
                      }
                    } catch (err) {
                      console.error('Failed to select directory via native dialog:', err);
                    }
                  }}
                >
                  Choose…
                </button>
              </div>
            </>
          )}
        </div>

        {/* Modal Footer */}
        <div
          style={{
            padding: '12px 20px',
            background: 'var(--tb1)',
            borderTop: '1px solid var(--pline)',
            display: 'flex',
            justifyContent: 'flex-end',
            gap: 10,
          }}
        >
          <button className="btn" onClick={onClose} disabled={submitting}>
            Cancel
          </button>
          {playlist && (
            <button
              className="btn def"
              onClick={handleEnqueue}
              disabled={submitting || selectedIds.size === 0}
            >
              {submitting
                ? 'Queueing...'
                : `Download Selected (${selectedIds.size})`}
            </button>
          )}
        </div>
      </div>
    </>
  );
};
