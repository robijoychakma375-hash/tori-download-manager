# GATE 38.2 — HLS, DASH & LIVE-STREAM METADATA CONTRACT

## 1. HLS Manifest Inspection (`crates/tdm-core/src/v2/streaming.rs`)

Reuses `crates/tdm-core/src/hls/parser.rs` while enforcing Gate 38.2 parsing bounds, stable format identifiers, rendition discovery, and per-URI SSRF checks.

### Playlist Classification
- **Header Proof Required:** A `.m3u8` URL extension alone NEVER proves HLS (`STR-07`); content must begin with `#EXTM3U`.
- **`HlsPlaylistKind::Master`:** Parses `#EXT-X-STREAM-INF` variants, `#EXT-X-MEDIA:TYPE=AUDIO` rendition groups, and `#EXT-X-MEDIA:TYPE=SUBTITLES` rendition groups (`STR-01`).
  - Stable variant format IDs: `hls_{width}x{height}_bw{bandwidth}_{sha256_8}` (eliminates fragile index-only `hls_1` IDs).
  - Audio rendition format IDs: `hls_audio_{group}_{lang}_{name}` preserving `audio_language` and `audio_group_id`.
- **`HlsPlaylistKind::MediaVod`:** Presence of `#EXT-X-ENDLIST` or `#EXT-X-PLAYLIST-TYPE:VOD` -> `LiveStatus::Vod`, `ResumeCapability::SegmentCheckpoint`, computes `total_duration_secs` (`STR-02`).
- **`HlsPlaylistKind::MediaEvent`:** `#EXT-X-PLAYLIST-TYPE:EVENT` without `#EXT-X-ENDLIST` -> `LiveStatus::LiveNow`, `ResumeCapability::RestartOnly` (`STR-03`).
- **`HlsPlaylistKind::MediaLive`:** Sliding-window media playlist without `VOD`/`EVENT`/`#EXT-X-ENDLIST` -> `LiveStatus::LiveNow`, `ResumeCapability::NotSupported` (`STR-03`).
- **DRM Rejection:** `METHOD=SAMPLE-AES` / FairPlay / Widevine / PlayReady returns `ManifestInspectError::DrmProtected` (`STR-07`).

---

## 2. MPEG-DASH MPD Inspection (`crates/tdm-core/src/v2/streaming.rs` & `dash/parser.rs`)

Reuses `crates/tdm-core/src/dash/parser.rs` (including Gate 38.2's bug fix for self-closing `<AdaptationSet .../>` and `<Representation .../>` XML elements).

### Presentation & Representation Mapping
- **Upfront XXE / DTD Blocking:** Rejects any MPD containing `<!DOCTYPE` or `<!ENTITY` before XML parsing (`ManifestInspectError::XmlEntityAttackRejected`, `STR-07`).
- **Static vs Dynamic:** `MPD@type="static"` -> `DashPresentationKind::Static`, `LiveStatus::Vod`, `ResumeCapability::SegmentCheckpoint` (`STR-04`); `MPD@type="dynamic"` -> `DashPresentationKind::Dynamic`, `LiveStatus::LiveNow`, `ResumeCapability::NotSupported` (`STR-05`).
- **Full Track Mapping (`STR-06`):** Maps video AdaptationSets, audio AdaptationSets (with `lang` / `audio_language`), and text/subtitle AdaptationSets (`text/vtt`, `ttml`), preserving actual MPD `Representation@id` as `dash_rep_{id}` and marking video-only tracks `requires_mux = true` when paired audio exists.
- **Segmentation Detection:** Records `SegmentTemplate`, `SegmentList`, and `SegmentBase` modes and validates resolved `BaseURL`, `Initialization`, and `SegmentURL` targets.
- **DRM Detection:** Inspects `ContentProtection@schemeIdUri` for Widevine, PlayReady, FairPlay, and `mp4protection`, marking affected formats `available = false` rather than attempting bypass.

---

## 3. Manifest Parsing Boundaries (Phase 6)

| Boundary Constant | Value | Enforcement Location | Verified By |
|---|---:|---|---|
| `MAX_HLS_MANIFEST_BYTES` | `4,194,304` (4 MiB) | `v2/bounded_http.rs` | `STR-08` |
| `MAX_DASH_MANIFEST_BYTES` | `4,194,304` (4 MiB) | `v2/bounded_http.rs` | `STR-08` |
| `MAX_HLS_VARIANTS` | `128` | `v2/streaming.rs` | `STR-01` |
| `MAX_HLS_RENDITIONS` | `64` | `v2/streaming.rs` | `STR-01` |
| `MAX_HLS_SEGMENTS_INSPECT` | `50,000` | `v2/streaming.rs` | `STR-02` |
| `MAX_DASH_REPRESENTATIONS` | `128` | `v2/streaming.rs` | `STR-04` |
| `MAX_DASH_SEGMENTS_INSPECT` | `50,000` | `v2/streaming.rs` | `STR-04` |
| `MAX_MANIFEST_NESTED_DEPTH` | `2` | `v2/streaming.rs`, `v2/discovery.rs` | `STR-10` |
| Per-URI SSRF & scheme check | `http`/`https` + `UrlSecurityPolicy` | `validate_manifest_uri` | `STR-09` |

---

## 4. Live-Stream Classification & Resume Honesty (`LIVE-01..LIVE-06`)

Live status is NEVER inferred from a URL path like `/live/<id>` (`YT-04`); `classify_ytdlp_live_status` and manifest parsers determine status solely from verified metadata:

| `LiveStatus` | Extractor / Manifest Evidence | `can_download_directly` | `ResumeCapability` | Cache v3 TTL |
|---|---|---:|---|---:|
| `LiveNow` | `live_status="is_live"`, `is_live=true`, HLS Event/Live, DASH Dynamic | `true` (live capture only; no historical promise) | `NotSupported` (or `RestartOnly` for HLS Event) | `0 s` (never cached) |
| `Upcoming` | `live_status="is_upcoming"` | `false` (never auto-records) | `NotSupported` | `0 s` (never cached) |
| `Ended` | `live_status="was_live"` / `"post_live"` / `was_live=true` | `true` iff `recording_available == Some(true)` | `SegmentCheckpoint` if archived else `NotSupported` | `900 s` (if VOD) |
| `Vod` | `live_status="not_live"`, `is_live=false`, HLS VOD, DASH Static | `true` | `SegmentCheckpoint` / `ByteExactRange` | `180–900 s` |
| `Unknown` | Live fields absent | `true` (conservative) | `RestartOnly` (never `ByteExactRange`) | `900 s` |

---

## 5. Normalized Metadata Contract (`DiscoveryMetadata` & `NormalizedMediaFormat`)

All 19 Phase 5 metadata fields are represented with optional semantics (never fabricated; unknown sizes always use `ResourceSize::Unknown`, never `ResourceSize::Exact(0)`):
`title`, `media_id`, `source_url`, `canonical_url`, `source_platform`, `extractor_identity`, `creator_uploader`, `channel`, `thumbnail_url` (validated HTTP/HTTPS + policy-safe), `duration_secs`, `resource_kind`, `live_status`, `live_recording_available`, `playlist_context`, `playlist_item_count`, `formats`, `subtitles`, `audio_languages`, `estimated_size`, `extracted_at`, `extractor_version`.

`NormalizedMediaFormat` preserves exact extractor/manifest `format_id`s alongside `has_video`, `has_audio`, `width`, `height`, `resolution_label`, `fps`, `vcodec`, `acodec`, `bitrate_kbps`, `container`, `protocol`, `size: ResourceSize`, `audio_language`, `audio_group_id`, `available`, `unavailable_reason`, `tool_dependencies`, and `requires_mux` — preparing clean inputs for Gate 38.3 without prematurely performing format ranking.
