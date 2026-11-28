# TORI DOWNLOAD MANAGER — GATE 38.4 CAPABILITY BOUNDARY
## Queue, Scheduler & Runtime Execution Capability Boundary

---

## 1. Authoritative Runtime Execution Capability Gating

A critical architectural principle of TORI Download System V2 is **strict honesty regarding current execution capabilities**. 

In previous versions, UI elements could trigger operations that the underlying download worker or processing pipeline was not yet equipped to complete, leading to silent failures or corrupted output.

Gate 38.4 introduces the Rust-driven `RuntimeExecutionCapability` assessment:

```rust
pub enum RuntimeExecutionCapability {
    /// Can be downloaded and executed immediately by the current active engine.
    ExecutableNow,
    /// Direct transfer can be queued or scheduled for future activation.
    QueueableForSupportedRuntime,
    /// Valid format plan produced, but actual segmented transfer or FFmpeg
    /// processing requires future engine gates (Gate 38.5 / Gate 38.6).
    RequiresFutureEngine {
        required_gate: String,
        reason: String,
    },
    /// Requires external tool that is missing or untrusted.
    RequiresTool {
        tool_name: String,
        action_required: String,
    },
    /// Format or source combination is permanently unsupported.
    Unsupported {
        reason: String,
    },
}
```

---

## 2. Capability Mapping Matrix

| Resource Type | Selected Plan | Capability Status | Start Download Button | Add to Queue Button | Explanation |
| :--- | :--- | :--- | :---: | :---: | :--- |
| Direct HTTP File | DirectFile (1-32 conns) | `EXECUTABLE_NOW` | **ENABLED** | **ENABLED** | Executes via `create_download_v2_direct`. |
| Direct HTTP File | Scheduled for future | `QUEUEABLE_FOR_SUPPORTED_RUNTIME` | Disabled | **ENABLED** | Queued with schedule timestamp. |
| YouTube Video | MuxStreamCopy (Video+Audio) | `REQUIRES_FUTURE_ENGINE` | **DISABLED** | **DISABLED** | "Gate 38.6 required: FFmpeg muxing". |
| YouTube Audio | ExtractAudio (MP3/FLAC) | `REQUIRES_FUTURE_ENGINE` | **DISABLED** | **DISABLED** | "Gate 38.6 required: Audio extraction". |
| HLS / DASH Stream| Segmented stream copy | `REQUIRES_FUTURE_ENGINE` | **DISABLED** | **DISABLED** | "Gate 38.5 required: Segmented transfer".|
| Untrusted Tool | Bundled tool missing/bad SHA | `REQUIRES_TOOL` | **DISABLED** | **DISABLED** | "Missing or invalid tool dependency". |
| Invalid Combination| Incompatible codecs/container| `UNSUPPORTED` | **DISABLED** | **DISABLED** | "Incompatible container or codecs". |

---

## 3. Queue & Scheduling Integration

### Parallel Connections Wiring
For direct HTTP transfers, the user can configure parallel connections from 1 up to 32 via an accessible range slider.
- Value is validated against server capabilities (if `Accept-Ranges: bytes` is false, connections are clamped to 1).
- Per-download connection limit is persisted into SQLite via `job_max_connections:<id>`.
- Preserves global engine concurrency limits (`ConcurrencyGovernor`).

### Scheduling Replacement (`RescheduleModal`)
In legacy TORI Desktop, download rescheduling invoked JavaScript's `window.prompt()`, which provided no date validation, failed under screen readers, and allowed arbitrary strings to be entered.

Gate 38.4 introduces `RescheduleModal`:
1. Native modal `<dialog>` accessible via keyboard.
2. Standard HTML5 date (`<input type="date">`) and time (`<input type="time">`) pickers.
3. Client-side future-time validation (`scheduled.getTime() > Date.now()`).
4. Re-schedules active job in SQLite via `reschedule_download` without touching historical database records.
