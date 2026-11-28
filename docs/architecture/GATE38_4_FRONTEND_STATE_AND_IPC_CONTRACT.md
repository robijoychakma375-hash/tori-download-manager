# TORI DOWNLOAD MANAGER — GATE 38.4 ARCHITECTURE SPECIFICATION
## Frontend State Machine & Additive IPC Contract

---

## 1. 12-Phase Strict UI State Machine

The React frontend controller (`useAddDownloadV2Controller`) implements a deterministic 12-stage state machine that models the real user flow from empty input to task submission.

```mermaid
stateDiagram-v2
    [*] --> EMPTY
    EMPTY --> URL_EDITING : User types URL
    URL_EDITING --> URL_VALIDATING : Enter / Detect click / Debounce
    URL_VALIDATING --> EMPTY : Invalid URL syntax or dangerous scheme
    URL_VALIDATING --> DISCOVERING : Validated scheme & host
    DISCOVERING --> CANCELED : User clicks Cancel / Presses Escape
    DISCOVERING --> ERROR : Network failure / Tool failure
    DISCOVERING --> DETECTED : DiscoveryResult received
    DETECTED --> REPLANNING : User changes quality / container / filename
    REPLANNING --> READY_TO_SUBMIT : FormatPlanWithCapability returned
    REPLANNING --> SELECTION_UNAVAILABLE : Selected quality not available
    READY_TO_SUBMIT --> SUBMITTING : User clicks Start / Add to Queue
    SUBMITTING --> SUBMITTED : DownloadTask created in SQLite
    SUBMITTED --> [*]
```

### State Definitions
1. `EMPTY`: URL input is empty. All detection and action buttons are disabled.
2. `URL_EDITING`: User is typing. Inline validation is debounced (350ms).
3. `URL_VALIDATING`: Pre-flight classification via `classify_download_input_v2`.
4. `DISCOVERING`: Background probing via `start_discovery_v2` with live status and active cancel token.
5. `CANCELED`: Discovery was aborted by user. Late responses are discarded.
6. `ERROR`: Probing failed. Displays sanitized error message with retry button.
7. `DETECTED`: Authoritative metadata extracted. Initial normalized catalog loaded.
8. `REPLANNING`: Format selection or preference changed; querying `plan_and_assess_v2`.
9. `SELECTION_UNAVAILABLE`: The requested resolution/codec combination is not present in catalog.
10. `READY_TO_SUBMIT`: Selection plan validated and execution capability assessed.
11. `SUBMITTING`: Task submission in flight (`submit_direct_download_v2`).
12. `SUBMITTED`: Task successfully committed to database; modal closes.

---

## 2. Monotonic Generation & Cancellation Safety

To prevent out-of-order promise resolution (e.g. fast URL B resolving after slow URL A, or late metadata overwriting a canceled request), the controller maintains three monotonic generational counters:
- `discoveryGenRef`: Incremented on each new detection cycle. Any completion where `myGen !== discoveryGenRef.current` is silently dropped.
- `planGenRef`: Incremented on each format planning invocation.
- `thumbGenRef`: Incremented on each thumbnail fetch.

### Cancellation Protocol
When the user cancels discovery:
1. UI state transitions immediately to `CANCELED`.
2. Controller invokes `cancel_discovery_v2(requestId)` over IPC.
3. In-flight Rust tokio task is signaled via its `CancellationToken`.
4. Any response that arrives later is ignored because the generation has moved forward.

---

## 3. Additive Tauri IPC Command Contract

| Command | Request Type | Response Type | Description |
| :--- | :--- | :--- | :--- |
| `classify_download_input_v2` | `{ url: String }` | `ValidatedDownloadInput` | Pure syntax and security validation. Rejects SSRF, UNC, file:, javascript:. |
| `start_discovery_v2` | `StartDiscoveryV2Request` | `DiscoveryResult` | Media probing via yt-dlp / HTTP range probe with bounded timeouts. |
| `cancel_discovery_v2` | `{ request_id: String }` | `bool` | Cancels in-flight discovery task. |
| `probe_tool_capabilities_v2` | None | `ToolCapabilitiesSnapshot` | Queries bundled & managed FFmpeg/yt-dlp trust status and encoders. |
| `build_format_catalog_v2` | `DiscoveryResult` | `NormalizedFormatCatalog` | Builds normalized multi-stream catalog in Rust. |
| `plan_format_selection_v2` | `Catalog, Request` | `SelectionPlanResult` | Deterministic format ranking and container selection. |
| `evaluate_execution_capability_v2`| `Catalog, Request, Tools` | `RuntimeExecutionAssessment` | Evaluates if current runtime can execute the plan. |
| `plan_and_assess_v2` | `Catalog, Request` | `FormatPlanWithCapability` | Combined format planning and execution capability evaluation. |
| `submit_direct_download_v2` | `SubmitDirectDownloadRequest` | `DownloadJob` | Submits validated direct HTTP download to active engine. |
| `fetch_safe_thumbnail_v2` | `{ url: String }` | `Option<String>` | Hardened SSRF-checked raster image fetch, returns base64 data URI. |
