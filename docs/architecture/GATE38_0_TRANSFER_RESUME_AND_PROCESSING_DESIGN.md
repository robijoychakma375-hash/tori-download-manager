# TORI Download Manager — Gate 38.0 Transfer, Resume & Media Processing Pipeline Design
## Direct HTTP Range Hardening · Media Transfer Recovery · Async FFmpeg Pipeline · Atomic `MoveFileExW` Finalization

- **Gate:** Gate 38.0 (`READ-ONLY AUDIT + DESIGN ONLY`)
- **Historical Data Protection Rule:** Existing `21` protected `.tdm-part` files (`11.153 GiB` logical / `69.75 MiB` NTFS sparse allocated) and `D:\TORI-PreUpgrade-Backup\Gate37_13A\20261127_175823Z\` are NEVER touched during development or automated QA.

---

## 1. Direct HTTP Transfer & Resume Hardening (`TransferEngineCoordinator`)

Reuses `engine/writer.rs` (`FSCTL_SET_SPARSE`, FAT32 `4 GiB` guard, exFAT fallback, free-space check, `ACTIVE_PART_FILES`), `engine/probe.rs` (RFC 6266 filenames), and `engine/limiter.rs` (25% slice cap), while fixing **9 concrete `v1.0.9` bugs**:

1. **Weak-ETag `If-Range` Fallback Fix (`worker.rs:292-298,823-829`):**
   - Current bug: `if let Some(tag) = etag { if !tag.starts_with("W/") { ... } } else if let Some(lm) = last_modified { ... }` sends **no `If-Range`** whenever a server supplies both a weak ETag (`W/"..."`) and `Last-Modified`!
   - **V2 Fix:** Flatten predicate: `let strong_etag = etag.filter(|t| !t.starts_with("W/")); if let Some(t) = strong_etag { req.header(IF_RANGE, t) } else if let Some(lm) = last_modified { req.header(IF_RANGE, lm) }`.
2. **Strict Resume Validator & Byte-Range Integrity:**
   - Never append bytes to an existing `.tdm-part` file unless: (a) response is `206 Partial Content`, (b) `Content-Range: bytes <start>-<end>/<total>` matches requested chunk start & stored `total_bytes`, AND (c) validator check passes — if the server previously sent strong `ETag` or `Last-Modified` and now omits BOTH or changes either, fail closed (`ETagMismatch`) instead of silently appending!
   - If resume re-probe fails transiently (`manager.rs:2382`), transition to `RETRY_WAIT` (do NOT silently swallow error and resume stale ranges!).
   - Fix `manager.rs:2412-2433`: on restart after validator change, restore `state = 'downloading'`, persist updated `job.resolved_url = Some(probe.resolved_url)`, and plan chunks with `plan_chunks_with_concurrency(..., task_plan.max_connections)` (not hardcoded 8!).
3. **`Retry-After` (Delta-Seconds + HTTP-Date) & Exponential Backoff with Jitter:**
   - Implement shared `parse_retry_after(header_val, now_utc) -> Option<Duration>` (supporting both integer seconds and RFC 7231 IMF-fixdate / RFC 850 / asctime, clamped to `[1s, 300s]`) across HTTP `probe.rs`, `worker.rs`, `hls/downloader.rs`, `dash/downloader.rs`, and `tools/staging.rs`.
   - For HTTP `429` / `503` without `Retry-After` or transient network drops, apply capped exponential backoff (`500 ms * 2^attempt`, cap `30s`) with full jitter (`±25%`), transitioning task explicitly to `RETRY_WAIT` with `next_retry_at` visible to UI.
4. **Single-Stream `200 OK` Rewind Progress Reset (`manager.rs:3006,3079`):**
   - On HTTP `200 OK` rewind (`worker.rs:918-922`), emit an atomic `counter.store(0)` reset callback before rewriting from byte `0` so progress never double-counts above `100%`.
5. **Atomic Concurrency Governor & Real `max_connections` Wiring (`governor.rs:70-91`):**
   - Replace split `AtomicUsize` + `Mutex<HashMap>` check with a single `Mutex<GovernorState { global: usize, per_host: HashMap<String, usize> }>` + `Notify` — eliminating the TOCTOU race and enforcing per-host cap (`<= 16`), global cap (`<= 32`), and per-task `TaskPlan.max_connections` (wiring the UI connections slider end-to-end!). Remove permit bypass when `join_set.is_empty()` (`manager.rs:2596`).
   - Activate `AdaptivePolicy::sample_window_ms = 500` via periodic straggler evaluation (not only on chunk completion), never spawning unlimited connections.
6. **Non-Blocking Disk & DB I/O on Async Workers:**
   - Remove per-request `db.get_job` inside `worker.rs:374-378` (read immutable `TaskPlan` + atomic progress state).
   - Move `writer.write_at()` (`worker.rs:138,1108`) onto `tokio::task::spawn_blocking` (coalescing `256 KiB` buffers) so Tokio async I/O threads never stall on slow USB/HDD writes.
7. **Deterministic Pause/Cancel/Resume Serialization (`manager.rs:2080-2118`):**
   - Assign each execution attempt a monotonic `run_id: u64`. On `pause`/`cancel`/`delete`, cancel the active token and **await** the worker `JoinHandle` (bounded `5s` timeout) before clearing active registry or deleting files; worker cleanup checks `active_run_id == my_run_id` so an unwinding old attempt NEVER removes a newly resumed attempt's token or overwrites `PAUSED` with `FAILED`.
8. **Global & Per-Job Bandwidth Limiter Across ALL Backends:**
   - Keep `engine/limiter.rs` (25% slice cap) for HTTP, and wire it into `hls/downloader.rs`, `dash/downloader.rs`, `resolver/downloader.rs` (passing `--limit-rate <bps>` when set), and `torrent/session.rs` (`max_download_bps`).
9. **SSRF-Safe Redirect Policy Across All HTTP Clients:**
   - Attach `ssrf_safe_redirect_policy` (with DNS timeout + IP pinning) to `engine/client.rs` (used by `probe.rs`, `worker.rs`, `hls/`, `dash/`) — closing the v1.0.9 SSRF bypass gap.

---

## 2. Media Transfer Reliability (`yt-dlp`, HLS, DASH, Live)

Distinguish **pause capability** from **byte-exact resume capability** (`ResumePolicy: ByteExactRange | SegmentCheckpoint | RestartOnly`) explicitly on every task:

1. **yt-dlp Managed Transfers (`resolver/downloader.rs`):**
   - **Fix `audio_mp3` & Audio Profiles:** Invoke `-f bestaudio/best` (stream-copy raw audio to staging dir) -> hand off to `MediaProcessingPipeline` for explicit FFmpeg conversion (`libmp3lame` / `aac` / `libopus` / `flac`) with live progress, OR pass explicit `-x --audio-format` with verified extension — eliminating `v1.0.9`'s `.mp3`-named WebM/M4A bug!
   - **Preserve Partial Resume State on Transient Failure:** Remove unconditional `cleanup_partial_files` on non-zero exit (`downloader.rs:278`); retain `.part`/`.ytdl` inside the task's isolated per-task staging dir (`<temp_dir>/<task_id>/`) so user retry resumes cleanly via `--continue` (delete staging dir ONLY on explicit user Cancel/Delete or verified completion!).
   - **Fix Greedy Output Resolution & Multi-Stream Totals:** Output exclusively to `<temp_dir>/<task_id>/media.%(ext)s` (zero sibling filename collisions from `locate_actual_output_file` prefix matching!), track separate stream indices (`video` + `audio`) for accurate byte totals, add **60s stall watchdog** (reset on any progress line or output file growth), pass `--js-runtimes` via existing `find_js_runtime()`, drop deprecated `--no-call-home`, and redact URL query tokens from `tracing` logs!
   - **Expiring Signed URL Refresh:** On HTTP `403`/`410` mid-resume for platform media (`YouTube`/`Vimeo`), re-run `MediaDiscoveryCoordinator` for the same canonical URL and re-bind to the **exact `TaskPlan.selected_*_format_id`** (never silently switching quality; if missing -> `FormatUnavailable` per `FallbackPolicy`).
2. **Native HLS & DASH Transfers (`hls/`, `dash/`):**
   - **Respect User Variant Selection:** Replace positional `hls_1` / overridden `bestvideo+bestaudio/best` with deterministic variant IDs routed straight into `hls/downloader.rs` & `dash/downloader.rs`.
   - **Fix Byte Progress Reporting:** Emit actual accumulated `downloaded_bytes` (plus separate `completed_segments` / `total_segments` fields in Progress V2!) instead of stuffing segment counts into `downloaded_bytes`.
   - **Fix HLS Audio & DASH WebM Resume:** Apply `#EXT-X-MAP` init segment & `#EXT-X-KEY` AES-128-CBC decryption to separate HLS audio renditions too; fix `dash/downloader.rs:47-50` WebM validator so non-init segments don't expect EBML magic bytes (`0x1A45DFA3`) on resume; delete `{temp_path}.{hls,dash}_parts` cleanly on `retry_download` and `delete_download`!
3. **Live Streams (`live/recorder.rs`):**
   - Label explicitly as `RestartOnly` (non-resumable capture), add SSRF pre-validation on `http`/`https`/`rtsp` hosts, redact RTMP/RTSP credentials from logs, parse FFmpeg `-progress pipe:1` (`out_time_us`, `total_size`, `speed`), and require clean `q\n` stop or `exit_code == 0` (do NOT blindly mark non-zero FFmpeg crash as `COMPLETED` just because file `> 4 KiB`!).

---

## 3. `MediaProcessingPipeline` & Async Windows `ProcessSupervisor`

All FFmpeg, FFprobe, and yt-dlp subprocesses execute through one hardened **`ProcessSupervisor`** (`crates/tdm-core/src/tools/supervisor.rs`):

```mermaid
flowchart LR
  LEASE["Acquire ToolLeaseGuard\n(tools::activation)"] --> JOB["Create Windows Job Object\nKILL_ON_JOB_CLOSE"]
  JOB --> SPAWN["Spawn Tool (CREATE_NO_WINDOW)\nNo shell, '--' arg guard"]
  SPAWN --> DRAIN["Concurrent Bounded Pipe Drain\nstdout (progress) + stderr (64KiB ring)"]
  DRAIN --> WATCH["CancelToken + Hard Timeout\n+ Stall Watchdog"]
  WATCH --> PROBE["FFprobe Structural Verify\n(streams, duration, container)"]
  PROBE --> PUB["Atomic MoveFileExW Publish\n(WRITE_THROUGH + EXDEV fallback)"]
  PUB --> CLEAN["Safe Staging Cleanup\n(ONLY after verified publish)"]
```

### Key Pipeline Design Contracts
1. **Windows Job Object Tree-Kill:** Every subprocess is assigned to a per-task Win32 Job Object (`CreateJobObjectW` + `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` + `AssignProcessToJobObject`). Dropping the guard on cancel, timeout, or crash kills the entire process tree (including PyInstaller Python grandchildren and yt-dlp-spawned `ffmpeg.exe`) with **`0` orphaned processes**.
2. **Deadlock-Free Pipe Draining:** Replaces `tools/version.rs:38-55`'s blocking `try_wait()` loop with concurrent async `stdout`/`stderr` reader tasks (zero 4 KiB Windows pipe deadlock).
3. **FFmpeg Operations (Stream-Copy First!):**
   - **Video + Audio Muxing:** `-i <video> -i <audio> -c copy -movflags +faststart` (MP4) or `-c copy` (MKV/WebM) — zero transcoding whenever codecs match container!
   - **Container Remuxing:** `-i <input> -c copy` into user's preferred container (only transcode if incompatible AND user explicitly accepted `requires_transcode`).
   - **Audio Extraction:** `-i <input> -vn -c:a copy` (native) or `-vn -c:a libmp3lame` / `aac` / `libopus` / `flac` (explicit conversion, never claiming lossy->FLAC improves quality).
   - **Subtitles, Metadata & Thumbnail:** Optional `-i <subs> -c:s mov_text|srt`, `-metadata title=... -metadata artist=...`, `-disposition:v:1 attached_pic` (bounded image size `<= 5 MiB`, SSRF-safe thumbnail fetch).
   - **Live FFmpeg Progress Parsing:** Pass `-progress pipe:1 -nostats` and parse `out_time_us` / `total_duration_us` -> emits `PROCESSING` stage percentage (`0..99%`) into `ProgressAggregator`.
4. **FFprobe Verification (`VERIFYING` Stage):**
   - Run `ffprobe -v error -print_format json -show_format -show_streams -- <staged_output>` (10s timeout) to confirm: output file `> 0` B, valid container format, expected video/audio stream count matches `TaskPlan`, and duration is within tolerance of source metadata (`±5%` or `±3s` when duration known).
5. **Atomic Final Publication & Disk Integrity (`FINALIZING` Stage):**
   - Stage all temporary files under `<temp_dir>/<task_id>/` (collision-safe, confined strictly within authorized paths).
   - Sync file handle (`sync_all()` on `spawn_blocking`).
   - Resolve final target path under `CollisionPolicy` (`AutoRename` `(1)` / `Overwrite` / `Fail`) holding `ACTIVE_OUTPUT_PATHS` lock.
   - Publish atomically via **Win32 `MoveFileExW(staged, target, MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)`** (reusing the proven helper in `tools/activation.rs:94-133` — **eliminating** `manager.rs:3164`'s unsafe `remove_file` before `rename`!).
   - If `ERROR_NOT_SAME_DEVICE` (`EXDEV` across drives, e.g. staging on `C:` -> output on `F:`), stream-copy to `<target>.tori-finalize.tmp` in target directory -> `sync_all()` -> atomic `MoveFileExW` onto `<target>` -> delete staging file ONLY after verified rename!
   - Surface explicit structured errors for `DiskFull` (`ERROR_DISK_FULL` / preflight `GetDiskFreeSpaceExW` check) and `PermissionDenied` (`ERROR_ACCESS_DENIED`) without destroying recoverable partial staging data.
