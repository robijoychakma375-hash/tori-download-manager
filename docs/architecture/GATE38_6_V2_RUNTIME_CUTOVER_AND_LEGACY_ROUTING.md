# TORI DOWNLOAD MANAGER — ARCHITECTURE SPECIFICATION
## Download System V2 Runtime Cutover & Legacy Routing

**DOCUMENT IDENTIFIER:** TORI-GATE-38-6-ARCH-006  
**MODULE:** `crates/tdm-core/src/engine/manager.rs`, `planner.rs`, & `coordinator.rs`  
**SUBSYSTEM:** Unified Task Router, Execution Capabilities & Backward Compatibility  

---

### 1. Purpose & Cutover Strategy

Gate 38.6 represents the production cutover point where Download System V2 becomes an active execution runtime within `DownloadManager`.

The core architectural requirement is **Zero Behavioral Regression**:
- New V2 download requests with a validated `TaskPlan` must route through the modern Tokio-based V2 pipeline (`v2_media_processing_engine`).
- All existing v1.0.9 downloads, active browser companion requests, and legacy HTTP tasks must continue executing through their existing channels without alteration.

---

### 2. Runtime Execution Assessment (`DownloadTaskPlanner`)

In Gates 38.3 and 38.4, video remuxing and audio extraction plans were marked `RequiresFutureEngine` pointing to Gate 38.6. In Gate 38.6, `assess_runtime_execution_capability` activates these profiles:

```rust
match task.output_profile() {
    OutputProfile::AudioExtract => {
        RuntimeExecutionAssessment {
            capability: if is_scheduled {
                RuntimeExecutionCapability::QueueableForSupportedRuntime
            } else {
                RuntimeExecutionCapability::ExecutableNow
            },
            can_start_now: !is_scheduled,
            can_queue: true,
            can_schedule: true,
            supports_custom_connections: false,
            max_supported_connections: 1,
            runtime_adapter: Some("v2_media_processing_engine".to_string()),
            target_gate: None,
            missing_tools: Vec::new(),
            reason: "Validated audio extraction plan is executable now with verified FFmpeg audio conversion.".to_string(),
        }
    }
    OutputProfile::Video => {
        RuntimeExecutionAssessment {
            capability: if is_scheduled {
                RuntimeExecutionCapability::QueueableForSupportedRuntime
            } else {
                RuntimeExecutionCapability::ExecutableNow
            },
            can_start_now: !is_scheduled,
            can_queue: true,
            can_schedule: true,
            supports_custom_connections: supports_multi,
            max_supported_connections: max_conns,
            runtime_adapter: Some("v2_media_processing_engine".to_string()),
            target_gate: None,
            missing_tools: Vec::new(),
            reason: "Validated video format plan is executable now with verified stream remuxing and FFprobe integrity check.".to_string(),
        }
    }
    OutputProfile::LiveCapture => {
        RuntimeExecutionAssessment {
            capability: RuntimeExecutionCapability::RequiresFutureEngine,
            target_gate: Some("Gate 38.7".to_string()),
            /* gated until Gate 38.7 */
        }
    }
}
```

---

### 3. Unified Dispatcher in `DownloadManager`

Inside `crates/tdm-core/src/engine/manager.rs`, `start_job_internal` inspects the task configuration:

```
DownloadManager::start_job_internal(id)
       │
       ├── Has task_v2.plan? ──┐
       │                       │ (YES)
       │                       ▼
       │               [ run_v2_task ]
       │                       │
       │                       ├── Direct HTTP? ──> TransferCoordinator::execute_direct_transfer
       │                       └── Media Plan?  ──> MediaProcessingPipeline::execute
       │
       └── (NO) ───────────────▼
                               [ run_download_task ] (Legacy Engine v1.0.9)
```

#### 3.1 V2 Task Execution Flow (`run_v2_task`)
1. Resolves input files and destination paths from the `TaskPlan`.
2. Translates plan options into a strongly typed `ProcessingJobSpec`.
3. Passes cancellation tokens and progress listeners into `MediaProcessingPipeline::execute`.
4. Emits V2 domain events (`ProcessingStarted`, `ProgressSnapshot`, `StepCompleted`, `TaskCompleted`) to the UI EventBus.

#### 3.2 Legacy Task Execution Flow (`run_download_task`)
- If no V2 plan is attached, execution falls through directly to the original v1.0.9 chunk scheduler, HTTP client, and disk writer.
- Existing legacy unit tests, multisite resolvers, and browser extension jobs execute exactly as they did in v1.0.9.
