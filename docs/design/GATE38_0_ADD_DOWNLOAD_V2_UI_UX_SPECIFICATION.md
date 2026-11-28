# TORI Download Manager — Gate 38.0 Add New Download V2 UI/UX Specification
## Compact Windows Desktop Identity · All 10 Required Screen & State Designs · Accessibility & Theme Discipline

- **Gate:** Gate 38.0 (`READ-ONLY AUDIT + DESIGN ONLY` — zero code edits)
- **Visual Identity Preserved:** Native-feeling, compact Windows desktop utility using TORI's authoritative `ui/src/tokens.css` (`light` + `dark`, 4 accents: `indigo`, `ocean`, `emerald`, `rose`), `"Segoe UI Variable Text", "Segoe UI"`, crisp `5px`/`8px` radii, solid surfaces (`var(--win)`, `var(--panel)`, `var(--field)`), **zero backdrop blur, zero spinners/shimmer animations, and zero raw emoji icons** (all icons from inline `ui/src/components/Icons.tsx` SVGs!).

---

## 1. Window Constraints & Responsive Proportions (Grounded in `tauri.conf.json`)

- **Main Window (`main`):** Default `1020 × 720`, minimum **`800 × 540`**, resizable, `142 px` total vertical chrome (`TitleBar 32px` + `MenuBar 26px` + `ToolBar 58px` + `StatusBar 26px` -> minimum body viewport `800 × 398`!).
- **Add New Download V2 Dialog (`#add-v2`):**
  - **Responsive Sizing:** `width: min(640px, calc(100vw - 32px))` (minimum usable `560px` inside `800px` main window), **`max-height: min(620px, calc(100vh - 32px))`** with `display: flex; flex-direction: column` (Header `32px` fixed -> Scrollable body `flex: 1; overflow-y: auto` -> Footer `48px` fixed) — **eliminates `v1.0.9`'s rigid `370/430/460/520px` clipping bug!**
- **Per-Job Progress Window (`progress_<id>`):** Keeps `v1.0.9`'s proven opaque IDM window (`460 × 382` expanded / `460 × 38` compact bar, `min 360 × 34`, `max 720 × 760`, solid `var(--win)`/`var(--panel)`).
- **Theme Token Fixes Included in Spec:** Replace all undefined CSS vars in `PlaylistModal.tsx` (`--surface-0/1/2`, `--border-subtle`, `--txt-muted`, `--txt-subtle`, `.spinner`) with canonical `tokens.css` vars (`--win`, `--panel`, `--field`, `--pline`, `--mut`) so Light Mode has `>= 4.5:1` contrast everywhere. Add `--warn` (`#b45309` light / `#fbbf24` dark) and `--warn-bg` (`rgba(245,158,11,0.12)`) cleanly to `tokens.css`.

---

## 2. Accessibility & Keyboard Interaction Contract

1. **Modal Focus Management:** Every modal (`AddDownloadV2`, `PlaylistModal`, `SettingsModal`, `DeleteConfirmModal`, `RescheduleModal`) MUST carry `role="dialog"`, `aria-modal="true"`, `aria-labelledby`, initial focus on primary input (URL field), Tab/Shift+Tab focus trap, focus restoration to invoker on close, and modal-stack `Escape` handling (closing ONLY the topmost modal — fixing `App.tsx:1376-1466`'s global shortcut leak!).
2. **Visible Focus Rings:** Restore `outline: 2px solid var(--a3); outline-offset: 2px;` on `:focus-visible` for EVERY interactive element (`.btn`, `.tb`, `.pt`, `.xb`, `.dl-btn`, `.dl-tab`, segmented tabs, format rows, icon buttons).
3. **Keyboard Shortcuts Inside Add New Download V2:**
   - `Ctrl+V` on empty URL field triggers immediate normalization + safe classification; explicit **`Paste`** icon button next to URL input reads clipboard on user click (never silently sends network requests to private/localhost IPs!).
   - `Alt+1` / `Alt+2` switches **Video** / **Audio** tabs; `Ctrl+Enter` submits `Start Download`; `Esc` cancels active discovery first, or closes dialog if idle.
   - All form labels use semantic `<label htmlFor="...">`; error banners use `role="alert"`; status updates use `aria-live="polite"`.
   - Zero `window.prompt()` / `window.confirm()` calls anywhere (replace `App.tsx:1123` reschedule prompt & `L1290` exit confirm with compact native-styled TORI modal dialogs!).

---

## 3. Complete Specification of All 10 Required UI Screens & States (Section 19)

### Screen 1 — Add New Download: Empty & Direct File Mode
- **Empty State:** Compact URL bar (`[ URL input | Paste button | Inspect button ]`), helper caption `"Paste a file, video, audio, or playlist URL (or batch range [01-20])"`, collapsed Advanced Options, disabled primary `Start Download` until valid allowed scheme (`http://`, `https://`, `magnet:`, stream schemes). Duplicate URL already in list shows an inline informational strip (`"Already in downloads (Completed/Paused) — open existing or download again"`).
- **Direct File Mode (After Safe HEAD + `Range: 0-0` Probe):**
  - Compact File Summary strip (`48px` height): file-type SVG chip (`CategoryChip`), probed filename (editable `<input>` — fixing `v1.0.9`!), exact size (`"428.5 MB"` or `"Unknown size"`), MIME type, and explicit **`Resumable (HTTP Range)`** (`var(--green)`) vs **`Single-stream (Non-resumable)`** (`var(--warn)`) badge.
  - Controls shown ONLY when relevant: Save folder (`Browse…`), Filename + collision behavior (`Auto-rename` / `Overwrite` / `Ask`), **Connections (`1..16` / `32` — ACTUALLY WIRED to `TaskPlan.max_connections`; hidden automatically when server does NOT support HTTP Range!)**, Schedule (`Start now` vs `Schedule for later` with date/time inputs).
  - Footer: `Cancel` (left) · `Add to Queue` (secondary, adds as `QUEUED`/`PAUSED` cleanly without auto-start race!) · `Start Download` (primary `.btn.def`, or `Schedule Download` when scheduled).

### Screen 2 — Add New Download: Video Mode (Single Video / Media Page)
- **Compact Media Summary Card (`72px` height):** `112 × 63` `16:9` thumbnail (lazy-loaded with SVG video fallback, zero layout jump), 2-line truncated title (full tooltip on hover), metadata line (`Channel • Duration • Platform • Availability badge`).
- **YouTube Mix / Radio Banner (When `ResourceKind::DynamicMixRadio`):** Compact `var(--warn-bg)` strip with SVG alert icon (no emoji!): *"YouTube Mix/Radio is a dynamic stream and cannot be downloaded as a fixed playlist. Downloading the current video only."* (Cleanly separates current video from Mix parameters.)
- **Video + Playlist Dual Banner (When `ResourceKind::StandardPlaylist` + single video ID):** Compact strip with **TWO working buttons**: **`Download This Video`** (actually wired — locks to single video & dismisses banner, fixing `v1.0.9` L293 dead button!) and **`Open Playlist…`** (opens Playlist Mode).
- **Segmented Mode Tabs (`height: 28px`, `.segtabs`):** **`[ Video ]`** | **`[ Audio ]`** (only shown for video/media sources; direct files omit tabs).
- **Video Tab Quality Picker (Structured List / Rich Dropdown — NOT cramped plain `<select>`):**
  - Top recommended row: **`Best Quality (Recommended)`** showing resolved target (e.g. `1080p60 • VP9 + Opus • MKV • ~184 MB (est.) • Merges via FFmpeg`).
  - Explicit quality list sorted high-to-low by resolution & FPS: each row shows **`Resolution + FPS`** (`2160p 4K`, `1080p60`, `720p`), **Codec badge** (`AV1`, `VP9`, `H.264`), **Container** (`MP4`, `MKV`, `WEBM`), **Size** (`Exact`, `~Est.`, or `"Unknown size"`), and explicit **Audio/Mux indicator** (`"Video + Audio"`, `"Merges audio via FFmpeg"`, or `"Video only (no audio)"` — NEVER implying audio on a video-only selection!).
  - Audio language selector (shown ONLY when source reports `> 1` audio languages).
- **Collapsible `Advanced Options` Accordion (Default collapsed to keep dialog compact!):** Output folder, Filename (auto-updates extension cleanly when format/container changes!), Collision policy, Subtitles (only if available), Embed metadata/thumbnail checkboxes, Preferred container, Schedule toggle. (Connections slider hidden for yt-dlp-managed transfers where irrelevant!)

### Screen 3 — Add New Download: Audio Mode
- Selected via **`[ Audio ]`** segmented tab (or default for `ResourceKind::AudioResource`).
- **Audio Output Profiles:**
  - **`Best Audio (Original)`** — Stream copy, native codec/container (e.g. `Opus 160 kbps • .opus • Zero conversion`).
  - **`M4A (AAC)`** / **`Opus`** — Stream copy when native matches, else explicit `"Converts via FFmpeg"`.
  - **`MP3`** — Bitrate choice (`320 kbps` / `192 kbps` / `128 kbps`), labeled `"Converts via FFmpeg (libmp3lame)"`, automatically updates filename extension to `.mp3`!
  - **`FLAC (Lossless Encoding)`** — Explicitly displays inline notice whenever source is lossy: *"Lossless container encoding via FFmpeg — does not improve lossy source audio quality."*
- Shows bitrate, codec, audio language (if multiple), estimated size (or `"Unknown size"`), and FFmpeg dependency badge.

### Screen 4 — Add New Download: Playlist Mode (`PlaylistModal` V2)
- Uses canonical `tokens.css` light/dark surfaces (`--win`, `--panel`, `--field`, `--pline` — fixing `v1.0.9`'s broken dark-only tokens!).
- Header shows playlist title, channel, exact item count (`"24 videos (2 unavailable hidden/disabled)"`), and total size ONLY if all selected items report sizes (otherwise `"Estimated total: Unknown"`).
- Per-playlist quality preset (`Best <= 1080p MP4`, `Best Quality`, `720p`, `Audio Only (Original)`, `Audio Only (MP3 192k)`) + audio language preference + output subfolder option (`<dest>/<playlist_title>/`, sanitized) + item filter & Select All/None checkboxes + bounded cap (`<= 200` items with explicit disclosure).
- Footer: `Cancel` · `Add Selected to Queue (N)` · `Start Selected (N)`.

### Screen 5 — Metadata Detecting / Loading State
- Non-blocking inline strip inside the reserved media-card slot (`72px` fixed min-height -> **zero layout shift**!): static SVG icon + `"Inspecting URL and available formats…"` + elapsed timer (`"2s"`) + **`Cancel`** button (invokes `cancel_discovery(discovery_id)` cleanly in `< 100 ms`!).
- No CSS spin animation (respecting `App.css` zero-animation rule); uses deterministic text progress (`"Probing server…"` -> `"Extracting media formats…"`).
- Timeout (`26s` platform / `8s` direct) transitions cleanly into Screen 6 with partial fallback if available.

### Screen 6 — Extraction Failure / Unsupported / Live Stream State
- Inline `role="alert"` card inside the media-card slot (never swallowed to `console.warn`!):
  - Clear categorized title + user-actionable explanation (`DRM-protected content cannot be downloaded`, `Login or private access required`, `Extraction timed out after 26s`, `Unsupported URL scheme`, `FFmpeg required for selected format`).
  - Action buttons: **`Retry Detection`** (with `force_refresh: true`), **`Download as Direct File`** (shown ONLY when URL is a valid HTTP(S) direct-capable resource, NEVER for DRM/HTML pages!), or **`Cancel`**.
  - For **`LiveStream`**: distinct informational badge (`"Live Stream — Recording capture (non-resumable, unknown final size)"`) with primary CTA **`Start Recording`**.

### Screen 7 — Download Progress Popup (`progress_<id>` V2)
- Retains `v1.0.9`'s compact opaque IDM window (`460 × 382` expanded, `460 × 38` compact bar toggle).
- Shows: Title, current `stage_label` (`"Downloading video (72%)"`), progress bar (determinate `%` OR striped `.unknown` indeterminate bar when `total_bytes == null`), **EWMA smoothed speed**, **valid ETA** (or `"—"` when unknown), active connections / chunk segment grid (`get_download_status_details` polled `<= 1 Hz` while visible), plus 3 tabs (`Download status`, `Speed limiter`, `Options on completion`).

### Screen 8 — Processing & Merging Progress State
- Inside both `DownloadTable` row AND `progress_<id>` window:
  - Stage badge switches cleanly from `Downloading` -> **`Merging with FFmpeg (64%)`** / **`Converting to MP3 (48%)`** / **`Verifying output…`** / **`Finalizing…`**.
  - Progress bar advances monotonically (`90% -> 99.9%`, hitting `100%` ONLY on `COMPLETED`).
  - Pause button disables cleanly during non-pausable `PROCESSING`/`VERIFYING`/`FINALIZING` with tooltip `"Cannot pause during FFmpeg processing — Cancel available"`; Cancel triggers Job Object clean termination and rolls back temp files safely.

### Screen 9 — Paused & Retry-Wait States
- **`PAUSED`:** Amber accent (`var(--warn)`), shows exact preserved byte progress (`"142.3 MB / 428.5 MB (33%)"`), explicit resume badge (`"Resumable"` vs `"Will restart on resume"`), primary action **`Resume`**.
- **`RETRY_WAIT`:** Shows attempt counter (`"Retrying (2/5) in 8s — HTTP 429 rate limited"`), respects `Retry-After` countdown, offers **`Retry Now`** and **`Pause`** / **`Cancel`**.

### Screen 10 — Completed & Failed Task Details
- **`COMPLETED`:** Green status (`var(--green)`), final verified size, container/codec summary (e.g. `1080p60 MP4 • Verified`), quick actions **`Open File`**, **`Open Folder`**, **`Verify SHA-256`**.
- **`FAILED`:** Red status (`var(--bad)`), **surfaces `error.user_message` directly in `DownloadTable` (truncated inline sub-label + hover tooltip) AND full `FailureInfo` banner in progress/details view** (fixing `v1.0.9`'s hidden table errors!), plus stage where failure occurred (`"Failed during FFmpeg merge"`), recoverable indicator (`"Partial progress preserved"`), and one-click **`Retry`** (or **`Choose Another Quality`** when `FormatUnavailable`).
