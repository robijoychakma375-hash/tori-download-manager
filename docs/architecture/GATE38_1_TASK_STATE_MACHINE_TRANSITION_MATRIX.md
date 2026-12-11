# TORI Download Manager — Gate 38.1 Task State Machine & Transition Matrix
## 14-Stage Lifecycle · Guard Invariants · Stale-Run Fencing · Legacy Compatibility

- **Gate:** Gate 38.1 — Download System V2 Foundation Implementation
- **Implementation Files:** `crates/tdm-core/src/v2/state.rs`, `crates/tdm-core/src/v2/transition.rs`, `crates/tdm-core/src/v2/task.rs`
- **Test Suite:** `crates/tdm-core/tests/gate38_1_domain_and_state_tests.rs` (`STM-01` .. `STM-10` — `10/10 PASS`)

---

## 1. Exact 14-Stage Vocabulary & Legacy Projection

| # | `TaskStage` | Terminal? | Cancelable? | Crash Reconciliation (`reconcile_after_crash`) | Legacy `v1.0.9` / Companion `v1.0.11` `JobState` |
| :-: | :--- | :---: | :---: | :--- | :--- |
| 1 | `CREATED` | No | Yes | `CANCELED` | `queued` (or `scheduled` if future `scheduled_at`) |
| 2 | `DISCOVERING` | No | Yes | `FAILED` | `queued` (or `scheduled`) |
| 3 | `READY` | No | Yes | `CANCELED` | `queued` (or `scheduled`) |
| 4 | `QUEUED` | No | Yes | `QUEUED` | `queued` (or `scheduled`) |
| 5 | `RESOLVING` | No | Yes | `PAUSED` | `probing` |
| 6 | `DOWNLOADING` | No | Yes | `PAUSED` | `downloading` |
| 7 | `PAUSED` | No | Yes | `PAUSED` | `paused` |
| 8 | `RETRY_WAIT` | No | Yes | `PAUSED` | `downloading` |
| 9 | `PROCESSING` | No | Yes | **`FAILED`** *(never `COMPLETED`)* | `verifying` |
| 10 | `VERIFYING` | No | Yes | **`FAILED`** *(never `COMPLETED`)* | `verifying` |
| 11 | `FINALIZING` | No | No* | **`FAILED`** *(never `COMPLETED`)* | `verifying` |
| 12 | `COMPLETED` | **Yes** | No | `COMPLETED` | `completed` |
| 13 | `FAILED` | **Yes** | No | `FAILED` | `failed` |
| 14 | `CANCELED` | **Yes** | No | `CANCELED` | `cancelled` |

*\*`FINALIZING` performs atomic publication (`MoveFileExW`) and resolves deterministically to `COMPLETED` or `FAILED` rather than mid-rename cancellation.*

---

## 2. Allowed Transition Matrix (`is_edge_allowed` + `validate_transition`)

| From Stage | Allowed Target Stages | Mandatory Guard Invariants |
| :--- | :--- | :--- |
| `CREATED` | `DISCOVERING`, `QUEUED`, `FAILED`, `CANCELED` | `incoming_run_id >= active_run_id` |
| `DISCOVERING` | `READY`, `FAILED`, `CANCELED` | `incoming_run_id >= active_run_id` |
| `READY` | `QUEUED`, `CANCELED` | `incoming_run_id >= active_run_id` |
| `QUEUED` | `RESOLVING`, `PAUSED`, `CANCELED` | `incoming_run_id >= active_run_id` |
| `RESOLVING` | `DOWNLOADING`, `RETRY_WAIT`, `FAILED`, `CANCELED` | `incoming_run_id >= active_run_id` |
| `DOWNLOADING` | `PAUSED`, `RETRY_WAIT`, `PROCESSING`, `VERIFYING`, `FAILED`, `CANCELED` | `-> PAUSED` requires `resume_capability.supports_pause_resume()`; `-> VERIFYING` rejected if `requires_processing == true` |
| `PAUSED` | `QUEUED`, `RESOLVING`, `DOWNLOADING`, `CANCELED` | Resume advances `RunId`; direct `-> DOWNLOADING` requires `ByteExactRange` or `SegmentCheckpoint` |
| `RETRY_WAIT` | `RESOLVING`, `DOWNLOADING`, `PAUSED`, `FAILED`, `CANCELED` | `incoming_run_id >= active_run_id` |
| `PROCESSING` | `VERIFYING`, `FAILED`, `CANCELED` | `incoming_run_id >= active_run_id` |
| `VERIFYING` | `FINALIZING`, `FAILED`, `CANCELED` | `incoming_run_id >= active_run_id` |
| `FINALIZING` | `COMPLETED`, `FAILED` | `-> COMPLETED` requires BOTH `verification_passed == true` AND `output_published == true` (`PrematureCompletion` otherwise) |
| `COMPLETED` | *(none — strictly immutable terminal)* | All outbound transitions rejected |
| `FAILED` | `QUEUED` | Requires `explicit_user_action == true` and monotonically advances `RunId` |
| `CANCELED` | `QUEUED` | Requires `explicit_user_action == true` and monotonically advances `RunId` |

---

## 3. Stale-Run Fencing & Legacy Row Protection

- **Monotonic `RunId`:** Resuming from `PAUSED`, retrying from `FAILED`, or restarting from `CANCELED` atomically increments `RunId` (`run-1 -> run-2`). Any delayed async error/progress callback tagged with an earlier `RunId` fails closed with `V2Error::StaleRunRejected`, eliminating pause/resume/cancel race reactivation (`stm_07_stale_run_rejection`).
- **Historical Failed Rows Protected:** `DownloadTaskV2::from_legacy_job` projects historical `v1.0.9` `JobState::Failed` rows to `TaskStage::Failed` with `ResumeCapability::RestartOnly` and `plan = None` — never reclassifying historical failures as auto-resumable V2 tasks (`stm_08_legacy_state_projection`).
