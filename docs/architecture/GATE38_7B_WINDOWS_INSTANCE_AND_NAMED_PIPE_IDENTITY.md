# GATE 38.7B — WINDOWS INSTANCE AND NAMED PIPE IDENTITY SPECIFICATION

**Document Identifier:** ARCH-38.7B-02  
**Category:** Windows Systems Engineering  
**Components:** Win32 Named Pipes, Win32 Mutexes, Tauri Context & IPC  
**Status:** Approved & Implemented  

---

## 1. Overview of Windows Desktop Concurrency Controls

TORI Download Manager on Windows uses two primary operating system mechanisms to enforce single-instance execution and inter-process communication:
1. **Win32 Named Mutexes:** Enforced via `tauri-plugin-single-instance`.
2. **Win32 Named Pipes:** Asynchronous duplex IPC pipes between the desktop engine, the Chrome native host companion, and secondary desktop instances.

---

## 2. Dynamic Tauri Context Identifier Injection

In Tauri v2, `tauri-plugin-single-instance` constructs the Win32 Mutex and hidden window names based on `app.config().identifier`:
```rust
// Internally in tauri-plugin-single-instance on Windows:
let mutex_name = format!("{}-sim", app_id);
let window_name = format!("{}-siw", app_id);
```

### The Static Context Problem
Previously, `tauri.conf.json` statically set:
```json
{
  "identifier": "com.tori.downloadmanager"
}
```
When `tauri::Builder::default().build(tauri::generate_context!())` executed, the single-instance plugin initialized using `com.tori.downloadmanager-sim`, instantly conflicting with production v1.0.9.

### The Dynamic Ingestion Solution
In Gate 38.7B, `src-tauri/src/lib.rs` modifies the context before calling `.build()`:
```rust
let isolation = IsolationConfig::resolve().expect("Failed to resolve isolation config");

// Export environment variables for child threads & plugins
if isolation.is_isolated {
    std::env::set_var("TORI_IPC_PIPE", &isolation.ipc_pipe_name);
    std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &isolation.webview2_dir);
    std::env::set_var("TORI_DOWNLOADS_DIR", &isolation.downloads_dir);
}

// Dynamically mutate Tauri app context identifier before build
.build({
    let mut ctx = tauri::generate_context!();
    if isolation.is_isolated {
        ctx.config_mut().identifier = isolation.app_identifier.clone();
    }
    ctx
})
```
This guarantees that `tauri-plugin-single-instance` initializes mutexes and windows namespaced to `com.tori.downloadmanager.qa.{profile_id}-sim`, allowing full single-instance semantics *within* that QA profile without interfering with production.

---

## 3. Named Pipe IPC Lifecycle

### 3.1 Primary Instance Startup Sequence
1. `IsolationConfig::resolve()` resolves the active pipe name.
2. The initial check for an existing pipe server queries `isolation.ipc_pipe_name`.
3. If no server exists, the process continues as the primary instance.
4. `tdm_native_host::ipc::run_ipc_server` spawns with `ServerOptions::new().first_pipe_instance(true)`.
5. The pipe server enters an asynchronous listen loop, accepting incoming connections and processing `NativeMessage` requests.

### 3.2 Secondary Instance Handoff Sequence
1. Secondary process starts with identical `TORI_QA_PROFILE`.
2. Initial pipe check successfully connects to `isolation.ipc_pipe_name`.
3. Sends `NativeMessage { action: "show_window", .. }`.
4. Receives response, logs event, and exits immediately.
5. Primary instance receives event on EventBus and unminimizes/focuses the window.

---

## 4. Empirical System Validation

Verified during Gate 38.7B execution using live Win32 API queries:
- Active production pipe: `\\.\pipe\tori-download-manager-ipc` (PID 10109, Status: LISTENING)
- Active QA pipe: `\\.\pipe\tori-qa-gate38_7b-ipc` (PID 23640, Status: LISTENING)
- Production mutex: `com.tori.downloadmanager-sim` (Owned by PID 10109)
- QA mutex: `com.tori.downloadmanager.qa.gate38_7b-sim` (Owned by PID 23640)
- Both processes ran concurrently without cross-talk or lock contention.
