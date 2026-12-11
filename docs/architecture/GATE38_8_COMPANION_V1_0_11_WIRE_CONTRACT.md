# GATE 38.8 — ARCHITECTURAL SPECIFICATION
## Browser Companion v1.0.11 Wire Contract & Transport Protocol Specification

**Status:** Authoritative & Frozen  
**Published Companion Version:** v1.0.11  
**Supported Browser Targets:** Google Chrome (MV3), Microsoft Edge (MV3), Mozilla Firefox (MV2)  

---

### 1. Architectural Role

The Browser Companion extension serves as the browser-side download detection, classification, and intake sensor for TORI. Because Companion v1.0.11 is already published to the Chrome Web Store, Edge Add-ons catalog, and Mozilla AMO, its wire protocol and behavior are immutable. The TORI native host backend (`tdm-native-host`) must conform to the extension's expectations without requiring modifications to the browser extension source code.

---

### 2. Transport Mechanisms

The Companion communicates with TORI via two complementary transport channels:
1. **Native Messaging (Primary):** Chrome/Edge/Firefox spawn `tdm-native-host.exe` via stdin/stdout length-prefixed JSON framing.
2. **Localhost HTTP API (Secondary / Fallback):** Companion pairs with the background HTTP server listening on `127.0.0.1:6800-6815` using token authentication (`X-Tori-Token`) and Server-Sent Events (SSE).

---

### 3. Native Messaging Framing Specification

Per the Chrome/WebExtensions Native Messaging specification:
- Each message is serialized as UTF-8 encoded JSON.
- Messages are prefixed by a 32-bit unsigned integer (4 bytes, little-endian) representing the length of the JSON string.
- Maximum message size is strictly capped at 1,048,576 bytes (1 MB) to prevent out-of-memory denial-of-service conditions.

#### Framing Layout
```
+-----------------------------------+-----------------------------------+
| Length (4 bytes, little-endian)   | JSON Payload (UTF-8, Length bytes)|
+-----------------------------------+-----------------------------------+
```

---

### 4. Native Messaging Action Schema Matrix

#### 4.1 `ping`
- **Request:**
  ```json
  { "action": "ping" }
  ```
- **Response:**
  ```json
  {
    "status": "ok",
    "action": "ping",
    "version": "1.0.9",
    "protocol_version": 2,
    "capabilities": ["direct_http_v2", "segmented_v2", "media_processing_v2", "progress_v2"]
  }
  ```

#### 4.2 `detect`
- **Request:**
  ```json
  { "action": "detect" }
  ```
- **Response:**
  ```json
  {
    "status": "ok",
    "action": "detect",
    "version": "1.0.9",
    "protocol_version": 2
  }
  ```

#### 4.3 `start_download`
- **Request:**
  ```json
  {
    "action": "start_download",
    "url": "https://example.com/asset.iso",
    "filename": "asset.iso",
    "destination": "D:\\Downloads",
    "priority": "high",
    "referer": "https://example.com/landing",
    "user_agent": "Mozilla/5.0 ...",
    "scheduled_at": "2026-12-01T00:00:00Z",
    "handoff_id": "handoff-987654"
  }
  ```
- **Response (New Download):**
  ```json
  {
    "status": "ok",
    "action": "start_download",
    "job_id": "job-uuid-1234",
    "state": "downloading",
    "stage": "downloading"
  }
  ```
- **Response (Deduplicated Download):**
  ```json
  {
    "status": "already_exists",
    "action": "start_download",
    "job_id": "job-uuid-1234"
  }
  ```
- **Response (Error / Validation Failure):**
  ```json
  {
    "status": "error",
    "action": "start_download",
    "message": "URL validation failed: host '169.254.169.254' is blocked by SSRF policy"
  }
  ```

#### 4.4 `pause_download` / `resume_download` / `cancel_download`
- **Request:**
  ```json
  {
    "action": "pause_download",
    "job_id": "job-uuid-1234"
  }
  ```
- **Response (Success):**
  ```json
  {
    "status": "ok",
    "action": "pause_download",
    "job_id": "job-uuid-1234",
    "state": "paused"
  }
  ```
- **Response (Not Found / Error):**
  ```json
  {
    "status": "error",
    "action": "pause_download",
    "job_id": "non_existent_id",
    "message": "Failed to pause download: Job not found: non_existent_id"
  }
  ```

#### 4.5 `delete_download` (Idempotent Deletion)
- **Request:**
  ```json
  {
    "action": "delete_download",
    "job_id": "job-uuid-1234"
  }
  ```
- **Response:**
  ```json
  {
    "status": "ok",
    "action": "delete_download",
    "job_id": "job-uuid-1234"
  }
  ```

---

### 5. Localhost HTTP API Contract

#### 5.1 Pairing & Discovery (`POST /api/v1/pair`)
- Headers: `Host: 127.0.0.1:<port>`, `Origin: chrome-extension://<id>`
- Body: `{}`
- Response:
  ```json
  {
    "status": "ok",
    "token": "tok_hex32",
    "server_version": "1.0.9",
    "protocol_version": 2
  }
  ```

#### 5.2 Server Status (`GET /api/v1/status`)
- Returns capabilities, versioning, and worker status.
- Headers: `X-Tori-Token: <token>`

#### 5.3 Enqueue Download (`POST /api/v1/downloads`)
- Headers: `X-Tori-Token: <token>`
- Body:
  ```json
  {
    "url": "https://example.com/file.zip",
    "filename": "file.zip",
    "destination": "D:\\Downloads",
    "referer": "https://example.com/",
    "user_agent": "Mozilla/5.0 ...",
    "scheduled_at": "2026-12-01T00:00:00Z"
  }
  ```
- Response: `200 OK` with JSON `{ "job_id": "...", "status": "downloading", "stage": "downloading" }`.

---

### 6. Wire Contract Invariant Guarantees

1. **Non-Breaking Field Additions:** All V2 enhancements (`stage`, `protocol_version`, `capabilities`) are strictly additive. Legacy fields (`status`, `job_id`, `state`) remain identical in semantics, casing, and type.
2. **Strict JSON Deserialization:** Unknown incoming fields are safely ignored by serde (`#[serde(default)]`), ensuring forward compatibility without schema failure.
3. **Graceful Error Packaging:** Back-end engine failures are never sent as raw stack traces; they are packaged into structured JSON `{ "status": "error", "message": "..." }`.
