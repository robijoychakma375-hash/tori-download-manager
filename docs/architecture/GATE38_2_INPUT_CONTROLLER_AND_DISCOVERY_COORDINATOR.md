# GATE 38.2 — INPUT CONTROLLER & MEDIA DISCOVERY COORDINATOR ARCHITECTURE

## 1. `DownloadInputController` (`crates/tdm-core/src/v2/input.rs`)

`DownloadInputController` is a pure-local, zero-I/O front door that runs in **`4.30 µs` median (`8.00 µs` p95)** before any DNS lookup, HTTP request, cache read, or extractor subprocess is initiated.

### Responsibilities & Guarantees
1. **Strict Scheme & Syntax Validation:**
   - Permits `http://` and `https://` only.
   - Explicitly rejects `javascript:`, `file:`, `data:`, `vbscript:`, `about:`, `blob:`, `ftp:`, `sftp:`, `smb:`, `gopher:`, and custom schemes with `InputValidationError::UnsupportedProtocol`.
   - Rejects leading `-` (CLI flag injection), NUL/control bytes, embedded whitespace, and embedded `user:pass@host` credentials.
   - Handles Unicode paths and percent-encoded query parameters safely without mutating semantic tokens.
2. **Immediate Host/IP SSRF Gate:**
   - Enforces Gate 38.1 `UrlSecurityPolicy` on hostnames and IP literals upfront (`localhost`, `127.0.0.0/8`, `169.254.169.254`, RFC 1918, `::1`, `::ffff:127.0.0.1`, `metadata.google.internal`, `.local`, `.internal`).
   - `UrlSecurityPolicy::IsolatedLoopbackTest` permits ONLY canonical `127.0.0.1`, `::1`, or literal `localhost` in isolated tests and NEVER opens RFC 1918 or cloud metadata endpoints.
3. **Non-Destructive Canonicalization:**
   - Preserves `source_url` verbatim (after outer trim), `redacted_url` (for safe logs/errors), `canonical_url`, `identity: SourceIdentity`, and sanitized `preserved_query_params`.
4. **Read-Only Duplicate Detection (`check_duplicate`):**
   - Inspects existing `DownloadTaskV2` records strictly read-only — never deletes or overwrites any task.
   - Skips deduplication when canonical identity is unreliable (`UnreliableIdentitySkipped`).
   - Never conflates:
     - Single video vs Playlist (`NoConflictDifferentResourceKind`)
     - Different `UserIntent`, e.g., `VideoDownload` vs `AudioExtraction` (`NoConflictDifferentIntent`)
     - Different `OutputContainer`, e.g., `Mp4` vs `Mkv` (`NoConflictDifferentOutputFormat`)
     - Scheduled vs immediate downloads (`NoConflictScheduledTask`)
     - Live captures (`NoConflictLiveCapture`)

---

## 2. `MediaDiscoveryCoordinator` (`crates/tdm-core/src/v2/discovery.rs`)

`MediaDiscoveryCoordinator` is the typed orchestration layer over existing verified extractors, HLS/DASH parsers, bounded direct HTTP probing, and Metadata Cache v3.

### 8-Stage Conceptual Lifecycle

```text
INPUT_VALIDATION
  -> SOURCE_CLASSIFICATION
  -> CACHE_LOOKUP
  -> EXTRACTOR_SELECTION
  -> METADATA_EXTRACTION
  -> RESULT_NORMALIZATION
  -> CACHE_STORE
  -> READY
```

Every `DiscoveryResult` records `stages_completed`, `request_id`, monotonic `generation_id`, optional `session_key`, `is_stale`, `status`, `source`, `resource_kind`, `recommended_action`, `ambiguity`, `metadata`, `formats`, `playlist_context`, `live_status`, `cache_status`, `capabilities`, `error`, and `elapsed_ms`.

### Read-Only Discovery Separation
- Discovery NEVER inserts or mutates rows in `downloads` or `download_chunks` (verified by `CAN-08`).
- Task creation remains an explicit user-approved operation producing an immutable Gate 38.1 `TaskPlan`.

### Monotonic Generations, Session Supersession & Coalescing
- `allocate_handle(session_key)` increments an `AtomicU64` generation counter and cancels any older in-flight request belonging to the same `session_key`.
- Before emitting a ready result, `is_generation_current(session_key, generation_id)` re-checks generation ownership in the backend; superseded responses are converted to `DiscoveryStatus::Cancelled` with `is_stale = true` (`CAN-05`).
- Concurrent public duplicate requests sharing a canonical cache key coalesce onto a single backend extraction while maintaining independent per-caller `CancellationToken`s (`CAN-08`, Phase 17 #7: `16` concurrent callers -> `1` backend call).

---

## 3. Stable 20-Code Error Model (Phase 13)

All discovery failures map to `DiscoveryError` carrying `code: DiscoveryErrorCode`, `user_message` (strictly passed through `redact_sensitive_text`), `retryable`, `recovery_action`, and `stage`, with `to_failure_info()` bridging cleanly into Gate 38.1 `FailureInfo`:

`InvalidUrl`, `UnsupportedProtocol`, `UnsupportedWebsite`, `UnsupportedMediaType`, `VideoUnavailable`, `PrivateContent`, `AuthenticationRequired`, `ExtractorMissing`, `ExtractorOutdatedOrIncompatible`, `ExtractorTimeout`, `UserCancellation`, `NetworkTimeout`, `DnsFailure`, `SsrfPolicyRejection`, `RedirectBlocked`, `ManifestOversized`, `MalformedManifest`, `PlaylistExpansionLimit`, `CacheCorruption`, `ToolExecutionFailure`.

User cancellation always resolves as `DiscoveryErrorCode::UserCancellation` (`FailureCategory::Cancellation`), never as a generic network failure.

---

## 4. Additive Tauri Command Surface

Wired in `src-tauri/src/{state.rs,commands.rs,lib.rs}` with all 61 legacy `v1.0.9` commands preserved untouched:

- `classify_download_input_v2(url: String) -> Result<ValidatedDownloadInput, String>`
- `start_discovery_v2(request: StartDiscoveryV2Request) -> Result<DiscoveryResult, String>`
- `cancel_discovery_v2(request_id: String) -> Result<bool, String>`
