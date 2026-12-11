# GATE 38.5: HTTP FAULT INJECTION AND ADVERSARIAL TEST MATRIX

**Matrix Version:** 1.0.0  
**Status:** 100% Passed (35/35 Test Scenarios)  
**Test Harness:** Dedicated Loopback In-Process HTTP Fault Injection Server (`support/http_test_server.rs`)  

---

## 1. Fault Injection Scenarios

| Test ID | HTTP Condition / Fault Injected | Engine Response & Recovery Behavior | Result |
|---|---|---|---|
| `HTTP-01` | Standard HTTP 206 Partial Content | Normal multipart chunk fetch verified with valid payload | PASSED |
| `HTTP-02` | Server returns HTTP 200 OK (Ranges Ignored) | Transparent fallback to single-stream execution; chunk split cancelled | PASSED |
| `HTTP-03` | Server omits `Accept-Ranges` Header | Capability marks range resume as unsupported; streams single-stream | PASSED |
| `HTTP-04` | Malformed / Corrupted `Content-Range` | Raises `V2Error::InvalidRange`, aborts worker without disk corruption | PASSED |
| `HTTP-05` | Corrupted `Content-Range` Start Offset | Rejected; offsets strictly matched against expected byte request | PASSED |
| `HTTP-06` | Inverted `Content-Range` Bounds (`end < start`) | Validation fails immediately with `V2Error::InvalidRange` | PASSED |
| `HTTP-07` | Compression (`Content-Encoding: gzip`) | Preserves raw payload without corrupting byte-range offsets | PASSED |
| `HTTP-08` | HTTP 416 Range Not Satisfiable (at EOF) | Inspects physical file length; confirms download complete | PASSED |
| `HTTP-09` | HTTP 416 Range Not Satisfiable (before EOF) | Diagnoses invalid range, resets chunk offsets for clean retry | PASSED |
| `HTTP-10` | Mid-stream Socket Disconnection / Reset | Classified as transient error; triggers jittered exponential retry | PASSED |
| `VAL-01` | Strong ETag (`"hash123"`) | Parsed as strong; used safely in `If-Range` header | PASSED |
| `VAL-02` | Weak ETag (`W/"hash123"`) | Parsed as weak; excluded from `If-Range` per RFC 9110 | PASSED |
| `VAL-03` | Last-Modified IMF-fixdate Header | Parsed and validated; converted to UTC datetime | PASSED |
| `VAL-04` | `If-Range` Matches Representation | Server returns 206 Partial Content; resume continues seamlessly | PASSED |
| `VAL-05` | `If-Range` Mismatched Representation | Server returns 200 OK; engine rejects corrupt resume, prompts reset | PASSED |
| `VAL-06` | Modified ETag on Resumed Request | Raises `V2Error::ResourceChanged`; isolates stale `.tdm-part` | PASSED |
| `RET-01` | HTTP 429 with `Retry-After: 5` (Seconds) | Parses 5 seconds delay; waits non-blocking before retry attempt | PASSED |
| `RET-02` | HTTP 503 with `Retry-After: <HTTP-Date>` | Parses HTTP-Date, computes monotonic sleep duration safely | PASSED |
| `RET-03` | Malformed `Retry-After` Header | Falls back to internal jittered exponential backoff formula | PASSED |
| `RET-04` | Max Retry Attempts Exceeded | Exits with `V2Error::MaxRetriesExceeded`; state transitions to Error | PASSED |
| `RET-05` | Permanent Error (HTTP 404 Not Found) | Classified as non-retryable; halts immediately without useless retries | PASSED |
| `RET-06` | Permanent Error (HTTP 403 Forbidden) | Halts immediately with fatal error status | PASSED |
| `RET-07` | Immediate Cancellation During Sleep | Backoff sleep interrupted in under 100 µs via cancellation token | PASSED |
| `RES-01..12`| Multi-stage Pause / Resume / Cancel Races | Monotonic `RunId` fencing rejects stale worker writes | PASSED |
