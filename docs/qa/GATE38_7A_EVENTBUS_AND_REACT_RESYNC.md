# TORI DOWNLOAD MANAGER — GATE 38.7A
# EVENTBUS ARCHITECTURE, GENERATION FENCING & UI STATE RESYNCHRONIZATION

**Document ID:** `GATE38_7A-QA-EVENTBUS`  
**Classification:** Real-Time Synchronization & UI State Architecture  
**Component:** `crates/tdm-core/src/v2/events/`, `ui/src/__tests__/gate38_7_progress_sync.test.tsx`  
**Date:** November 2026  
**Auditor:** TORI Principal Frontend/IPC Architect  

---

## 1. Executive Summary

Legacy download managers frequently suffer from UI synchronization issues: rubber-banding progress bars, delayed completion indicators, stale speed metrics, and missed events during rapid pause/resume cycles.

Gate 38.7 introduced and Gate 38.7A finalized TORI's **Production-Grade EventBus Architecture**, featuring:
1. **Monotonic Sequence Ordering (`seq`):** Every event emitted by the backend carries a strictly incrementing 64-bit integer.
2. **Generation Fencing (`generation`):** Every session transition (pause, resume, retry, restart) increments the task generation; events from superseded generations are discarded at the UI boundary.
3. **Gap Detection & Authoritative Snapshot Resync:** If the frontend detects a sequence gap (`seq > last_seen + 1`), it automatically invokes the Tauri IPC command `get_task_snapshot_v2` to resynchronize without polling.
4. **Moving Window Speed & ETA Smoothing:** Eliminates erratic fluctuations in speed and ETA, enforcing realistic clamping (processing progress clamped to 99.9% until atomic commit).

---

## 2. EventBus Mechanics & Generation Fencing

### 2.1 The Generation Fencing Protocol
When a download is paused and resumed, or when network retry occurs, packets and events from the prior transfer loop might still be in flight. Without fencing, an old progress update could arrive after a resume event, resetting the progress bar to a lower percentage (rubber-banding).

```
Backend Transfer Loop                     Frontend React State Store
====================                     ==========================
Session Gen 1: Progress (10MB, gen=1) ───► Accepted: Progress = 10MB
Session Gen 1: Pause Request
Session Gen 2: Resume (gen=2)         ───► State updated: active, gen=2
Session Gen 1: Stale in-flight (9MB)  ───► REJECTED (event.generation 1 < active.generation 2)
Session Gen 2: Progress (11MB, gen=2) ───► Accepted: Progress = 11MB
```

In the frontend state manager (`ui/src/__tests__/gate38_7_progress_sync.test.tsx`):
```typescript
function handleProgressUpdate(state: TaskState, event: ProgressEvent): TaskState {
  if (event.generation < state.generation) {
    // Stale event from prior session — discard
    return state;
  }
  return {
    ...state,
    generation: event.generation,
    transferredBytes: event.transferredBytes,
    speedBps: event.speedBps,
    etaSeconds: event.etaSeconds,
  };
}
```

### 2.2 Sequence Gap Detection & Snapshot Resynchronization
While Tokio broadcast channels are high-performance and lockless, a slow UI consumer during heavy disk I/O could potentially experience a channel overflow (lagged receiver).
1. Every event carries a monotonically increasing `seq: u64`.
2. When the React listener receives an event where `event.seq > last_seen_seq + 1`:
   - A gap is recorded.
   - The UI immediately dispatches `get_task_snapshot_v2(task_id)`.
   - The authoritative `TaskSnapshotV2` returned by the backend replaces the local state, resetting `last_seen_seq` to `snapshot.last_seq`.
   - The UI recovers full fidelity with zero data loss or user disruption.

---

## 3. Metrics Smoothing & Display Invariants

### 3.1 Moving Window Speed Smoothing
Raw socket transfer rates oscillate wildly due to TCP packet bursts and buffer flushes. TORI implements an exponentially weighted moving average (EWMA) window:
- Instantaneous spikes are smoothed over a 500ms sampling window.
- When transfer stops (e.g. paused or stalled), speed drops gracefully to 0 B/s within 2 measurement intervals rather than freezing at the last recorded speed.

### 3.2 Processing Stage Clamping Invariant
During FFmpeg stream muxing or audio extraction, progress is reported via FFmpeg's `progress` pipe. However, media processing is only complete when:
1. FFmpeg exits with code 0,
2. FFprobe verifies stream integrity and codec conformance, and
3. `SafeFinalizer` commits the file to disk via `MoveFileExW`.

Therefore, the EventBus strictly clamps media processing progress to **maximum 99.9%**. The transition to **100.0%** and `Completed` is exclusively emitted after `SafeFinalizer` successfully commits the final file.

---

## 4. Automated Verification Results

### 4.1 Rust Progress Backend Suites (`gate38_7_progress_tests.rs`)
Executed 39 automated tests covering all event, speed, ETA, and snapshot invariants:
- **Result:** **39 PASSED, 0 FAILED** in 0.06s.
  - `EVT-01` through `EVT-15`: Monotonic sequence ordering, generation fencing, drop recovery.
  - `SPD-01` through `SPD-05`: Speed window smoothing, zero-speed detection.
  - `ETA-01` through `ETA-05`: ETA calculation, infinite ETA handling, completion clamping.
  - `TRP-01` through `TRP-06`: Throughput aggregation.
  - `PRG-01` through `PRG-02`: Stage progress calculation.
  - `SNP-01` through `SNP-02`: Authoritative snapshot serialization.
  - `REC-01` through `REC-04`: Lagged receiver recovery.

### 4.2 React Frontend Vitest Suite (`gate38_7_progress_sync.test.tsx`)
Executed 6 headless UI tests verifying:
- Ingestion of `v2_progress` and `v2_state_changed` events.
- Generation fence discarding of stale events.
- Dynamic resync on sequence gap detection.
- Accurate UI rendering of speed and ETA text strings.
- **Result:** **6 PASSED, 0 FAILED** in 280ms.
