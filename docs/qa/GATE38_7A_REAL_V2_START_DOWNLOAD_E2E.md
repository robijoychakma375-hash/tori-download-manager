# TORI DOWNLOAD MANAGER — GATE 38.7A
# END-TO-END V2 RUNTIME VERIFICATION & REAL APPLICATION-LEVEL EXECUTION

**Document ID:** `GATE38_7A-QA-E2E`  
**Classification:** Integration Verification & Defect Resolution Evidence  
**Audit Finding Addressed:** **DEF-01** (Absence of Real V2 End-to-End Application-Level Test Evidence)  
**Test Suite:** `crates/tdm-core/tests/gate38_7a_e2e_runtime_tests.rs`  
**Execution Runtime:** Tokio Multi-Threaded Runtime with Real Local Loopback HTTP & Bundled FFmpeg/FFprobe  
**Date:** November 2026  
**Auditor:** TORI Principal Rust/Tokio Systems Architect  

---

## 1. Executive Summary & Defect Resolution

In the post-Gate 38.7 Consolidated Audit, finding **DEF-01** revealed that prior gate reports lacked automated end-to-end test evidence verifying the complete application-level execution path:
```
Add Download V2 UI / Tauri IPC
       │
       ▼
DownloadManager::start_download(task_id)
       │
       ▼
DownloadManager::start_job_internal(task_id)
       │
       ▼
DownloadManager::run_v2_task(task_id, plan_json, cancel_token)
       │
       ├── TransferCoordinator (Direct / HLS / DASH Transfer)
       ├── MediaProcessingPipeline (Windows Job-Object Supervised FFmpeg)
       ├── FFprobeVerifier (Container & Stream Validation)
       └── SafeFinalizer (Atomic MoveFileExW + Collision Handling)
       │
       ▼
SQLite v2_stage = "completed", JobState::Completed, EventBus "completed"
```

**Resolution Under Gate 38.7A:**
1. Diagnosed 4 underlying defects in runtime wiring and data handling that prevented successful end-to-end execution.
2. Implemented surgical, architecture-preserving fixes in `crates/tdm-core/src/engine/manager.rs`, `crates/tdm-core/src/v2/transfer/chunk.rs`, `crates/tdm-core/src/v2/transfer/range.rs`, and `crates/tdm-core/src/db/repo.rs`.
3. Created and executed the definitive **10-scenario end-to-end test suite** (`gate38_7a_e2e_runtime_tests.rs`).
4. **Result:** **10 out of 10 tests PASSED in 1.38 seconds.** Finding **DEF-01 is 100% resolved.**

---

## 2. Root Cause Analysis & Corrective Engineering

### 2.1 Discarded Content-Length (`expected_bytes`) in Direct Transfer
- **Root Cause:** In `crates/tdm-core/src/engine/manager.rs` (lines 2601, 2859, 3000), `coordinator.execute_direct_transfer` was invoked with `None` as `expected_bytes`, even when the `TaskPlan` contained the exact byte size from pre-flight probing.
- **Impact:** Passing `None` forced the transfer coordinator to treat every direct download as an open-ended, single-chunk stream (`0..u64::MAX - 1`), disabling parallel multi-connection chunking.
- **Fix:** Extracted `expected_bytes` from `plan.format_selection()` / `plan.media_metadata()` and passed `Some(bytes)` to `execute_direct_transfer`.

### 2.2 SQLite Signed 64-bit Integer Overflow on Open-Ended Chunks
- **Root Cause:** In `crates/tdm-core/src/v2/transfer/chunk.rs` (line 81), open-ended chunk boundaries used `u64::MAX - 1` (`18,446,744,073,709,551,614`) as an end-byte sentinel. When the chunk journal was written to SQLite via Rusqlite, binding this value as an `INTEGER` (which in SQLite is signed 64-bit with max `9,223,372,036,854,775,807`) triggered a runtime panic: `out of range integral type conversion attempted`.
- **Impact:** Any download where total size was indeterminate failed immediately upon saving chunks to the database.
- **Fix:** Clamped sentinel bounds in `chunk.rs` and `range.rs` to `i64::MAX as u64`, and updated `repo.rs` to safely clamp chunk bounds before binding. Added auto-clamping in `chunk.rs` upon EOF to set `c.end_byte = c.start_byte + written - 1`.

### 2.3 Disconnect Between Manager Cancellation and Worker Sessions
- **Root Cause:** In `manager.rs`, when a task was started, the parent `cancel_token` was passed into `run_v2_task`, but the inner transfer loop used a separate session cancellation token created inside `TransferCoordinator`. When `manager.cancel_download(task_id)` was called, the coordinator's inner worker loop was not notified promptly.
- **Impact:** Tasks cancelled during download occasionally completed transfer before the cancellation propagated, leading to race conditions.
- **Fix:** Spawned a cooperative forwarding task in `manager.rs` that listens on the parent `cancel_token.cancelled()` and immediately invokes `session.current_cancel_token().cancel()`. Guarded against premature `Completed` transitions if `cancel_token.is_cancelled()`.

### 2.4 Hardcoded `video_only: false` in HLS/DASH Remux Specs
- **Root Cause:** In `manager.rs` (lines 2768 and 2848), `RemuxSpec` for HLS and DASH downloads set `video_only: false` unconditionally.
- **Impact:** For video-only HLS or DASH streams where no audio stream was selected, `FFprobeVerifier` checked for an audio stream and failed with `expected audio stream but none found`.
- **Fix:** Changed `video_only` to dynamically check `plan.format_selection().audio_format_id.is_none()`.

---

## 3. End-to-End Test Matrix & Verification Results

The test suite was executed against real local loopback HTTP servers, real SQLite database instances, and real bundled Windows `ffmpeg.exe` and `ffprobe.exe` binaries:

Command: `cargo test --test gate38_7a_e2e_runtime_tests -- --nocapture`

```
running 10 tests
test test_e2e_01_direct_http_complete_lifecycle_to_completed ... ok
test test_e2e_02_pause_and_resume_byte_exact ... ok
test test_e2e_03_dual_stream_muxing_and_ffprobe_verification ... ok
test test_e2e_04_audio_extraction_and_ffprobe_verification ... ok
test test_e2e_05_hls_stream_download_assembly_and_remux ... ok
test test_e2e_06_dash_stream_download_assembly_and_remux ... ok
test test_e2e_07_cancellation_mid_download_safe_cleanup ... ok
test test_e2e_08_restart_recovery_crash_reconciliation ... ok
test test_e2e_09_corrupted_v2_plan_fails_closed ... ok
test test_e2e_10_legacy_task_backward_compatibility_routing ... ok

test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.38s
```

### 3.1 Detailed Scenario Descriptions

1. **`E2E-01: Direct HTTP Complete Lifecycle to Completed`**
   - **Path:** `start_download` -> HTTP Range chunk fetching -> staging file write -> SHA-256 verification -> SafeFinalizer publish -> SQLite commit.
   - **Verification:** Verified destination file exists, matches exact SHA-256 hash of payload (`0x42` * 128KB), database record has `state == JobState::Completed`, `v2_stage == "completed"`, and EventBus emitted `completed` event.

2. **`E2E-02: Pause and Resume Byte-Exact Verification`**
   - **Path:** Start download -> pause mid-transfer after receiving first chunk -> verify pause state in DB -> resume download with new session -> complete remaining chunks.
   - **Verification:** Verified resume reuses existing chunks without re-downloading, final published file matches 100% byte-exact SHA-256.

3. **`E2E-03: Dual-Stream Video + Audio Muxing & FFprobe Verification`**
   - **Path:** Download separate video track (`test_vid.mp4`) and audio track (`test_aud.mp4`) -> trigger `MediaProcessingPipeline::mux_streams` -> run FFprobe container check -> atomic publication.
   - **Verification:** Real FFprobe verifies output container has 1 video stream (h264) and 1 audio stream (aac), zero sync drift, published to destination.

4. **`E2E-04: Audio Extraction & FFprobe Verification`**
   - **Path:** Download source media -> trigger audio extraction to MP3 -> FFprobe verification -> SafeFinalizer publication.
   - **Verification:** Real FFprobe verifies output has 1 audio stream (mp3 codec), format is MP3, published successfully.

5. **`E2E-05: HLS Stream Download Assembly & Remux`**
   - **Path:** Parse M3U8 playlist -> fetch sequential MPEG-TS segments -> validate sequence -> FFmpeg concat/remux to MP4 -> SafeFinalizer publish.
   - **Verification:** Valid synthetic MPEG-TS segments concatenated into standard MP4 container, verified with FFprobe, DB marked `completed`.

6. **`E2E-06: DASH Stream Download Assembly & Remux`**
   - **Path:** Parse MPD representation -> fetch initialization segment + media segments -> assemble into MP4 -> SafeFinalizer publish.
   - **Verification:** Valid MP4 container assembled, verified with FFprobe, DB marked `completed`.

7. **`E2E-07: Cancellation Mid-Download Safe Cleanup`**
   - **Path:** Start download with slow server delay -> call `manager.cancel_download(task_id)` mid-flight -> await termination.
   - **Verification:** Task enters `JobState::Cancelled`, does NOT transition to `Completed`, partial files in staging are cleaned up, destination file is never published.

8. **`E2E-08: Restart Recovery Crash Reconciliation`**
   - **Path:** Simulate crash by populating SQLite with partially completed task and orphaned staging chunk -> re-initialize `DownloadManager` -> verify startup recovery reconciliation.
   - **Verification:** Interrupted task safely reset to paused/ready state, ready for immediate resumption without data corruption.

9. **`E2E-09: Corrupted V2 Plan Fails Closed`**
   - **Path:** Inject invalid JSON or malformed schema into `v2_task_plan` -> invoke `start_download`.
   - **Verification:** Manager fails closed, marks task `JobState::Failed` with descriptive error, prevents undefined behavior or panics.

10. **`E2E-10: Legacy Task Backward Compatibility Routing`**
    - **Path:** Insert historical task where `v2_task_plan IS NULL` -> invoke `start_download`.
    - **Verification:** Manager detects absent V2 plan, transparently routes task to legacy v1.0.9 transfer engine, completes successfully.

---

## 4. Conclusion

Every stage of Download System V2 has now been verified under real execution conditions through the exact application entrypoints used in production. Finding **DEF-01 is fully closed**.
