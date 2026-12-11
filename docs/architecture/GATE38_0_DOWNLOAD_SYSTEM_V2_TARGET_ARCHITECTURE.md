# TORI Download Manager — Gate 38.0 Download System V2 Target Architecture
## 10 Logical Domain Modules · External Tools Supervision · Companion `v1.0.11` Contract · Performance Engineering Plan

- **Gate:** Gate 38.0 (`READ-ONLY AUDIT + DESIGN ONLY` — zero production code changes)
- **Evolution Principle:** Incremental, backward-compatible evolution on top of `v1.0.9` (`af11fe2`) — **NOT** a rewrite from scratch. Every proven `v1.0.9` subsystem is wrapped, fixed, and composed cleanly.

---

## 1. High-Level Layered Architecture

```mermaid
flowchart TD
  subgraph Presentation["Presentation & Extension Edge"]
    UI["DownloadUIController\n(ui/src/state/ + ipc/ + AddDownloadV2)"]
    COMP["CompanionBridge\n(tdm-native-host /api/v1/* + Native Messaging\n100% v1.0.11 compatible)"]
  end

  subgraph Control["V2 Orchestration Layer (crates/tdm-core/src/v2/)"]
    INP["5.1 DownloadInputController\n(normalize, classify, SSRF-safe validate, dedup)"]
    DISC["5.2 MediaDiscoveryCoordinator\n(abortable yt-dlp / HTTP HEAD / HLS / DASH + cache)"]
    CAT["5.3 NormalizedFormatCatalog\n(stable format_id, honest sizes, mux/transcode flags)"]
    PLAN["5.4 DownloadTaskPlanner\n(immutable TaskPlan bound to stable IDs)"]
  end

  subgraph Execution["Transfer, Processing & Observability"]
    XFER["5.5 TransferEngineCoordinator\n(HTTP chunks, single-stream, yt-dlp, HLS, DASH, Live, Torrent)"]
    PIPE["5.6 MediaProcessingPipeline\n(FFmpeg mux/remux/extract + FFprobe verify + atomic MoveFileExW)"]
    PROG["5.7 ProgressAggregator\n(seq-numbered typed V2 events, EWMA rate/ETA, lag-safe snapshot)"]
    STORE["5.8 PersistentTaskStore\n(versioned SQLite migrations, dedicated DB actor, orphan-preserving)"]
    TOOLS["ExternalToolsManager (Reused v1.0.9)\n(Ed25519+OpenPGP, ToolLeaseGuard, Job-Object ProcessSupervisor)"]
  end

  UI --> INP
  COMP --> INP
  INP --> DISC
  DISC --> CAT
  CAT --> PLAN
  PLAN --> STORE
  PLAN --> XFER
  XFER --> PIPE
  XFER --> PROG
  PIPE --> PROG
  XFER --> TOOLS
  PIPE --> TOOLS
  DISC --> TOOLS
  PROG --> UI
  PROG --> COMP
  STORE --> UI
```

---

## 2. The 10 Target Domain Components (Modules & Responsibilities)

### 2.1 `DownloadInputController` (`crates/tdm-core/src/v2/input.rs`)
- **Responsibilities:** Pure-local URL parsing, whitespace/control-char stripping, scheme allowlist (`http`, `https`, `magnet`, `rtsp`, `rtmp`, `rtmps`, `srt`, `rist`, `rtp`, `udp`, `mms`), intent classification (`SingleUrl`, `BatchExpanded`, `MediaPage`, `PlaylistCandidate`, `YouTubeMixRadio`, `DirectFileCandidate`, `StreamManifest`, `UnsupportedOrUnsafe`), SSRF pre-check (`validate_safe_media_url` — **zero** network probes on paste to localhost/RFC 1918/link-local/`169.254.169.254`!), duplicate check against active/completed tasks in `PersistentTaskStore`, and abortable discovery token issuance (`discovery_id: Uuid` + `CancellationToken`).
- **Tauri Boundary:** New read-only commands `classify_download_input(raw: String)` (pure local, `< 1 ms`, zero network!) and `start_discovery(url: String, options)` / `cancel_discovery(discovery_id: String)`.

### 2.2 `MediaDiscoveryCoordinator` (`crates/tdm-core/src/v2/discovery.rs`)
- **Reuses:** `resolver/orchestrator.rs`, `resolver/pipeline.rs`, `resolver/extractor.rs`, `resolver/cache.rs`, `engine/probe.rs`.
- **Upgrades:** Unifies direct HTTP HEAD/`Range: 0-0` probe AND media extraction behind one abortable, timeout-bounded coordinator (`TOTAL_PLATFORM_BUDGET = 26s`, `DIRECT_PROBE_BUDGET = 8s`). Emits structured `ResourceKind` (`SingleVideo`, `AudioResource`, `StandardPlaylist`, `DynamicMixRadio`, `LiveStream`, `DirectFile`, `AdaptiveManifest`, `UnsupportedOrDrm`). Reconciles browser-captured candidates (`candidates[]` from Companion `v1.0.11`) without trusting raw page metadata blindly. Invalidates stale cache entries (`15m` TTL + `force_refresh` + extractor version key). Never claims or attempts DRM bypass.

### 2.3 `NormalizedFormatCatalog` (`crates/tdm-core/src/v2/formats.rs`)
- **Reuses & Extends:** `resolver/models.rs::ResolvedMediaFormat` (retains all existing serialized fields for Companion `v1.0.11` compatibility while adding optional V2 fields).
- **Contract:** Every selectable quality carries a **stable source-specific `format_id`** (never UI array index, never positional `hls_1` dropped at download time), explicit `has_video`/`has_audio`, `audio_language`, `audio_channels`, `audio_bitrate_kbps`, `requires_mux`, `requires_transcode`, `resume_capability`, `tool_dependencies`, `filesize_exactness` (`Exact` / `Estimated` / `Unknown` -> UI shows `"Unknown size"`), and `availability_status`. See `GATE38_0_MEDIA_DISCOVERY_AND_FORMAT_MODEL.md`.

### 2.4 `DownloadTaskPlanner` (`crates/tdm-core/src/v2/planner.rs`)
- **Responsibilities:** At user confirmation (UI `Start Download`/`Add to Queue` or Companion dispatch), materializes an **immutable `TaskPlan`** persisted as JSON alongside the task row before transfer begins:
  ```rust
  pub struct TaskPlan {
      pub plan_version: u32,                 // 2
      pub task_id: String,
      pub source_url: String,                // Original provenance URL
      pub canonical_media_url: String,       // Cleaned single-video URL (e.g. Mix stripped)
      pub resource_kind: ResourceKind,
      pub output_profile: OutputProfile,     // Video | AudioExtract | DirectFile | LiveCapture
      pub selected_video_format_id: Option<String>,
      pub selected_audio_format_id: Option<String>,
      pub fallback_policy: FallbackPolicy,   // StrictPrompt | ApprovedPreset
      pub transfer_backend: TransferBackend, // HttpMultiChunk | HttpSingle | YtDlpManaged | Hls | Dash | Live | Torrent
      pub processing_steps: Vec<ProcessingStep>, // Mux, Remux, AudioExtract, Subtitles, Metadata, Thumbnail, FfprobeVerify
      pub output_dir: PathBuf,
      pub output_filename: String,
      pub collision_policy: CollisionPolicy, // AutoRename | Overwrite | Fail
      pub temp_dir: PathBuf,                 // Collision-safe per-task staging dir
      pub max_connections: u8,               // Actually wired! (1..=32 clamped by governor)
      pub retry_policy: RetryPolicy,
      pub resume_policy: ResumePolicy,       // ByteExactRange | SegmentCheckpoint | RestartOnly
      pub verification_method: VerificationMethod, // ContiguousChunks | FfprobeContainer | Sha256Optional
      pub tool_versions: ToolVersionPin,     // Observed yt-dlp/ffmpeg/ffprobe versions at plan time
      pub scheduled_at: Option<String>,
  }
  ```
- **Why Immutable:** Prevents mid-download drift when global settings change, fixes the ignored `connections` slider (`AddDownloadModal` -> `App.tsx:1016` -> `commands.rs`), and binds processing/verification deterministically to the user's exact selection.

### 2.5 `TransferEngineCoordinator` (`crates/tdm-core/src/v2/transfer.rs`)
- **Reuses:** `engine/worker.rs`, `engine/writer.rs`, `engine/adaptive.rs`, `engine/governor.rs`, `engine/limiter.rs`, `hls/`, `dash/`, `live/`, `torrent/`, `resolver/downloader.rs`.
- **Upgrades:** Fixes `If-Range` weak-ETag fallback, adds `Retry-After` (delta-seconds + HTTP-date), fixes governor TOCTOU with single mutex guard, wires `BandwidthLimiter` into all backends (including `--limit-rate` for yt-dlp and `max_download_bps` for `librqbit`), enforces per-output-path reservation lock (`ACTIVE_OUTPUT_PATHS`) preventing conflicting writes, and routes disk I/O off Tokio async workers via `spawn_blocking`. See `GATE38_0_TRANSFER_RESUME_AND_PROCESSING_DESIGN.md`.

### 2.6 `MediaProcessingPipeline` (`crates/tdm-core/src/v2/processing.rs`)
- **Reuses:** `tools::acquire_global_tool_lease`, `hls/muxer.rs` concat escaping, `tools/activation.rs::MoveFileExW`.
- **Upgrades:** Replaces blocking `Command::output()` with an async **Windows Job Object `ProcessSupervisor`** (`CREATE_NO_WINDOW`, `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, concurrent pipe draining preventing 4 KiB deadlock, timeout + stall watchdog + cancellation). Streams FFmpeg `-progress pipe:1` into `ProgressAggregator`, prefers `-c copy` stream copy whenever container/codecs match (never transcodes unnecessarily), supports explicit audio extraction (`-vn -c:a libmp3lame` / `aac` / `libopus` / `flac`), subtitle/metadata/thumbnail attachment, runs **FFprobe structural verification** (`duration`, streams, container integrity), and publishes atomically to `target_path` via `MoveFileExW(REPLACE_EXISTING | WRITE_THROUGH)` (with cross-volume `EXDEV` staged-copy fallback).

### 2.7 `ProgressAggregator` (`crates/tdm-core/src/v2/progress.rs`)
- **Fixes Critical Bug:** Replaces `while let Ok(...) = rx.recv().await` in `src-tauri/src/lib.rs:253,363` with explicit `match` handling `RecvError::Lagged(n)` -> emits snapshot resync event so UI forwarding NEVER silently dies!
- **Upgrades:** Monotonic per-task `seq: u64`, normalized 14-stage state machine, EWMA rate smoothing, strict unknown-size ETA suppression, weighted multi-stage progress (video download -> audio download -> merging -> verifying -> finalizing; `100%` ONLY after atomic publication!), plus authoritative `get_tasks_snapshot()` endpoint for frontend reconnect/resync. See `GATE38_0_PROGRESS_STATE_MACHINE_AND_EVENTS.md`.

### 2.8 `PersistentTaskStore` (`crates/tdm-core/src/db/`)
- **Reuses:** Existing SQLite `tdm_storage.sqlite` WAL database (`56` downloads, `531` chunks, `7` settings, `3` tools, `36` cache rows, `13` preserved historical orphans).
- **Upgrades:** Activates `schema_migrations` + `PRAGMA user_version` with idempotent additive migrations (`v1` baseline -> `v2` task plan/stage/processing columns), moves blocking SQLite calls onto a dedicated DB actor / `spawn_blocking` pool (eliminating `.lock().unwrap()` panics on Tokio workers), makes `delete_job` transactional after awaiting worker termination, and enforces strict **non-deletion policy** on the `13` pre-existing historical orphaned `download_chunks` rows. See `GATE38_0_SQLITE_MIGRATION_AND_PRESERVATION_PLAN.md`.

### 2.9 `DownloadUIController` (`ui/src/state/` + `ui/src/ipc/`)
- **Reuses:** `tokens.css`, `MenuBar.tsx`, `Icons.tsx`, virtualized `DownloadTable.tsx`, `DownloadToast.tsx`, `ExternalToolsPanel.tsx`.
- **Upgrades:** Extracts a centralized typed IPC layer (`ui/src/ipc/tauriClient.ts` with runtime validation, zero raw `invoke` scattered across components) and modular React state/selectors (`useTasksStore`, `useAddDownloadController`), enables `"strict": true` in `tsconfig.app.json`, adds Vitest + Testing Library unit tests, removes dead code (`ProgressModal.tsx`, `ProgressWindow.tsx`, `DetailsPane.tsx`, unused `lucide-react`), fixes modal focus traps & `:focus-visible`, and implements **Add New Download V2**. See `GATE38_0_ADD_DOWNLOAD_V2_UI_UX_SPECIFICATION.md`.

### 2.10 `CompanionBridge` (`crates/tdm-native-host/src/`)
- **Reuses & Preserves (`100%` Companion `v1.0.11` Compatible):**
  - Strictly preserves `127.0.0.1:6800..=6803` binding, soft-auth `GET /api/v1/{ping,status,pair/status}` (`name == "TORI Download Manager"`), `X-Tori-Token`, exact `allowed_origins` (`jfnfgmcbgapcpieaonbaolgebjaejcdm`, `bflchfddfgkfglmjapohkjmldepflkbe`, `moz-extension://<uuid>`), exact `/api/v1/downloads`, `/api/v1/media/{resolve,download,playlist/*}`, and Native Messaging `com.tori.download_manager` (`pair`, `show_window`, `start_download`, `open_playlist`).
- **Additive Non-Breaking Upgrades:**
  - Add optional `protocol_version: 2`, `desktop_version: "1.1.0"`, and `capabilities: { v2_formats, audio_extract, stage_progress, mix_warning }` fields to `/api/v1/status` and Native Messaging `ping`/`detect_capability` (Companion `v1.0.11` ignores unknown keys!).
  - Propagate real errors (instead of swallowing `Result` in `pause`/`resume`/`cancel`/`delete` in `tdm-native-host/src/lib.rs`).
  - Route Companion requests through `DownloadInputController` + `DownloadTaskPlanner` so Desktop remains the sole authority for format validation, SSRF checks, path confinement, and duplicate coalescing (never trusting raw page metadata blindly).
  - Harden Named Pipe IPC with an explicit Windows DACL granting access exclusively to the current user SID (`S-1-5-...`) + `SYSTEM` (blocking cross-user access while preserving same-user browser native host access).

---

## 3. External Tools Architecture (Section 13 — Building on Verified `v1.0.9` `tools/`)

1. **Reuse `ExternalToolsManager` Verbatim for Cryptographic Updates:** Keep existing pinned Ed25519 keyring (`CDC23D8CC8DA5397` / `C3FD6626A3718E63`), RFC 4880 RSA-4096 OpenPGP verification, schema v2 anti-replay, live synthetic MP4 FFmpeg/FFprobe health check, `MoveFileExW` atomic manifest, and auto-rollback. Do **not** alter External Tools manifest revision 2 or introduce unapproved auto-downloads.
2. **Harden Execution & Supervision (`crates/tdm-core/src/tools/supervisor.rs`):**
   - **Windows Job Object Tree Kill:** Assign every spawned `yt-dlp.exe`, `ffmpeg.exe`, and `ffprobe.exe` to a Windows Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` so cancel/timeout/crash terminates PyInstaller child Python and grandchild FFmpeg processes with `0` orphans.
   - **Deadlock-Free Concurrent Pipe Draining:** Fix `tools/version.rs:38-55` by draining stdout & stderr concurrently on bounded buffers (`12 MiB` max metadata stdout, `64 KiB` max stderr ring buffer) before waiting for process exit.
   - **No Shell Injection:** Always invoke via `Command::new(resolved_exe_path)` with explicit `arg()` arrays and `--` end-of-options separator before URLs/paths; never pass through `cmd.exe /c` or PowerShell string interpolation.
   - **FFmpeg Version Verification & Lock Hygiene:** Verify `health.ffmpeg_version`/`ffprobe_version` against manifest expected versions (`tools/manager.rs:1449`); hold activation guard or validate zero active leases before rollback; move `copy_file_atomic` / staging I/O onto `spawn_blocking`; gate `arm_simulated_post_switch_failure` behind `#[cfg(any(test, feature = "test-hooks"))]`; remove insecure CWD fallback in `tools/activation.rs:216`.

---

## 4. Performance Engineering Baseline & Measurement Plan (Section 16)

> [!IMPORTANT]
> **Baseline Honesty Rule:** Gate 38.0 is strictly read-only and makes **zero** unmeasured speed claims. Before implementing optimizations in Gates 38.2–38.7, Gate 38.1 will record reproducible local `v1.0.9` baseline measurements using an isolated `TORI_DATA_DIR` harness and local HTTP fixture server.

| Metric | Current `v1.0.9` Bottleneck Identified in Audit | Baseline Capture Method (Gate 38.1) | V2 Target Budget (Validated After Baseline) |
| :--- | :--- | :--- | :--- |
| **Metadata Extraction Latency** | Single-shot yt-dlp (`30s` cap), no `--js-runtimes`, synchronous cache misses | Median/p95 wall-clock across 10 local mock & cached runs (`resolve_media`) | Cached hit `< 20 ms`; local direct HEAD probe `< 150 ms`; abort cancel `< 250 ms` |
| **Add Download Dialog Responsiveness** | 350ms debounce + no cancel + UI height jump + unthrottled paste | WebView2 INP / interaction timing on paste & tab switch | Input-to-paint `< 50 ms` (p95); non-blocking discovery cancel `< 100 ms` |
| **Time to First Byte (TTFB) & Throughput** | Per-chunk SQLite query (`worker.rs:374`) + blocking `writer.write_at` on Tokio worker threads | Localhost `100 MiB` 1/4/8-chunk benchmark (`speed_audit_tests` extended) | Zero Tokio worker blocking; `>= v1.0.9` throughput with `<= 16` adaptive connections/host |
| **CPU & RAM Utilization** | Blocking sync I/O + 150ms EventBus ticks + unrotated `lifecycle.log` | Process RSS & CPU% during 4 concurrent `100 MiB` downloads (`500 ms` sampling) | RSS `< 250 MiB` desktop + WebView2 baseline; `0` unbounded log/memory growth |
| **Disk Write Amplification** | Sparse pre-alloc works; `32 MiB/15s` sync + `4 MiB/2s` DB checkpoint | `GetProcessIoCounters` write bytes / payload bytes ratio | Write amplification `<= 1.05x` payload size; atomic `MoveFileExW` `< 10 ms` |
| **UI Event Rendering Rate** | `App.tsx` 1 Hz batching works; `DownloadToast` `<= 1 Hz`; risk of EventBus lag death | Frame rate & event drop counter under 4 concurrent downloads + 500-row virtualized list | Strictly `<= 4 Hz` progress window / `<= 1 Hz` main table; `0` dropped terminal states |
| **Startup & Crash Recovery Time** | Cold start + `reconcile_on_startup` + `1500 ms` fallback reveal | Cold start timestamp to `frontend_ready` across 5 isolated runs (500-row cloned DB) | Cold startup to interactive `< 1.2 s`; crash recovery reconciliation `< 200 ms` |
