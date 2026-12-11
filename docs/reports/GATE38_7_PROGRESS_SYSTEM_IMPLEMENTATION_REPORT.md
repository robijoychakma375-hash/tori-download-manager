# TORI DOWNLOAD MANAGER — GATE 38.7 IMPLEMENTATION REPORT
## Real-Time Progress, EventBus Recovery & UI State Synchronization

**DOCUMENT IDENTIFIER:** TORI-GATE-38-7-IMPL-001  
**DATE:** 2026-11-28  
**WORKTREE:** `F:\TORI\worktrees\gate38_7-progress-sync-v2`  
**BRANCH:** `feature/gate38_7-progress-eventbus-v2`  
**BASE COMMIT:** `59ba5171faf2befdd47d81f0665e85004af1defc` (`checkpoint-gate38_6a-runtime-integration`)  
**STATUS:** IMPLEMENTED, VERIFIED & PASSING (100%)  

---

### 1. Executive Summary

Gate 38.7 delivers an end-to-end real-time progress aggregation, event delivery, and UI state synchronization engine for Download System V2.

In previous versions, high-frequency network events and long-running media processing jobs could cause Tokio broadcast receivers to lag and silently terminate the EventBus listener loop in the Tauri host. Furthermore, resume operations could calculate un-windowed transfer deltas causing artificial multi-gigabit/sec speed spikes, and task progress lacked visibility across multi-stage media processing, audio extraction, verification, and finalization.

Gate 38.7 resolves all progress and synchronization gaps with strict architectural guarantees:
1. **Mathematical EWMA Rate Smoothing:** `alpha = 0.30`, 250ms minimum sampling window, stall detection with exponential decay after 10s of zero advancement, and zero-spike resume window resets.
2. **Safe ETA Calculation & Suppression:** Safe integer division `(total - downloaded) / smoothed_bps`, strictly suppressed (`None`) when total is unknown, rate is below 1024 bps, or during non-transfer stages.
3. **Bounded Multi-Stage Invariants:** Non-terminal progress percentage is strictly clamped to `<= 99.9%` (reporting 100.0% is permitted ONLY when `stage == TaskStage::Completed`).
4. **Resilient Lag-Safe EventBus:** Tokio broadcast receiver replaces terminating `while let Ok` loops with continuous `loop { match rx.recv().await }`, emitting `tasks-resync-required` on `RecvError::Lagged` and continuing seamlessly.
5. **Stream Guard & Generation Fencing:** Monotonic sequence ordering (`seq >= 1`, `seq > last_seq`) and monotonic `RunId` execution fencing in both Rust core and React UI, rejecting stale out-of-order events across pause/resume and retry races.
6. **Startup Crash Reconciliation:** Startup reconciliation projects interrupted network stages (`DOWNLOADING`, `RESOLVING`, `DISCOVERING`, `RETRY_WAIT`) to `PAUSED`, and interrupted processing stages (`PROCESSING`, `VERIFYING`, `FINALIZING`) to `FAILED` with structured recoverable failure info (`E_V2_PROCESSING_INTERRUPTED`). Interrupted tasks **never** reconcile to `COMPLETED`.
7. **Authoritative Snapshot Synchronization:** Additive Tauri command `get_tasks_snapshot_v2` and SQLite projection `get_task_snapshots_v2` materialize authoritative task snapshots for instant client recovery.
8. **UI Multi-Stage & Indeterminate Visualization:** `DownloadTable` and `DownloadToast` display stage labels (`Downloading`, `Processing media`, `Verifying output`, `Finalizing file`) and render animated indeterminate progress bars when total size is unknown or during verification.

---

### 2. Architecture & Implementation Deliverables

#### 2.1 ProgressAggregator & Mathematical Smoothing (`crates/tdm-core/src/v2/progress.rs`)
- **EWMA Formula:**
  $$\text{smoothed\_rate} = \alpha \cdot \text{instantaneous\_rate} + (1 - \alpha) \cdot \text{previous\_smoothed\_rate}$$
  with default $\alpha = 0.30$.
- **Resume Spike Suppression:**
  When `record_resume(new_run_id, now)` is invoked, `last_sample_bytes` is immediately set to the current `downloaded_bytes`, and `last_sample_instant` is set to `now`. The first post-resume sample measures only bytes transferred after the resume instant, completely preventing artificial gigabit/sec rate spikes.
- **Stall Decay:**
  When `update_transfer_bytes` detects no advancement for $\ge 10\text{s}$ (`stall_timeout`), `stage_status` transitions to `StageStatus::Stalled`, `instantaneous_bps` is zeroed, and `smoothed_bps` decays exponentially by 30% per sample interval.
- **Safe ETA:**
  Computed via `TaskProgressEventV2::compute_safe_eta(downloaded, total, smoothed_bps)`. Returns `None` if `total` is `None`, `total == 0`, `downloaded >= total`, or `smoothed_bps < 1024` bps (`MIN_ETA_THROUGHPUT_BPS`).

#### 2.2 Invariant Validation & Stream Guard (`crates/tdm-core/src/v2/progress.rs`)
- `TaskProgressEventV2::validate(&self)` strictly enforces:
  - `event_version == 2`
  - Non-empty `task_id`
  - `seq >= 1`
  - `timestamp_ms > 0`
  - Rejection of `total_bytes == Some(0)` when `downloaded_bytes > 0`
  - Rejection of `overall_percent >= 100.0` when `stage != TaskStage::Completed` (`V2Error::PrematureCompletion`)
  - Finite bounds $[0.0, 100.0]$ for both `overall_percent` and `processing_percent`
  - Suppression of `eta_seconds` when total is unknown or rate is below threshold
- `ProgressStreamGuard`: Tracks `task_id`, `active_run_id`, `last_seq`, and `last_timestamp_ms`. Rejects stale runs (`V2Error::StaleRunRejected`), non-monotonic sequences, and backwards timestamps.

#### 2.3 Resilient EventBus Loop & Lag Recovery (`src-tauri/src/lib.rs` & `server.rs`)
- Root Cause Identified: In Tokio broadcast channels, when a subscriber lags behind the publisher, `recv()` returns `Err(broadcast::error::RecvError::Lagged(skipped))`. The historical code `while let Ok(event) = rx.recv().await` caused the task to exit permanently on the first lag event.
- Fix Implemented: Replaced with an infinite event loop:
  ```rust
  loop {
      match rx.recv().await {
          Ok(event) => { /* emit to frontend */ }
          Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
              eprintln!("[TORI] EventBus lag detected: skipped {} events; broadcasting tasks-resync-required", skipped);
              let _ = bus_app_handle.emit("tasks-resync-required", ());
          }
          Err(tokio::sync::broadcast::error::RecvError::Closed) => {
              break;
          }
      }
  }
  ```
- Lag recovery also implemented for the Tools Updater channel and SSE browser companion stream.

#### 2.4 Authoritative Snapshot Materialization (`crates/tdm-core/src/db/repo.rs`)
- Implemented `get_task_snapshots_v2(&self) -> Result<Vec<TaskSnapshotV2>>`:
  Queries SQLite `downloads` with `v2_stage`, `run_id`, `progress_seq`, projecting authoritative state into typed `TaskSnapshotV2` structures.
- Implemented Tauri IPC command `get_tasks_snapshot_v2`.

#### 2.5 Startup Crash Reconciliation (`crates/tdm-core/src/v2/state_machine.rs`)
- Reconciles interrupted tasks on application startup:
  1. Active network stages (`DOWNLOADING`, `RESOLVING`, `DISCOVERING`, `RETRY_WAIT`) -> `PAUSED`, `state = 'paused'` so users can resume safely.
  2. Active media processing stages (`PROCESSING`, `VERIFYING`, `FINALIZING`) -> `FAILED`, `state = 'failed'` with structured recoverable diagnostic `FailureInfo` (`E_V2_PROCESSING_INTERRUPTED`).
  3. Interrupted tasks **never** falsely reconcile to `COMPLETED`.
  4. Terminal tasks (`COMPLETED`, `FAILED`, `CANCELED`) and `QUEUED` tasks are preserved unchanged.

#### 2.6 Frontend Multi-Stage & Indeterminate UI (`ui/src/`)
- `ui/src/types/downloadV2.ts`: Added typed definitions for `TaskStage`, `StageStatus`, `FailureInfoV2`, `TaskProgressEventV2`, and `TaskSnapshotV2`.
- `ui/src/ipc/tauriClient.ts`: Added `getTasksSnapshotV2(): Promise<TaskSnapshotV2[]>`.
- `ui/src/App.tsx`:
  - Enriched `loadDownloads()` with `get_tasks_snapshot_v2()` merging.
  - Added listener for `"tasks-resync-required"` to reload authoritative snapshots immediately.
  - Implemented generation fencing in `download-event` and `flushPendingProgress`: rejects events with `run_id < job.run_id` or `(run_id === job.run_id && seq <= job.seq)`.
- `ui/src/components/DownloadTable.tsx`:
  - Renders multi-stage labels (`Muxing video & audio`, `Verifying output`, `Finalizing file`).
  - Renders CSS-animated indeterminate progress bars when total size is unknown or during verification without overall percent.
  - Clamps percent display strictly `< 100%` until terminal `Completed`.
- `ui/src/components/DownloadToast.tsx`:
  - Renders V2 stage labels and indeterminate progress styling in popup toast mode.

---

### 3. Verification & Automated Test Matrix

#### 3.1 Rust Test Suite (`gate38_7_progress_tests.rs`)
Executed via `cargo test --package tdm-core --test gate38_7_progress_tests`:
- `test_spd_01_initial_sample_sets_smoothed_speed`: PASSED
- `test_spd_02_alpha_smoothing_calculation`: PASSED
- `test_spd_03_resume_prevents_speed_spike`: PASSED
- `test_spd_04_stall_decay_suppression`: PASSED
- `test_spd_05_terminal_speed_zeroing`: PASSED
- `test_eta_01_safe_eta_calculation`: PASSED
- `test_eta_02_suppressed_when_total_unknown`: PASSED
- `test_eta_03_suppressed_when_throughput_below_threshold`: PASSED
- `test_eta_04_suppressed_when_bytes_already_met`: PASSED
- `test_eta_05_suppressed_in_retry_wait`: PASSED
- `test_trp_01_overall_percent_unknown_total_is_none`: PASSED
- `test_trp_02_overall_percent_clamped_below_100_in_non_completed`: PASSED
- `test_trp_03_overall_percent_completed_is_100`: PASSED
- `test_trp_04_validation_rejects_zero_total_with_downloaded_bytes`: PASSED
- `test_trp_05_validation_rejects_premature_completion`: PASSED
- `test_trp_06_validation_requires_seq_ge_1`: PASSED
- `test_prg_01_processing_percent_recording`: PASSED
- `test_prg_02_transition_to_verifying_and_finalizing`: PASSED
- `test_evt_01_stream_guard_accepts_monotonic_sequence`: PASSED
- `test_evt_02_stream_guard_rejects_stale_run_id`: PASSED
- `test_evt_03_stream_guard_rejects_non_monotonic_seq`: PASSED
- `test_evt_04_stream_guard_advances_on_newer_run_id`: PASSED
- `test_rec_01_reconciles_network_stages_to_paused`: PASSED
- `test_rec_02_reconciles_interrupted_processing_to_failed_recoverable`: PASSED
- `test_rec_03_crash_reconciliation_never_produces_completed`: PASSED
- `test_rec_04_terminal_and_queued_states_untouched`: PASSED
- `test_snp_01_snapshot_materialization`: PASSED
- `test_snp_02_db_get_task_snapshots_v2`: PASSED
**Total: 28 passed, 0 failed (100% pass rate).**

#### 3.2 Vitest Frontend Test Suite (`gate38_7_progress_sync.test.tsx`)
Executed via `npm test -- --run` in `ui/`:
- `UI-SYNC-01: Displays indeterminate progress bar when total size is unknown`: PASSED
- `UI-SYNC-02: Displays multi-stage label during media processing and verification`: PASSED
- `UI-SYNC-03: Clamps non-terminal percentage strictly below 100%`: PASSED
- `UI-SYNC-04: Displays 100% strictly when state is completed`: PASSED
- `UI-SYNC-05: Generation fencing correctly distinguishes newer vs stale events`: PASSED
**Total: 3 test files, 26 passed, 0 failed (100% pass rate).**

#### 3.3 Full Workspace Regression Suite
- `gate38_6a_runtime_integration_tests`: 9 passed, 0 failed.
- `gate38_6_atomic_finalization_tests`: 16 passed, 0 failed.
- `gate38_5_http_range_and_resume_tests`: 35 passed, 0 failed.
- Workspace Cargo build (`cargo check --workspace`): Clean, 0 errors.
- Frontend build (`npm run build` in `ui/`): Clean, 0 errors in 284ms.

---

### 4. Conclusion & Gate 38.7 Verdict

All technical, security, mathematical, and user-experience mandates of Gate 38.7 have been fulfilled without altering historical databases, without touching installed production binaries, and without exceeding scope into Gate 38.8.

**GATE 38.7 VERDICT: COMPLETE & CERTIFIED**
