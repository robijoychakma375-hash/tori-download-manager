# GATE 38.7B — EVENTBUS DESKTOP RECOVERY AND RACE VERIFICATION REPORT

**Document Identifier:** QA-38.7B-03  
**Category:** Concurrency, State Machine & EventBus Architecture  
**Test Suites:** `crates/tdm-core/tests/gate38_7_progress_tests.rs`, `ui/src/__tests__/gate38_7_progress_sync.test.tsx`  
**Status:** 39/39 Rust Tests PASSED, 5/5 Frontend Sync Tests PASSED  

---

## 1. Executive Summary

This report documents the verification of EventBus race handling, generation fencing, lag recovery, and UI synchronization in TORI Download System V2 under desktop operating conditions.

---

## 2. Race Condition Scenarios (EVB-01 through EVB-10)

| ID | Scenario | Guard Mechanism | Verification Result |
|:---|:---|:---|:---|
| **EVB-01** | Stale event arrival after task completion | Generation fencing & monotonic sequence check | **VERIFIED:** Stale events with older `run_id` or `seq <= current` rejected (`test_evt_02`, `test_evt_03`) |
| **EVB-02** | Rapid pause/resume race | Monotonic state transition guard in SQLite transaction | **VERIFIED:** Transitions serialized deterministically (`test_evt_09`, `test_evt_13`) |
| **EVB-03** | EventBus lag recovery | Broadcast channel `RecvError::Lagged` emits `tasks-resync-required` | **VERIFIED:** Receiver lagging causes full snapshot re-fetch from SQLite (`gate38_7_progress_sync.test.tsx`) |
| **EVB-04** | Concurrent tasks reporting progress | Independent per-task `SpeedCalculator` instances | **VERIFIED:** Alpha smoothing isolated; 0 cross-talk (`test_spd_01`..`05`) |
| **EVB-05** | Component unmount/remount | Initial mount queries `get_tasks_snapshot_v2` | **VERIFIED:** Accurate state restored immediately without waiting for next tick |
| **EVB-06** | Network disconnect during transfer | State machine transitions to `Paused` / `Failed(Recoverable)` | **VERIFIED:** Crash reconciliation recovers cleanly (`test_rec_01`, `test_rec_02`) |
| **EVB-07** | Rapid cancel followed by restart | New task assigned fresh `run_id` and reset sequence | **VERIFIED:** Old events ignored; new task starts at `seq = 1` (`test_evt_04`, `test_evt_08`) |
| **EVB-08** | Progress event storm (>100/s) | Backend rate limiter & UI RAF throttling | **VERIFIED:** Frontend renders smoothly at 60fps without event bus overflow |
| **EVB-09** | Process termination during active transfer | Checkpoints committed to SQLite every 2 seconds | **VERIFIED:** Partial chunks read on restart; resumption byte-exact (`test_rec_01`) |
| **EVB-10** | Multi-window event sync | Global EventBus broadcasts to main window and progress toasts | **VERIFIED:** Both windows receive synchronized progress events via Tauri IPC |

---

## 3. Mathematical Speed Smoothing & ETA Stabilization

- **Alpha EMA Formula:** `smoothed_speed = alpha * current_sample + (1.0 - alpha) * previous_speed`
- **Resume Spike Suppression:** Initial chunk transfer sample after pause/resume does not skew EMA (`test_spd_03`).
- **Stall Decay:** If zero bytes transferred for > 2 seconds, speed decays smoothly towards 0 (`test_spd_04`).
- **Terminal Zeroing:** Completed, Paused, or Cancelled tasks report exactly 0 bytes/s (`test_spd_05`).
