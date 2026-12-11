# TORI Download Manager — Gate 38.0 Media Discovery & Normalized Format Model
## Resource Classification · YouTube Single/Playlist/Mix/Live Rules · `NormalizedFormatCatalog` · Deterministic Format Selection Policy

- **Gate:** Gate 38.0 (`READ-ONLY AUDIT + DESIGN ONLY`)
- **Core Rule:** Never fabricate resolution, bitrate, file size, or lossless quality; never claim DRM bypass; never silently alter an explicit user format selection.

---

## 1. Resource Classification Taxonomy (`MediaDiscoveryCoordinator`)

Every discovered URL is classified deterministically into one of `8` explicit `ResourceKind` variants before rendering UI options:

| `ResourceKind` | Detection Signals | Allowed User Actions | Prohibited / Honest Disclosure |
| :--- | :--- | :--- | :--- |
| **`SingleVideo`** | Platform video URL (YouTube `watch?v=`, `/shorts/`, `youtu.be/`, Vimeo, TikTok, etc.) with `is_live == false` and non-playlist intent | Video tab (muxed/progressive + video-only paired w/ audio) + Audio tab + Subtitles/Metadata | Never imply audio exists if user picks a raw video-only stream without pairing |
| **`AudioResource`** | Direct audio file (`.mp3`, `.m4a`, `.opus`, `.flac`, `.wav`) or audio-only platform track (`music.youtube.com`, SoundCloud) | Audio tab primary (direct/original stream + optional transcode) | Never claim transcoding lossy -> FLAC increases fidelity |
| **`StandardPlaylist`** | Parsed query `list=` starting with `PL`, `OLAK`, `UU`, `FL` or `/playlist` path (validated via proper `url::Url` query parsing, not substring match!) | Dual banner when video+list present: **`Download This Video`** (actually wired!) OR **`Open Playlist Picker`** (shows known item count & bounded batch limit `<= 200`, estimated size only if known) | Never auto-enqueue an entire playlist without explicit user selection |
| **`DynamicMixRadio`** | Parsed query `list=` starting with `RD`, `RDAMVM`, `RDMM`, `UL`, or `start_radio=1` | Compact warning banner explaining YouTube Mix/Radio is dynamic/infinite; primary action **`Download Current Video`** (preserves raw `source_url` for provenance, uses cleaned `canonical_media_url` with `list`/`start_radio`/`index` stripped ONLY when extraction succeeds, or passes `--no-playlist` with original URL if params required) | **PROHIBITED:** Never open Playlist Picker or expand a Mix/Radio into an unbounded batch |
| **`LiveStream`** | yt-dlp JSON `is_live == true` or `live_status in ["is_live", "is_upcoming", "post_live"]`, or `rtsp://`/`rtmp://`/`srt://` or HLS without `#EXT-X-ENDLIST` | Explicitly labeled **`Live Stream (Capture)`** vs **`Upcoming (Not Started)`**; shows non-resumable live capture warning and `Start Recording` / `Stop Recording` semantics | Never present an active live stream as a byte-resumable VOD with fake total size/ETA |
| **`DirectFile`** | HTTP(S) `200`/`206` binary (`application/*`, archives, installers, `.mkv`/`.mp4` direct files) verified via HEAD + `Range: bytes=0-0` | Direct File mode: probed filename, exact size (or `"Unknown size"`), resumability badge, connections control (`1..=32`), schedule/queue | Never invoke yt-dlp unnecessarily on verified direct binary downloads |
| **`AdaptiveManifest`** | Direct `.m3u8` (HLS) or `.mpd` (DASH) manifest probed directly (or captured by Companion `v1.0.11`) | Enumerates actual parsed manifest variants with stable deterministic IDs (`hls_bw<bandwidth>_<w>x<h>_<hash8>`, `dash_rep_<rep_id>`) routed directly to native HLS/DASH variant selector (NEVER overwritten to `bestvideo+bestaudio/best`!) | Never silently drop variant selection |
| **`UnsupportedOrDrm`** | DRM flags (`drm == true`, Widevine/PlayReady/FairPlay `#EXT-X-KEY:METHOD=SAMPLE-AES`, encrypted MPD `ContentProtection`), private/login-required (`WL`/`LL`), paywall, geo-blocked, or disallowed scheme (`file://`, `blob:`, `data:`) | Clear categorized error (`drm_protected`, `login_required`, `geo_restricted`, `private_playlist`, `unsupported_scheme`) with actionable guidance (e.g., open in browser) | **PROHIBITED:** Zero DRM circumvention, zero paywall bypass, zero cookie/token logging |

---

## 2. `NormalizedFormatCatalog` Shared Contract (Rust <-> TypeScript)

Extends `crates/tdm-core/src/resolver/models.rs::ResolvedMediaFormat` **additively** so Companion `v1.0.11` continues parsing existing fields without breaking:

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NormalizedFormat {
    // --- Stable identity (NEVER array index!) ---
    pub format_id: String,               // e.g. "313", "251", "dash_rep_137", "direct_http"
    pub source_type: SourceType,         // YtDlp | DirectHttp | HlsVariant | DashRepresentation
    pub availability: FormatAvailability,// Available | RequiresTool(ToolId) | Unavailable(String)

    // --- Stream capabilities ---
    pub has_video: bool,
    pub has_audio: bool,
    pub is_video_only: bool,
    pub is_audio_only: bool,

    // --- Video attributes (None for audio-only / direct files) ---
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub resolution_label: String,        // e.g. "2160p 4K", "1080p60", "Audio Only"
    pub fps: Option<f32>,
    pub vcodec: Option<String>,          // Normalized family: "av01", "vp9", "avc1", "hevc"
    pub dynamic_range: Option<String>,   // "SDR" | "HDR10" | "HLG" | "DV" (only if source reports it)

    // --- Audio attributes ---
    pub acodec: Option<String>,          // "opus", "aac", "mp3", "flac", "ac3"
    pub audio_language: Option<String>,  // BCP-47 e.g. "en", "bn", "ja" (only if reported)
    pub audio_language_label: Option<String>,
    pub audio_channels: Option<u8>,      // 2 (stereo), 6 (5.1)
    pub audio_bitrate_kbps: Option<u32>,
    pub is_default_audio: bool,

    // --- Container, protocol & honest sizing ---
    pub container: String,               // "mp4", "webm", "mkv", "m4a", "opus", "mp3", "flac"
    pub protocol: String,                // "https", "m3u8_native", "http_dash_segments"
    pub estimated_bytes: Option<u64>,    // None => UI MUST show "Unknown size"
    pub size_accuracy: SizeAccuracy,     // Exact | Estimated | Unknown
    pub duration_seconds: Option<f64>,

    // --- Processing, resume & tool transparency ---
    pub requires_mux: bool,              // True if video-only requires pairing + FFmpeg merge
    pub paired_audio_format_id: Option<String>,
    pub requires_transcode: bool,        // True ONLY for explicit format conversion (e.g. MP3/FLAC)
    pub transcode_lossy_warning: Option<String>, // Mandatory when converting lossy -> FLAC!
    pub resume_capability: ResumeCapability, // ByteExact | SegmentCheckpoint | RestartOnly
    pub tool_dependencies: Vec<ToolId>,  // e.g. [YtDlp, Ffmpeg, Ffprobe]
}
```

### Honest Sizing & Audio-Encoding Rules
1. **Exact vs. Estimated vs. Unknown Size:**
   - `Exact`: `Content-Length` or `filesize` reported directly by source (sum of exact video + exact paired audio when muxing).
   - `Estimated`: `filesize_approx` or `(tbr_kbps * 1000 / 8) * duration_seconds` labeled explicitly as `~142 MB (est.)`.
   - `Unknown`: When neither exists -> `estimated_bytes = None`, UI displays **`"Unknown size"`** (never `"0 B"` or fabricated numbers!).
2. **Audio Tab Output Profiles:**
   - **`Best Audio` / `Original Audio`:** Stream-copy (`-c:a copy`) in native container (`.opus`/`.webm` or `.m4a`) with **zero transcoding** (`requires_transcode = false`).
   - **`M4A (AAC)` / `Opus`:** Stream-copy if source codec already matches (`aac` -> `.m4a`, `opus` -> `.opus`), otherwise explicit FFmpeg encode (`requires_transcode = true`, labeled `"Converts via FFmpeg"`).
   - **`MP3`:** Fixes `v1.0.9`'s broken `audio_mp3` (`resolver/downloader.rs:409`) by routing to FFmpeg `libmp3lame` (`-b:a 192k` or `320k` / `-q:a 0` VBR) with `.mp3` output container (`requires_transcode = true`).
   - **`FLAC`:** Offered ONLY as explicit lossless output encoding with mandatory transparent subtitle: **`"Lossless container encoding via FFmpeg (does not enhance lossy source fidelity)"`** (`transcode_lossy_warning` set whenever source `acodec` is lossy!).

---

## 3. Deterministic Format-Selection Policy (Section 8)

Selection runs in `DownloadTaskPlanner::resolve_selection()` using this strict 8-factor priority order:

1. **Explicit User Selection First:** If user picked a specific `format_id` (e.g. `1080p60 VP9` or `MP3 320 kbps`), bind strictly to that `format_id`. **Never silently substitute another quality** if it expires or becomes unavailable!
2. **Actual Source Availability:** Filter out formats marked `Unavailable` or whose `tool_dependencies` are missing (if FFmpeg is absent, mark mux/transcode formats clearly as `"Requires FFmpeg"` and fall back in Automatic Best Quality ONLY to single-stream progressive formats while notifying the user).
3. **Audio Language Preference:** When pairing audio for a video-only stream or selecting Best Audio, prefer: (a) user-selected audio language -> (b) source `is_default_audio == true` -> (c) original track -> (d) highest audio bitrate.
4. **Muxing & Container Compatibility (Prefer Stream Copy):**
   - `avc1` + `aac` -> `.mp4` (stream copy, widest Windows player compatibility).
   - `av01` / `vp9` + `opus` -> `.mkv` or `.webm` (stream copy, zero re-encoding!); if user explicitly prefers `.mp4`, verify `av01`+`opus`/`aac` MP4 mux compatibility before choosing stream copy vs explicit transcode warning.
5. **Required Conversion Transparency:** Surface `requires_mux` (`"Merges video + audio via FFmpeg"`) and `requires_transcode` (`"Converts via FFmpeg"`) directly in the UI row before user clicks Start Download.
6. **Automatic `"Best Quality"` Recommendation Algorithm (Explicitly Labeled Recommended, Not Promised Max):**
   - Ranks available video streams by: `(container_stream_copy_ok, height_cap_or_max, fps <= 60 preference, codec efficiency [av01 > vp9 > avc1 when player-compatible or avc1 when "Maximum Compatibility" preset selected], bitrate)`.
   - Pairs with highest-quality compatible audio track in the preferred language when `is_video_only == true` and FFmpeg is available.
7. **Missing/Expired Format Handling (`FallbackPolicy`):**
   - Default **`StrictPrompt`:** If an explicit `format_id` returns HTTP 403/404/410 or is absent on re-extraction, transition to `FAILED` with structured error `FormatUnavailable { requested_id, available_alternatives }` and prompt the user to pick a replacement (or re-discover) — NEVER silently downgrade 4K to 360p!
   - Optional **`ApprovedPreset`:** Used for scheduled downloads or playlists where the user explicitly chose a preset (e.g., `"Best <= 1080p MP4"`), dynamically selecting the highest matching format at execution time.
8. **Cache Invalidation & Staleness Protection:**
   - Reuse `format_metadata_cache` (`15m` TTL, max 500 entries, `sanitize_for_cache` stripping expiring `direct_stream_url` and auth headers).
   - Tag cache entries with `(canonical_url, extractor_version)` so updating `yt-dlp` via `ExternalToolsManager` automatically invalidates stale format catalogs.
   - Never cache `LiveStream` or `DynamicMixRadio` entries.
