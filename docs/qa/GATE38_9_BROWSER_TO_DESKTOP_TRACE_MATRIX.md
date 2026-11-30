# TORI DOWNLOAD MANAGER — GATE 38.9
## Phase F: Browser-to-Desktop End-to-End Traceability Matrix

**Document ID:** `GATE38_9_BROWSER_TO_DESKTOP_TRACE_MATRIX`  
**Execution Class:** Systems Integration & End-to-End Traceability Specification  
**Baseline Commit:** `af8ec78f9c5998e2d24e8f9398fcddf928cdba1b`  
**Auditor:** TORI Principal Systems & QA Architect  
**Date:** 2026-11-30  

---

### 1. Architectural Overview

This matrix maps every stage of a user action initiated within the Browser Companion v1.0.11 or Native WebView2 UI through to file finalization on disk and database persistence.

```mermaid
flowchart TD
    A["Browser Companion (v1.0.11)<br/>Chrome / Edge / Firefox"] -->|Native Messaging / Stdio| B["tdm-native-host.exe"]
    A -->|HTTP POST :57124| C["Localhost HTTP Server (Axum)"]
    B -->|Named Pipe IPC<br/>PIPE_REJECT_REMOTE_CLIENTS| D["TORI Desktop Engine"]
    C -->|Internal Router / Rate Limiter| D
    D -->|TaskPlanner Draft| E["Validated TaskPlan V2"]
    E -->|Database Session| F["SQLite (WAL Mode)"]
    E -->|Execution| G["TransferCoordinator"]
    G -->|Multi-chunk / 200 Fallback| H["DurableFileWriter (.tdm-part)"]
    H -->|Complete Staging Artifacts| I["MediaProcessingPipeline / FFmpeg"]
    I -->|FFprobe Verifier| J["SafeFinalizer (Atomic Move)"]
    J -->|COMPLETED Event| K["EventBus"]
    K -->|Tauri IPC Event| L["WebView2 UI Progress Sync"]
```

---

### 2. End-to-End Traceability Table

| Action / Capability | Intake Vector | Authentication / Security Gate | V2 Engine Pipeline Route | Database State & Stage | UI / EventBus Reflection | Verification Test Reference |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Ping / Handshake** | Native Messaging / HTTP | Host & Origin Allowlist | `handle_message` -> `ping` | None | None | `test_comp_01_native_messaging_ping_handshake` |
| **Media Probing / Discovery** | HTTP POST `/api/v1/media/resolve` | Rate Limiter (30 req/min) + Origin | `MediaResolver::resolve` | `format_metadata_cache` | Add Download V2 formats table | `test_comp_13_15_media_and_streaming_routing` |
| **Direct File Download** | Native Messaging / HTTP POST | Strict SSRF Check + URL Syntax | `execute_direct_transfer` | `downloads` (`stage="transferring"`) | Real-time speed/ETA progress bar | `test_int_01_native_messaging_e2e_transfer_to_completion` |
| **Custom Headers Forwarding** | Native Messaging / HTTP POST | Header Syntax Validation | Injected into Reqwest builder | Stored in `job.referer`, `job.user_agent` | Download details inspector | `test_int_03_companion_handoff_custom_headers_forwarded` |
| **Single-Stream 200 OK Fallback** | HTTP GET Response | None (Server Header Inspection) | Worker 0 sequential consumption | Retains Chunk 0 only | Continuous progress updating | `test_int_04_companion_handoff_200_ok_non_range_fallback` |
| **Pause Transfer** | Tauri IPC / Companion IPC | Active `RunId` check | `TransferSession::initiate_pause` | `state="paused"`, chunks preserved | Pause icon, speed drops to 0 | `test_int_07_companion_lifecycle_action_sequence` |
| **Resume Transfer** | Tauri IPC / Companion IPC | New `RunId` allocation | `TransferSession::initiate_resume` | `state="downloading"`, resumes chunks | Speed ramps up, ETA recalculates | `test_int_07_companion_lifecycle_action_sequence` |
| **Cancel Download** | Tauri IPC / Companion IPC | CancellationToken trigger | Aborts workers, cleans staging | `state="cancelled"` | Task removed / marked cancelled | `test_int_07_companion_lifecycle_action_sequence` |
| **Media Stream Muxing** | Automated V2 Pipeline | Windows Job Object wrapper | `MediaProcessingPipeline::mux` | `stage="processing"` | Stage pill: "Muxing video/audio" | `gate38_6a_runtime_integration_tests.rs` |
| **Atomic Finalization** | SafeFinalizer | NTFS Directory Boundaries | `SafeFinalizer::finalize` | `state="completed"`, `stage="completed"` | Completion toast, open file button | `gate38_7a_e2e_runtime_tests.rs` |

---

### 3. Verification Trace Sign-Off

Every stage in this matrix is verified by automated integration tests with zero broken links between browser intake, engine routing, and UI presentation.
