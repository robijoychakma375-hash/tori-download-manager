# TORI DOWNLOAD MANAGER — ARCHITECTURE SPECIFICATION
## FFmpeg Process Supervision & Windows Job Object Architecture

**DOCUMENT IDENTIFIER:** TORI-GATE-38-6-ARCH-001  
**MODULE:** `crates/tdm-core/src/v2/processing/supervisor.rs` & `executor.rs`  
**SUBSYSTEM:** Process Tree Supervision, Pipe Flow Control & Diagnostics  

---

### 1. Architectural Mission

Media processing applications that execute external binary dependencies like FFmpeg face significant stability challenges on Windows:
1. **Orphaned Processes:** When a desktop application crashes, is killed via Task Manager, or exits abnormally, child FFmpeg processes continue running indefinitely, consuming 100% CPU and holding file locks on output files.
2. **Pipe Deadlocks:** Standard OS pipes have small buffers (typically 4 KiB to 64 KiB). If FFmpeg writes high volumes of progress or debug data to `stdout`/`stderr` and the parent application fails to drain both simultaneously, the child blocks forever.
3. **Unbounded Memory Consumption:** Capturing FFmpeg logs during long conversions can exhaust system RAM if buffers grow unchecked.

The Gate 38.6 architecture solves all three failure modes with zero third-party C-bindings or runtime dependencies beyond Windows NT kernel APIs and Tokio.

---

### 2. Windows Job Object Subsystem (`WinJobObject`)

Windows Job Objects provide operating-system level process grouping and resource management.

```
+-------------------------------------------------------+
| TORI Process (Parent)                                 |
|                                                       |
|  ProcessSupervisor                                    |
|   └── WinJobObject (RAII Handle)                      |
|        │                                              |
|        │  Win32: AssignProcessToJobObject             |
|        ▼                                              |
|  +-------------------------------------------------+  |
|  | Windows Job Object                              |  |
|  | Limit: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE       |  |
|  |                                                 |  |
|  |   [ FFmpeg Child Process ]                      |  |
|  |        └── [ Potential Sub-children ]           |  |
|  +-------------------------------------------------+  |
+-------------------------------------------------------+
            │ (Parent dies, crashes, or drops handle)
            ▼
    Kernel unconditionally terminates entire Job Object tree
```

#### 2.1 Limit Configuration
When `WinJobObject::new()` creates a job via `CreateJobObjectW`, it immediately applies `SetInformationJobObject`:

```rust
let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
SetInformationJobObject(
    job_handle,
    JobObjectExtendedLimitInformation,
    &info as *const _ as *const std::ffi::c_void,
    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
);
```

#### 2.2 Process Assignment
Before starting I/O draining, the newly spawned `tokio::process::Child` process handle is assigned to the Job Object via `AssignProcessToJobObject`. If assignment fails, the child is immediately terminated to guarantee that no unmonitored process ever executes.

#### 2.3 Explicit Tree Termination
When a user cancels a download or a timeout fires, `ProcessSupervisor::terminate_tree()` invokes `TerminateJobObject(handle, 1)`. Unlike `child.kill()`, which only terminates the top-level process, `TerminateJobObject` atomically kills every child, grandchild, and thread associated with the Job Object.

---

### 3. Bounded Asynchronous I/O Pipeline (`FFmpegExecutor`)

FFmpeg writes two streams:
- `stdout`: Machine-readable key/value progress stream (`-progress pipe:1`).
- `stderr`: Human-readable diagnostics, warnings, and error messages.

#### 3.1 Non-Blocking Concurrent Draining
`FFmpegExecutor::execute` reads both pipes concurrently using `tokio::io::AsyncBufReadExt::lines` inside `tokio::select!`:

```rust
loop {
    tokio::select! {
        stdout_res = stdout_lines.next_line() => {
            match stdout_res {
                Ok(Some(line)) => {
                    if progress.update_from_line(&line) {
                        on_progress(&progress);
                    }
                }
                Ok(None) => stdout_closed = true,
                Err(e) => { /* handle read error */ }
            }
        }
        stderr_res = stderr_lines.next_line() => {
            match stderr_res {
                Ok(Some(line)) => {
                    diagnostic_buffer.push_line(line);
                }
                Ok(None) => stderr_closed = true,
                Err(e) => { /* handle read error */ }
            }
        }
        _ = cancel_token.cancelled() => {
            supervisor.terminate_tree()?;
            return Err(V2Error::ProcessingCancelled);
        }
        _ = &mut timeout_sleep => {
            supervisor.terminate_tree()?;
            return Err(V2Error::ProcessingError("FFmpeg execution timed out".into()));
        }
    }
    if stdout_closed && stderr_closed {
        break;
    }
}
```

Because both pipes are polled concurrently, neither pipe can fill up and block FFmpeg.

---

### 4. Memory-Safe Diagnostic Buffer (`DiagnosticBuffer`)

To prevent memory exhaustion during hours-long remuxing or high-verbosity debug outputs, `DiagnosticBuffer` applies dual bounds:
1. **Maximum Lines:** `MAX_STDERR_DIAGNOSTIC_LINES = 1,000`
2. **Maximum Bytes:** `MAX_STDERR_DIAGNOSTIC_BYTES = 65,536` (64 KiB)

When limits are exceeded, older lines are popped from the front of the ring buffer (`VecDeque<String>`), ensuring that when an error occurs, the summary contains the most recent diagnostic context leading up to the failure.
