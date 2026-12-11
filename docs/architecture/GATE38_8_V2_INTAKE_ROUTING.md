# GATE 38.8 — ARCHITECTURAL SPECIFICATION
## V2 Intake Routing, TaskPlan Persistence & Multi-Chunk Engine Wiring

**Status:** Authoritative Implementation Guide  
**Layer:** Intake & Core Coordination  
**Affected Crates:** `tdm-native-host`, `tdm-core`  

---

### 1. Architectural Mission

Before Gate 38.8, downloads initiated via the Browser Companion (either Native Messaging or Localhost HTTP API) were processed purely through the legacy v1.0.9 single-stream transfer mechanism, leaving the Download System V2 transfer coordinator and multi-chunk engine disconnected from browser intake.

Gate 38.8 establishes the authoritative intake bridge: every direct HTTP/HTTPS download entering via `tdm-native-host` is classified, assigned a durable V2 `TaskPlan`, persisted into `task_v2`, and routed to the V2 `TransferCoordinator`.

---

### 2. End-to-End Intake Flow Diagram

```
[Browser Companion v1.0.11]
         |
         | (Native Messaging JSON / HTTP POST)
         v
[tdm-native-host]
         |
         |-- 1. Validate & Classify URL (SSRF & Protocol)
         |-- 2. Validate Destination & Sanitize Paths
         |-- 3. Sanitize Headers (Referer & User-Agent)
         v
[DownloadManager::create_or_coalesce_download_inner]
         |
         |-- 4. Coalesce / Deduplicate against Active Jobs
         |-- 5. Probe Content-Length & Range Capabilities
         |-- 6. Insert legacy `job` record into SQLite
         |-- 7. Synthesize V2 `TaskPlan` (DirectHttp / DirectFile)
         |-- 8. Persist `task_v2` record with JSON TaskPlan
         v
[DownloadManager::start_job_internal]
         |
         |-- 9. Check for existing `task_v2` record
         |-- 10. Route to V2 `TransferCoordinator::execute_direct_transfer`
         v
[TransferCoordinator]
         |-- 11. Read job referer & user-agent from SQLite
         |-- 12. Partition file into multi-chunk slices (ChunkScheduler)
         |-- 13. Concurrently fetch slices via bounded HTTP client
         |-- 14. Fallback to single stream if server returns 200 OK
         v
[SafeFinalizer]
         |-- 15. Verify SHA-256 payload integrity
         |-- 16. Atomic publication via MoveFileExW
         |-- 17. Transition task stage to COMPLETED in SQLite
```

---

### 3. V2 TaskPlan Synthesis Algorithm

When a companion download request is approved, `persist_direct_http_v2_plan` in `crates/tdm-core/src/engine/manager.rs` synthesizes the `TaskPlan`:

```rust
let output_plan = OutputPlan {
    destination_root: dest_dir,
    final_filename: job.filename.clone(),
    temporary_part_path: part_path,
    staging_directory: None,
    collision_policy: CollisionPolicy::AutoRename,
    required_space_bytes: total_bytes,
};

let direct_plan = DirectHttpPlan {
    source_url: job.url.clone(),
    final_resolved_url: job.url.clone(),
    http_method: "GET".to_string(),
    request_headers: HashMap::new(),
    total_bytes: Some(total_bytes),
    range_capability,
    etag: job.etag.clone(),
    last_modified: job.last_modified.clone(),
    content_type: job.mime_type.clone(),
    auth_credentials: None,
};

let task_plan = TaskPlan::DirectHttp(direct_plan, output_plan);
```

#### Durability Invariant
The `TaskPlan` is serialized to JSON and persisted within the same database transaction boundary before the transfer coordinator is spawned. If the application crashes immediately after intake, the restart recovery reconciler reconstructs the task directly from `task_v2`.

---

### 4. Dynamic Handling of HTTP 200 OK vs 206 Partial Content

Servers advertising `Accept-Ranges: bytes` occasionally ignore Range headers and return `200 OK` with the full file content. 

In Gate 38.8, the V2 engine implements an RFC 9110 compliant single-stream cutover:
1. When secondary workers (offset > 0) receive `200 OK`, they terminate cleanly without writing to disk.
2. Worker 0 notices the `200 OK` status and invokes `scheduler.handle_200_full_stream(written_bytes, is_complete)`:
   - Expands Chunk 0 bounds from `[0, slice_end]` to `[0, total_bytes - 1]`.
   - Collapses the active scheduler chunk queue, pruning chunks 1..N.
   - Streams the entire response body directly into byte offset 0.
3. This prevents file corruption, avoids lock contention, and satisfies chunk invariant assertions.

---

### 5. Custom Header Propagation (Referer & User-Agent)

Protected media portals and CDN downloads often require the browser's original `Referer` and `User-Agent`.
1. The Companion transmits `referer` and `user_agent` in the intake payload.
2. `tdm-native-host` sanitizes these headers:
   - Referer is validated against RFC 9110 `strict-origin-when-cross-origin` rules (e.g. dropping on HTTPS->HTTP downgrade).
   - User-Agent is stripped of CRLF and control characters.
3. Headers are recorded in the SQLite `job` table.
4. When `TransferCoordinator::execute_direct_transfer` initializes outbound HTTP requests, it queries SQLite via `self.db.get_job(session.task_id())` and adds:
   ```rust
   if let Some(ref ref_header) = job.referer {
       req = req.header(header::REFERER, ref_header.as_str());
   }
   if let Some(ref ua_header) = job.user_agent {
       req = req.header(header::USER_AGENT, ua_header.as_str());
   }
   ```
5. All concurrent chunk slices inherit these headers, ensuring uniform authentication across the entire transfer.
