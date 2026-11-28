# TORI Download Manager — Gate 38.1 Domain Model Implementation
## Core Download System V2 Types · Immutable `TaskPlan` · Structured Failures · Progress Contract

- **Gate:** Gate 38.1 — Download System V2 Foundation Implementation
- **Source Baseline:** `v1.0.9` (`af11fe28dff52aa2028231975da4a4c28e49dd44`, `0` source diff vs `v1.0.9` tag `b60770b`)
- **Isolated Worktree:** `F:\TORI\worktrees\gate38_1-download-system-v2`
- **Branch:** `feature/gate38_1-download-system-v2-foundation`
- **Dependencies Added:** `0` (100% existing workspace crates reused)

---

## 1. Module Layout (`crates/tdm-core/src/v2/`)

| Module | Primary Types & Responsibilities |
| :--- | :--- |
| `v2/mod.rs` | Public re-exports of the V2 foundation API surface (`tdm_core::v2`) |
| `v2/source.rs` | `SourceKind` (9 resource classes), `SourceIdentity`, `UserIntent`, legacy `JobType` projection |
| `v2/capabilities.rs` | `ResumeCapability` (`ByteExactRange`, `SegmentCheckpoint`, `RestartOnly`, `NotSupported`), `SizeAccuracy`, `ResourceSize`, `TransferStrategy`, `ExternalToolRequirement`, `ProcessingStepKind`, `VerificationMethod`, `CollisionPolicy` |
| `v2/format.rs` | `OutputContainer`, `OutputProfile`, `FallbackPolicy`, `FormatSelection`, `OutputPlan`, `validate_stable_format_id` |
| `v2/plan.rs` | Immutable `TaskPlan` (`plan_version = 2`), `TaskPlanDraft`, `PlanRevision`, `RetryPolicy`, strict constructor & deserialization validation |
| `v2/task.rs` | `TaskId`, `TaskDestinationSummary`, `DownloadTaskV2`, `from_plan`, `from_legacy_job` compatibility reader, guarded `transition_to` |
| `v2/state.rs` | 14-stage `TaskStage`, `StageStatus`, monotonic `RunId`, crash-recovery & legacy `JobState` mappings |
| `v2/transition.rs` | `is_edge_allowed`, `validate_transition`, `TransitionGuards`, `TransitionRequest`, `TransitionReceipt` |
| `v2/error.rs` | 18-category `FailureCategory`, auto-redacting `FailureInfo`, `V2Error` (`thiserror`) |
| `v2/progress.rs` | `TaskProgressEventV2` (`event_version = 2`), `ProgressStreamGuard`, safe ETA & `< 100%` pre-completion math |
| `v2/validation.rs` | Allowlisted URL schemes & strict Windows destination/filename/reparse-point validation |
| `v2/security.rs` | `UrlSecurityPolicy`, `PinnedSsrfDnsResolver`, per-hop SSRF redirect policy, `build_secure_http_client`, secret/URL log redaction |

---

## 2. Core Invariants Enforced at Compile & Validation Time

1. **Honest `ResourceSize`:** Represented as a tagged enum (`Exact(u64) | Estimated(u64) | Unknown`), making it structurally impossible to represent an unknown file size as `0` bytes.
2. **Honest `ResumeCapability`:** Explicitly distinguishes RFC 9110 `ByteExactRange` from `SegmentCheckpoint` (yt-dlp/HLS/DASH/BitTorrent), `RestartOnly` (single-stream HTTP / live), and `NotSupported`. `TaskPlan::try_new` rejects claiming `ByteExactRange` for `YtDlpManaged`, `HlsSegmented`, `DashSegmented`, `HttpSingleStream`, or `LiveCapture`.
3. **True Compile-Time & Deserialization Immutability of `TaskPlan`:**
   - All `TaskPlan` fields are private with read-only getters.
   - Annotated with `#[serde(try_from = "TaskPlanDraft", into = "TaskPlanDraft")]` so tampered persisted JSON is re-validated and rejected on load (`dom_07_task_plan_immutability`).
   - Controlled revisions require `TaskPlan::revise(PlanRevision)` producing a brand-new validated `TaskPlan` without mutating the original plan or silently changing quality selections.
   - Rejects embedded credentials (`user:pass@`), disallowed schemes, synthetic UI indices (`idx:*`, `index:*`, `row:*`), CLI flag prefixes (`-*`), missing tool dependencies (`YtDlp`, `Ffmpeg`, `Ffprobe`), incompatible non-transcoded container/codec pairs, invalid concurrency bounds (`1..=strategy.max_supported_connections()`), and `temp_path == final_path`.
4. **Structured Auto-Redacting Failures (`FailureInfo`):** All 18 `FailureCategory` values map to stable `E_V2_*` machine codes; `FailureInfo::new` and `with_context` pass all text through `redact_sensitive_text` automatically.
5. **Typed Progress Contract (`TaskProgressEventV2` + `ProgressStreamGuard`):**
   - Strictly monotonic `seq >= 1` and non-decreasing `timestamp_ms > 0`.
   - Rejects stale `RunId` events (`incoming < active`).
   - Enforces `overall_percent = None` and `eta_seconds = None` for unknown totals (NEVER `0%` or fabricated ETA).
   - Enforces `overall_percent < 100.0` (capped at `99.9%`) in every non-completed stage; `100.0%` is permitted ONLY when `stage == TaskStage::Completed`.
   - Full lag-safe `ProgressAggregator` and UI snapshot-resync remain intentionally deferred to Gate 38.7.

---

## 3. Verification Evidence (`DOM-01..08`, `PRG-01..05`)

All `8/8` domain tests and `5/5` progress-model tests passed in `crates/tdm-core/tests/gate38_1_domain_and_state_tests.rs` (`0` failures, `0` warnings).
