# TORI DOWNLOAD MANAGER — GATE 38.4 FORMAT PICKER INTEGRATION
## Normalized Format Catalog & Output Decision Integration

---

## 1. Format Catalog Architecture & Normalization

The interface consumes the normalized format catalog produced by Rust's `NormalizedFormatCatalog` (schema version 3). The catalog eliminates yt-dlp quirks, deduplicates redundant streams, standardizes audio language tags to BCP-47 / ISO-639, and computes honest size estimates.

### Video Mode
In Video mode, the user selects from two primary categories:
1. **Curated Presets:**
   - `Best Quality (Recommended)`: Deterministic backend selection prioritizing highest perceptual resolution, frame rate (60fps vs 30fps), modern codecs (AV1 > VP9 > H.264), and stereo audio pairing.
   - `Best Compatible (MP4)`: Prioritizes H.264/AVC video paired with AAC audio for universal playback on Windows Media Player, Smart TVs, and legacy hardware without transcoding.
2. **Discrete Resolution Catalog:**
   - Displays actual stream resolutions (`4320p`, `2160p`, `1440p`, `1080p`, `720p`, `480p`, `360p`).
   - Distinguishes progressive single-file streams from adaptive separate streams (`Video only (muxes audio via FFmpeg)`).
   - Displays exact bitrate and honest size estimate.

### Audio Mode
In Audio mode, the user selects from curated extraction and transcode profiles:
1. `Original Audio`: Exact stream copy in original container (`.m4a`, `.opus`, `.webm`).
2. `Best Audio`: Highest perceptual bitrate stream copy.
3. `MP3`: Converts audio via bundled FFmpeg using `libmp3lame` (VBR quality 2 / 192-320 kbps).
4. `M4A`: AAC stream copy or conversion.
5. `Opus`: High-efficiency low-bitrate modern audio copy/transcode.
6. `FLAC`: Lossless compression. Renders an explicit warning informing the user that lossy sources cannot recover lost acoustic data.

---

## 2. Output Settings & Double-Extension Prevention

### Empirical Double-Extension Bug
In legacy versions, entering `ubuntu-24.04-desktop-amd64.iso` or selecting an output container would sometimes generate `ubuntu-24.04-desktop-amd64.iso.iso` or `ubuntu-24.04-desktop-amd64.iso.mp4`.

### Remediation in Gate 38.4
1. **Rust Engine (`crates/tdm-core/src/v2/output.rs`):**
   `build_safe_output_filename` inspects the candidate stem. If the candidate stem already ends in a valid direct extension matching the target container or a known standard file extension (e.g. `.iso`, `.zip`, `.tar.gz`, `.exe`), the existing extension is preserved and not duplicated.
2. **Frontend State (`ui/src/state/downloadDiscovery.ts`):**
   `applySafeFilenameExtension(stem, ext)` inspects `stem.rsplit('.')`. If the extension already matches, no modification occurs. When the user switches between Video and Audio tabs, the extension automatically and safely switches (e.g., from `.mp4` to `.mp3`) without accumulating nested extensions.

---

## 3. Destination Directory Resolution

1. Defaults to the system download directory or user-configured default download path (`get_default_download_dir`).
2. Supports interactive directory selection via Tauri's native folder picker (`open({ directory: true })`).
3. Validates path security against Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1..9`, `LPT1..9`), path traversal (`..`), and trailing dots/spaces.
