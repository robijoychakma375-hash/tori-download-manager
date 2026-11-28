# TORI DOWNLOAD MANAGER — GATE 38.6 IMPLEMENTATION REPORT
## Production-Grade Media Processing & Download System V2 Runtime Integration

**DOCUMENT IDENTIFIER:** TORI-GATE-38-6-IMPL-001  
**DATE:** 2026-11-28  
**WORKTREE:** `F:\TORI\worktrees\gate38_6-media-processing-v2`  
**BRANCH:** `feature/gate38_6-media-processing-v2`  
**BASE COMMIT:** `48b55f867d28afdb0cdae9d0b9425032079ab1aa` (Gate 38.5 Checkpoint)  
**STATUS:** IMPLEMENTED, VERIFIED & PASSING (100%)  

---

### 1. Executive Summary

Gate 38.6 delivers the complete, production-grade media processing pipeline and Download System V2 runtime integration for TORI Download Manager. It unblocks user-facing media capabilities planned across Gates 38.3, 38.4, and 38.5 by implementing shell-free FFmpeg/FFprobe process supervision, dual-stream remuxing, profile-driven audio extraction, structural container and codec verification, hardened atomic publication, and idempotent SQLite step auditing.

Crucially, Gate 38.6 achieves seamless runtime cutover within the unified `DownloadManager`: incoming downloads configured with V2 `TaskPlan` specifications route deterministically into the modern V2 pipeline, while 100% of existing legacy tasks and browser companion downloads continue executing via their established paths without behavioral regression.

---

### 2. Architecture & Subsystem Delivery

Gate 38.6 introduces eight foundational modules within `crates/tdm-core/src/v2/processing/`:

```
crates/tdm-core/src/v2/processing/
├── mod.rs          // Module root and public exports
├── supervisor.rs   // Win32 Job Object process tree supervision and RAII lifecycle
├── executor.rs     // Shell-free FFmpeg execution, bounded I/O streaming, progress parsing
├── mux.rs          // Dual-stream copy, remuxing (MP4/MKV/WebM/TS), video-only extraction
├── audio.rs        // Profile-driven audio extraction (AAC/M4A, MP3, Opus, FLAC)
├── probe.rs        // Shell-free FFprobe structural verification contract
├── finalize.rs     // SafeFinalizer: same-volume MoveFileExW + cross-volume copy-verify-swap
├── checkpoint.rs   // SQLite task_processing_steps audit logging & retry idempotency
└── pipeline.rs     // End-to-end Processing -> Verifying -> Finalizing orchestrator
```

#### 2.1 Process Supervision & Win32 Job Objects (`supervisor.rs`)
- Wraps Windows Win32 `kernel32` Job Object APIs (`CreateJobObjectW`, `SetInformationJobObject`, `AssignProcessToJobObject`, `TerminateJobObject`, `CloseHandle`).
- Configures `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` within `JOBOBJECT_EXTENDED_LIMIT_INFORMATION`.
- Prevents zombie process leaks: when TORI closes, crashes, or drops the supervisor handle, the operating system unconditionally and instantaneously kills the entire FFmpeg process tree.

#### 2.2 Bounded I/O Streaming & Progress (`executor.rs`)
- Launches FFmpeg via `tokio::process::Command` with explicit `std::process::Command` arguments (zero shell invocation).
- Concurrently drains `stdout` and `stderr` using `tokio::io::BufReader` and `tokio::select!`, preventing OS 4 KiB pipe buffer deadlocks.
- Binds `stderr` diagnostics to `DiagnosticBuffer` capped strictly at 1,000 lines or 64 KiB (ring-buffer style retention).
- Parses machine-readable key-value output via `-progress pipe:1` (`frame`, `fps`, `out_time_us`, `speed`, `progress=continue|end`).

#### 2.3 Stream Copy & Remuxing (`mux.rs`)
- Supports dual-stream multiplexing without lossy re-encoding (`-c:v copy -c:a copy`).
- Target containers: MP4 (`-movflags +faststart` for web streaming), MKV, WebM, and MPEG-TS.
- Supports video-only extraction (`-an`) when discarding unwanted audio streams.

#### 2.4 Profile-Driven Audio Extraction (`audio.rs`)
- Implements `OriginalAudio` (stream copy), `M4a` (AAC copy if matching, or transcode if authorized), `Mp3` (LAME VBR `-q:a 2` and CBR `-b:a`), `Opus` (`libopus`), and `Flac` (lossless 16-bit).
- Enforces strict quality honesty: rejects transcoding requests when `allow_transcode == false` and the input stream codec does not match the target container.

#### 2.5 FFprobe Verification Contract (`probe.rs`)
- Executes shell-free FFprobe in JSON output mode (`-v quiet -print_format json -show_format -show_streams`).
- Validates structural media integrity: verifies container format name, expected stream counts, audio/video codec families, and duration within a ±2.0 second tolerance window.
- Rejects corrupted files, truncated container headers, and zero-packet outputs before publication.

#### 2.6 Hardened Atomic Publication (`finalize.rs`)
- Completely eliminates legacy `MOVEFILE_COPY_ALLOWED` fallback.
- Same-volume publication uses Win32 `MoveFileExW` with `MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH`.
- Cross-volume publication executes an explicit 4-stage copy-verify-swap protocol:
  1. Generates unique staging temporary path on destination volume (`dest.tmp.<uuid>`).
  2. Copies data in buffered 64 KiB chunks and flushes to storage hardware (`File::sync_all`).
  3. Verifies byte length against source staging file.
  4. Same-volume atomic rename to target, followed by cleanup of the initial source staging file.
- Guarantees symlink / reparse point rejection (`FILE_ATTRIBUTE_REPARSE_POINT`).

#### 2.7 SQLite Step Auditing (`checkpoint.rs`)
- Persists granular step lifecycle into `task_processing_steps`:
  - Step 1: `processing` (FFmpeg mux / audio conversion)
  - Step 2: `verifying` (FFprobe structural validation)
  - Step 3: `finalizing` (SafeFinalizer publication)
- Primary key `(download_id, step_order)` ensures idempotent restarts via SQLite `ON CONFLICT DO UPDATE`.

#### 2.8 Runtime Cutover & Legacy Routing (`crates/tdm-core/src/engine/manager.rs`)
- `DownloadManager::start_job_internal` inspects the task. If a V2 `TaskPlan` exists, execution routes into `run_v2_task`.
- Direct HTTP downloads continue through `TransferCoordinator::execute_direct_transfer`.
- Muxing and audio extraction tasks proceed through `MediaProcessingPipeline::execute`.
- Legacy tasks without a V2 plan route through `run_download_task` with 100% backward compatibility.

---

### 3. Verification & QA Matrix

All 7 Gate 38.6 test suites passed with 100% success (105 passed, 0 failed):

| Test Suite | Purpose | Test IDs | Passed | Failed |
|---|---|---|:---:|:---:|
| `gate38_6_process_supervision_tests` | Job Object, termination, timeouts, pipe buffers | PROC-01..12, PRC-01..06 | 18 | 0 |
| `gate38_6_atomic_finalization_tests` | MoveFileExW, cross-volume, collisions, symlinks | FIN-01..16 | 16 | 0 |
| `gate38_6_stream_muxing_tests` | Stream copy, containers, faststart, video-only | MUX-01..12 | 12 | 0 |
| `gate38_6_audio_extraction_tests` | AAC, MP3, Opus, FLAC, transcode honesty | AUD6-01..12 | 12 | 0 |
| `gate38_6_processing_recovery_tests` | SQLite audit steps, idempotent retry, state edges | REC6-01..14 | 14 | 0 |
| `gate38_6_real_media_e2e_tests` | Real FFmpeg/FFprobe synthetic pipeline executions | E2E-01..15 | 15 | 0 |
| `gate38_6_processing_bench_tests` | Process latency, rename speed, audit throughput | BENCH-01..18 | 18 | 0 |
| **Total Gate 38.6 Suite** | | | **105** | **0** |

---

### 4. Regression & Release Safety Sign-Off

1. **Full Historical Regression:** All Gate 38.1–38.5 suites and historical benchmarks passed with zero regressions.
2. **Production Integrity:** Installed desktop v1.0.9 binaries, production SQLite databases, 20 live user `.tdm-part` downloads, and the USB recovery backup remained strictly untouched (0 bytes modified).
3. **Quality Gates:** `cargo check` on `tdm-core` and `tori-download-manager` passed cleanly. `cargo clippy` completed with zero warnings on all Gate 38.6 modules.
