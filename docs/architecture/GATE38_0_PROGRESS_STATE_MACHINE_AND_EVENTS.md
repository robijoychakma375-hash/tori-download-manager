# TORI Download Manager — Gate 38.0 Progress System V2, Task State Machine & Events
## Explicit 14-Stage State Machine · Typed Progress V2 Contract · EWMA Rate/ETA · Lag-Safe Event Forwarding

- **Gate:** Gate 38.0 (`READ-ONLY AUDIT + DESIGN ONLY`)
- **Critical `v1.0.9` Defect Solved:** `src-tauri/src/lib.rs:253,363` currently exits the Tauri event-forwarding loop permanently on `broadcast::error::RecvError::Lagged(_)`, silently freezing all UI progress and notifications for the rest of the session. V2 eliminates this class of bug completely.

---

## 1. Explicit 14-Stage Task State Machine (Section 10)

Every download task has **one authoritative `TaskStage`** PLUS an **orthogonal `FailureInfo`** (never overloading a single boolean or losing failure diagnostics on retry):

```mermaid
stateDiagram-v2
  [*] --> CREATED
  CREATED --> DISCOVERING: start discovery
  CREATED --> QUEUED: pre-planned direct/companion
  DISCOVERING --> READY: metadata + formats resolved
  DISCOVERING --> FAILED: extraction/SSRF error
  DISCOVERING --> CANCELED: user canceled
  READY --> QUEUED: user confirmed TaskPlan
  READY --> CANCELED: dialog dismissed
  QUEUED --> RESOLVING: scheduler/queue slot granted
  QUEUED --> PAUSED: user paused queued/scheduled
  QUEUED --> CANCELED: user canceled
  RESOLVING --> DOWNLOADING: probe/stream URLs ready
  RESOLVING --> RETRY_WAIT: transient error
  RESOLVING --> FAILED: terminal error / FormatUnavailable
  RESOLVING --> CANCELED: user canceled
  DOWNLOADING --> PAUSED: user paused (quiescent)
  DOWNLOADING --> RETRY_WAIT: 429/503/network drop
  DOWNLOADING --> PROCESSING: all streams fetched (mux/extract needed)
  DOWNLOADING --> VERIFYING: direct transfer done (no mux)
  DOWNLOADING --> FAILED: unrecoverable error / DiskFull
  DOWNLOADING --> CANCELED: user canceled
  PAUSED --> QUEUED: user resumed
  PAUSED --> CANCELED: user canceled
  RETRY_WAIT --> RESOLVING: backoff elapsed (needs URL refresh)
  RETRY_WAIT --> DOWNLOADING: backoff elapsed (same URL/ranges)
  RETRY_WAIT --> PAUSED: user paused
  RETRY_WAIT --> FAILED: max retries exhausted
  RETRY_WAIT --> CANCELED: user canceled
  PROCESSING --> VERIFYING: FFmpeg exit 0
  PROCESSING --> FAILED: FFmpeg error / timeout
  PROCESSING --> CANCELED: user canceled (Job Object killed)
  VERIFYING --> FINALIZING: chunks contiguous / FFprobe ok
  VERIFYING --> FAILED: integrity / FFprobe mismatch
  FINALIZING --> COMPLETED: atomic MoveFileExW succeeded
  FINALIZING --> FAILED: rename / DiskFull / permission error
  FAILED --> QUEUED: user retry (preserves resume state & plan)
  CANCELED --> QUEUED: user restart (new attempt)
```

### State Invariants & Compatibility Mapping
1. **Strict Completion Rule:** A task transitions to `COMPLETED` (`progress = 100%`) **ONLY** after `VERIFYING` passes AND `FINALIZING` atomically publishes the output file (`MoveFileExW`). An interrupted `PROCESSING` or `FINALIZING` task crashes back on startup reconciliation into `FAILED` (`recoverable = true`, staging files preserved) — NEVER `COMPLETED`!
2. **Idempotent Creation & Cancellation:**
   - Task creation accepts optional client `request_id` / `handoff_id`; duplicate creation returns existing `task_id` (`status = "already_exists"`).
   - Canceling an already `CANCELED` or `COMPLETED` task is an idempotent no-op returning current state (never mutating a `COMPLETED` file).
3. **Orthogonal Error Classification (`FailureInfo`):** Stored separately from `TaskStage` (`{ category, code, user_message, technical_detail, retryable, failed_in_stage, occurred_at }`), retaining full `TaskPlan` and chunk checkpoints so retrying a `FAILED` task never loses user selections.
4. **Backward Compatibility with Companion `v1.0.11`:** The `/api/v1/*` adapter maps the 14 V2 stages deterministically to Companion `v1.0.11`'s expected lowercase legacy `state` string while exposing the richer `stage` field additively:
   - `CREATED | DISCOVERING | READY | QUEUED` -> `"queued"` (or `"scheduled"` when `scheduled_at` is in the future)
   - `RESOLVING` -> `"probing"`
   - `DOWNLOADING | RETRY_WAIT` -> `"downloading"`
   - `PROCESSING | VERIFYING | FINALIZING` -> `"verifying"` (keeps Companion `v1.0.11` from thinking job finished prematurely!)
   - `PAUSED` -> `"paused"` · `COMPLETED` -> `"completed"` · `FAILED` -> `"failed"` · `CANCELED` -> `"cancelled"`

---

## 2. Typed Progress Event V2 Contract (Section 11)

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskProgressEventV2 {
    pub event_version: u8,                 // 2
    pub task_id: String,
    pub seq: u64,                          // Strictly monotonic per task (detects drops/out-of-order)
    pub stage: TaskStage,
    pub stage_status: StageStatus,         // Active | Waiting | Stalled | Succeeding | Failing
    pub stage_label: String,               // Human-readable: "Downloading video", "Merging with FFmpeg", etc.

    // --- Transfer metrics (NEVER mix segment counts into byte fields!) ---
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,          // None => indeterminate!
    pub instantaneous_bps: u64,
    pub smoothed_bps: u64,                 // EWMA rate
    pub eta_seconds: Option<u64>,          // STRICTLY None if total_bytes.is_none() or smoothed_bps == 0!

    // --- Chunk / segment & multi-track breakdown ---
    pub completed_units: Option<u32>,      // Chunks (HTTP) or segments (HLS/DASH)
    pub total_units: Option<u32>,
    pub active_stream: Option<StreamTrackKind>, // Video | Audio | Combined | Subtitles | DirectFile
    pub stream_progress: Option<MultiStreamProgress>, // Separate video/audio/merge percentages

    // --- Processing, verification & retry ---
    pub retry_count: u32,
    pub max_retries: u32,
    pub next_retry_at: Option<String>,     // RFC 3339 when stage == RETRY_WAIT
    pub processing_percent: Option<f32>,   // 0.0..100.0 from FFmpeg -progress pipe:1
    pub verification_status: VerificationStatus, // Pending | Running | Passed | Failed
    pub overall_percent: Option<f32>,      // None when indeterminate; strictly < 100.0 until COMPLETED!

    pub error: Option<FailureInfo>,
    pub timestamp_ms: u64,
}
```

### Rate Smoothing, Indeterminate & Multi-Stage Percentage Policy
1. **EWMA Rate & ETA Smoothing:**
   - Sample interval `dt = 500 ms` inside `ProgressAggregator`.
   - `smoothed_bps = 0.30 * instantaneous_bps + 0.70 * prev_smoothed_bps` (initialized directly on first non-zero sample to avoid slow ramp-up; decays exponentially toward `0` on `>= 2` zero-byte intervals; marks `StageStatus::Stalled` after `10 s` with `0` bytes).
   - **Strict ETA Rule:** `eta_seconds = Some((total - downloaded) / smoothed_bps)` ONLY when `total_bytes.is_some()`, `total > downloaded`, and `smoothed_bps >= 1024 B/s`. Otherwise `eta_seconds = None` (UI renders `"—"` or `"Unknown"`, NEVER `"Infinity"`, `"0s"`, or garbage!).
   - **Strict Unknown-Total Rule:** When `total_bytes.is_none()` (live stream or chunked HTTP without `Content-Length`), `overall_percent = None` — UI renders a striped indeterminate progress bar + transferred bytes + speed (fixes `DownloadTable.tsx`'s misleading static `"0%"`!).
2. **Weighted Multi-Stage Progress (When Muxing/Processing Applies):**
   - For a video + audio + FFmpeg merge task:
     - `DOWNLOADING` (video + audio): `0% -> 90%` (weighted by actual stream byte sizes when known, or `75%` video / `15%` audio when only video size is known).
     - `PROCESSING` (FFmpeg mux/extract via `-progress pipe:1`): `90% -> 97%`.
     - `VERIFYING` (FFprobe): `97% -> 99%`.
     - `FINALIZING` (`MoveFileExW`): `99% -> 99.9%`.
     - `COMPLETED`: **`100.0%`** (emitted strictly AFTER atomic finalization succeeds!).
   - The UI displays BOTH the overall bar AND the explicit stage label (`"Downloading video (72%)"` -> `"Downloading audio (45%)"` -> `"Merging with FFmpeg (60%)"` -> `"Verifying output..."` -> `"Completed"`).

---

## 3. Lag-Safe Event Bus & Authoritative Snapshot Recovery

1. **Fix `src-tauri/src/lib.rs:253,363` Permanent Loop Exit:**
   ```rust
   loop {
       match rx.recv().await {
           Ok(event) => forward_to_frontend(&app_handle, event),
           Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
               tracing::warn!("EventBus lagged by {skipped} events; emitting resync signal");
               let _ = app_handle.emit("tasks-resync-required", skipped);
           }
           Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
       }
   }
   ```
2. **Two-Channel Reliability Guarantee:**
   - **Coalesced Progress Ring:** `ProgressAggregator` emits progress at `<= 4 Hz` per active task (`250 ms`) and batches multi-task summaries for the main table at `1 Hz` (`App.tsx` renders `<= 1 Hz` visible / `0.67 Hz` hidden).
   - **Guaranteed State Transitions:** Terminal/lifecycle transitions (`StateChanged`, `Deleted`, `Failed`, `Completed`) are persisted to SQLite BEFORE broadcasting AND are recoverable via `get_tasks_snapshot()` (`#[tauri::command]`).
3. **Frontend Reconnect / Gap Detection:**
   - `DownloadUIController` tracks `lastSeqByTask: Map<string, number>`. On receiving `"tasks-resync-required"`, opening a progress window, or detecting a `seq` discontinuity on a state transition, it calls `get_tasks_snapshot()` to reconcile with the authoritative Rust state without ever getting stuck on stale progress!
