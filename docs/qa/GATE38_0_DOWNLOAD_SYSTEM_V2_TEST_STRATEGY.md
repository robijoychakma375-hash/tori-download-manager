# TORI Download Manager — Gate 38.0 Download System V2 Test Strategy
## Deterministic Local-Fixture QA · 7 Test Domains · Zero Production-Profile Destructive Tests

- **Gate:** Gate 38.0 (`READ-ONLY AUDIT + DESIGN ONLY` — zero tests invented or falsely claimed executed)
- **Current Baseline Coverage:** `282` Rust tests in `crates/tdm-core` (`221` integration + `61` inline) + `tdm-native-host` security tests + external Node/PS1 Gate scripts; **`0` automated unit/component tests in `ui/`**.
- **Isolation Rule:** ALL automated tests run strictly inside ephemeral `tempfile` / `TORI_DATA_DIR` + `TORI_IPC_PIPE` sandboxes with local deterministic HTTP/mock-tool fixtures and cloned SQLite snapshots — **NEVER** touching live `%APPDATA%\tori-download-manager\`, the `21` protected `.tdm-part` files, `D:\` backup, or owner browser profiles.

---

## 1. Test Infrastructure Additions (Introduced Incrementally in Gates 38.1–38.9)

1. **Rust Local Deterministic Harness (`crates/tdm-core/tests/common/`):**
   - Configurable local HTTP fixture server supporting `200`, `206` Range, ignored Range (`200` to `Range` request), corrupted `Content-Range`, changing/weak `ETag`, `If-Range`, `429`/`503` + `Retry-After` (delta-seconds & HTTP-date), mid-stream TCP reset/truncation, and SSRF redirect chains (`302 -> 127.0.0.1` / `169.254.169.254`).
   - Deterministic fake `yt-dlp` / `ffmpeg` / `ffprobe` test shim binaries (compiled tiny Rust test helpers or Python shims) returning exact JSON/progress/exit-code scenarios without network flakiness or external site rate-limits!
   - Cloned SQLite migration fixture matching the exact `56`/`531`/`7`/`3`/`36` + `13`-orphan production topology (sanitized dummy URLs/filenames).
2. **Frontend Unit & Component Test Harness (`ui/`, added in Gate 38.4):**
   - Add `vitest`, `@testing-library/react`, `@testing-library/user-event`, `@testing-library/jest-dom`, and `jsdom` to `ui/package.json` `devDependencies` (with explicit owner permission in Gate 38.4 per Global Skill Usage Policy!), plus typed mock of `ui/src/ipc/tauriClient.ts` and `"strict": true` in `ui/tsconfig.app.json`.

---

## 2. Mandatory Test Coverage Matrix Across All 7 Required Domains (Section 18)

### Domain 1 — Metadata Extraction & Discovery Tests (Gate 38.2)
- `META-01`: Valid single video (progressive + adaptive formats normalized).
- `META-02`: Video-only format flagged `is_video_only = true`, `requires_mux = true`, paired audio ID bound.
- `META-03`: Audio-only format normalized (`has_video = false`, `has_audio = true`, bitrate & language preserved).
- `META-04`: Video + audio merge plan binds both stream IDs and records `[Ffmpeg, Ffprobe]` tool dependencies.
- `META-05`: Unsupported / DRM-protected source returns structured `UnsupportedOrDrm` error (`drm_protected`, zero bypass attempt).
- `META-06`: Expired signed URL / HTTP `403`/`410` triggers cache invalidation and structured `SourceExpired` / refresh path.
- `META-07`: Standard playlist (`list=PL...`) returns accurate item count, unavailable flags, and respects `MAX_PLAYLIST_ITEMS = 200`.
- `META-08`: Dynamic YouTube Mix/Radio (`list=RD...`, `start_radio=1`) classified strictly as `DynamicMixRadio` — blocks playlist expansion and isolates single video.
- `META-09`: Live stream (`is_live = true` / `live_status = "is_live"` / HLS without `#EXT-X-ENDLIST`) classified as `LiveStream` (`RestartOnly`, `total_bytes = None`).
- `META-10`: Cancellation during active extraction (`cancel_discovery(id)`) kills subprocess tree via Windows Job Object in `< 250 ms` with `0` orphan processes.

### Domain 2 — Format Catalog & Selection Policy Tests (Gate 38.3)
- `FMT-01`: Deterministic resolution sorting (`2160p > 1440p > 1080p > 720p > 480p`).
- `FMT-02`: FPS tie-breaking (`1080p60 > 1080p30` when preferred).
- `FMT-03`: Codec & container stream-copy compatibility (`avc1+aac -> mp4`, `vp9+opus -> mkv/webm`; never unnecessary transcode).
- `FMT-04`: Multi-language audio selection (explicit language > default audio > original > bitrate).
- `FMT-05`: Missing `filesize` & `filesize_approx` yields `SizeAccuracy::Unknown` (`"Unknown size"`, never `"0 B"` or fabricated value).
- `FMT-06`: Explicitly selected format missing on re-extraction returns `FormatUnavailable` (never silently downgrades under `StrictPrompt`).
- `FMT-07`: Missing FFmpeg disables/flags mux & transcode formats honestly (`Availability::RequiresTool(Ffmpeg)`) without crashing.
- `FMT-08`: Output filename extension matches selected profile (`.mp3` for MP3, `.m4a` for M4A, `.opus` for Opus, `.flac` with mandatory lossy-source honesty warning, `.mp4`/`.mkv`/`.webm` for video).

### Domain 3 — Transfer, Range, Retry & Resume Tests (Gate 38.5)
- `XFR-01`: Direct HTTP `200 OK` full download with exact SHA-256.
- `XFR-02`: Direct HTTP `206 Partial Content` multi-chunk download honoring `TaskPlan.max_connections`.
- `XFR-03`: Server ignores `Range` header and responds `200 OK` -> clean single-stream rewind with progress counter reset (`<= 100%`, zero double-count).
- `XFR-04`: Mismatched or malformed `Content-Range` -> fail-closed rejection (`MismatchedContentRange`), zero corrupted appends.
- `XFR-05`: Changed `ETag` / weak-ETag with `Last-Modified` `If-Range` fallback / disappeared validator -> safe restart or fail-closed `ETagMismatch`.
- `XFR-06`: Truncated response (EOF before `Content-Length`) -> never marked `COMPLETED`; retries cleanly.
- `XFR-07`: Mid-transfer TCP disconnect -> transitions to `RETRY_WAIT` with jittered backoff and resumes cleanly.
- `XFR-08`: HTTP `429`/`503` with `Retry-After` (both delta-seconds and HTTP-date) -> honors delay accurately.
- `XFR-09`: Pause -> rapid Resume race (`run_id` guard) -> `0` lost tokens, `0` spurious `FAILED` state, exact final SHA-256.
- `XFR-10`: Disk-full simulation (`GetDiskFreeSpaceExW` / `ERROR_DISK_FULL`) -> clean `DiskFull` failure preserving partial staging files.
- `XFR-11`: Permission-denied output path -> clean `PermissionDenied` failure without crashing engine.
- `XFR-12`: Concurrent task cancellation (`4` active tasks, cancel `1`) -> unrelated `3` tasks complete with `100%` SHA-256 parity and `0` leaked permits.

### Domain 4 — FFmpeg Processing & Finalization Tests (Gate 38.6)
- `PRC-01`: Video + audio stream-copy muxing (`-c copy`) produces valid MP4/MKV verified by FFprobe.
- `PRC-02`: Container remuxing & explicit audio extraction (MP3, M4A, Opus, FLAC) produce exact codec/container verified by FFprobe.
- `PRC-03`: Simulated FFmpeg non-zero exit -> transitions to `FAILED` (never `COMPLETED`), captures bounded `64 KiB` stderr tail.
- `PRC-04`: FFprobe post-mux structural verification catches truncated/corrupted output (`VERIFYING -> FAILED`).
- `PRC-05`: Interrupted processing (cancel mid-FFmpeg) -> Job Object terminates process tree in `< 500 ms`, `0` orphan `ffmpeg.exe`, task never marked `COMPLETED`.
- `PRC-06`: Atomic `MoveFileExW` finalization + cross-volume `EXDEV` staged copy fallback -> output file never half-written at `target_path`.
- `PRC-07`: Failed/canceled processing retains/cleans temporary files cleanly per policy without touching unrelated files.

### Domain 5 — SQLite Persistence & Crash-Recovery Tests (Gates 38.1, 38.5, 38.9)
- `DB-01`: Existing `v1.0.9` cloned DB (`56`/`531`/`7`/`3`/`36`) opens and projects cleanly into V2 models.
- `DB-02`: Versioned additive migrations `v1 -> v2 -> v3` are idempotent and roll back cleanly on mid-transaction simulated crash.
- `DB-03`: Simulated process restart during `DOWNLOADING` -> reconciles cleanly to `PAUSED` with preserved byte offsets.
- `DB-04`: Simulated process restart during `PROCESSING` / `FINALIZING` -> reconciles cleanly to `FAILED (recoverable)` — NEVER `COMPLETED`!
- `DB-05`: Historical `13` orphaned `download_chunks` rows retain exact SHA-256 fingerprint `587d73f4...` across every migration and restart test.
- `DB-06`: Idempotent task creation (`handoff_id` / `request_id`) and idempotent cancellation produce zero duplicate rows or state corruption.

### Domain 6 — Real Browser & Companion `v1.0.11` Compatibility Tests (Gate 38.8 & 38.9)
- `BR-01..03`: Real isolated **Google Chrome**, **Microsoft Edge**, and **Mozilla Firefox** (permanent AMO-signed `v1.0.11` XPI `4cd6d6fb...`, `xpinstall.signatures.required=true`) via unmodified `HKCU` Native Messaging registration.
- `BR-04`: Native Messaging `pair`, `X-Tori-Token` constant-time auth, `Origin: null -> 403`, unauthorized extension -> `403`, zero raw token leak in popup.
- `BR-05`: Connection recovery across native-host restart and full isolated browser restart.
- `BR-06`: Duplicate task dispatch coalescing (`already_exists`) across HTTP `/api/v1/downloads` and Native Messaging `start_download`.
- `BR-07`: Invalid requests (malformed URL, `file://`, path traversal destination, invalid `format_id`) fail closed with structured errors.
- `BR-08`: 100% backward compatibility with unmodified published **Companion `v1.0.11`** (zero required extension update).

### Domain 7 — UI / UX & Accessibility Tests (Gate 38.4 & 38.7)
- `UI-01`: Mouse & full keyboard operation (`Tab`, `Shift+Tab`, `Alt+1/2`, `Ctrl+Enter`, `Esc` topmost-modal stack only, zero leak into background table).
- `UI-02`: Focus order, visible `:focus-visible` outlines, and `role="dialog"` / `aria-modal` / `role="alert"` assertions.
- `UI-03`: Dark & light theme token verification (including `PlaylistModal` light-theme contrast & all 4 accent themes).
- `UI-04`: Long media titles (200+ chars), CJK/RTL filenames, and `800 × 540` minimum main-window scaling (zero clipping or horizontal overflow).
- `UI-05`: Slow metadata extraction -> non-blocking loading state + Cancel button aborts cleanly; switching URLs resets stale format/filename state.
- `UI-06`: Extraction failure & DRM error -> inline error banner + Retry CTA (never silent `console.warn`).
- `UI-07`: Queue creation (`Add to Queue` / `Schedule for later`) -> zero auto-start race, proper non-blocking Reschedule dialog (no `window.prompt()`).
- `UI-08`: Progress reporting -> indeterminate bar for unknown sizes, multi-stage Video/Audio/FFmpeg merge labels, EWMA speed/ETA, `100%` only after `COMPLETED`, lag-resync snapshot recovery.
- `UI-09`: Failed task table row surfaces `error.user_message` + Retry CTA; Video-only selection never implies audio; FLAC displays lossy-source honesty notice.
- `UI-10`: Dead `"Single Video"` button fixed and verified; `Connections` slider wired to `TaskPlan.max_connections` and hidden for non-Range / yt-dlp transfers.
