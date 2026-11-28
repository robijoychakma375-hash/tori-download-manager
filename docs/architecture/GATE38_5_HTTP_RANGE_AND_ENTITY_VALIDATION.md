# GATE 38.5: HTTP RANGE AND ENTITY VALIDATION SPECIFICATION

**Document Version:** 1.0.0  
**Status:** Approved & Verified  
**Scope:** HTTP/1.1 & HTTP/2 Byte-Range Transfers, Conditional Requests, and Validator Handling  

---

## 1. RFC 9110 Byte-Range Framing

TORI Download Manager constructs standards-compliant byte-range requests according to RFC 9110 Section 14.1.2:
- **Header Format:** `Range: bytes={start}-{end}`
- **Bounds Checking:** `start <= end` and `end < total_bytes` (when total length is known).
- **Chunk Splitting:** Partitions must be strictly contiguous and non-overlapping.

### Content-Range Response Validation (HTTP 206)
Upon receipt of an HTTP 206 Partial Content status, the engine validates the `Content-Range` header against the expected byte range:
```
Content-Range: bytes <range-start>-<range-end>/<size>
```
1. **Range Bounds Invariant:** `range-start == expected_start` and `range-end == expected_end`.
2. **Instance Length Consistency:** If `<size>` is integer, it is recorded as the authoritative `total_bytes` and cross-verified against existing task metadata. If `<size>` is `*`, streaming range validation proceeds without total length assumptions.
3. **Invalid Range Error:** Any discrepancy (such as offset drift or range inversion) raises `V2Error::InvalidRange`.

---

## 2. HTTP 200 Fallback Semantics

Servers that do not support byte ranges, or intermediate reverse proxies stripping range headers, may respond with HTTP 200 OK:
- If a multi-chunk transfer requested a non-zero start offset and receives HTTP 200, TORI aborts the chunk worker with `V2Error::InvalidRange` to prevent payload corruption at offset 0.
- If the transfer is initiating chunk 0 (offset 0), TORI transparently falls back to single-stream download, collapses all subsequent chunk plans, marks range resume as unsupported, and streams the entire payload continuously.

---

## 3. RFC 9110 Entity Validators and Representation Change Fencing

Resumable transfers require certainty that the server's representation has not mutated between download sessions.

### Strong vs Weak Entity Tags (ETag)
- **Strong ETag:** Represents byte-for-byte identity across representations (e.g. `"33a64df551425fcc55e4d42a148795d9f25f89d4"`).
- **Weak ETag:** Prefixed with `W/` (e.g. `W/"0801fc345d"`), indicating semantic equivalence rather than exact byte equality.
- **If-Range Policy:** Per RFC 9110 Section 13.1.5, **weak ETags MUST NOT be used in `If-Range` headers**. TORI filters out weak ETags when generating conditional byte-range requests.

### Representation Change Detection
When a resume is attempted:
1. `If-Range: <strong-etag>` or `If-Range: <last-modified-http-date>` is sent.
2. If the server returns HTTP 206, the representation is confirmed unchanged, and resuming proceeds.
3. If the server returns HTTP 200, or headers report a modified `ETag` or `Last-Modified` timestamp, TORI generates `V2Error::ResourceChanged`.
4. Stale partial data is segregated, preventing corrupt byte concatenation.

---

## 4. RFC 9110 Retry-After Handling

When a server responds with HTTP 429 (Too Many Requests) or HTTP 503 (Service Unavailable), TORI inspects the `Retry-After` header:
- **Delay-Seconds Syntax:** Integer seconds (e.g. `Retry-After: 120`). Converted directly to an asynchronous sleep duration.
- **HTTP-Date Syntax:** IMF-fixdate format (e.g. `Retry-After: Fri, 31 Dec 2026 23:59:59 GMT`). Parsed and converted to an absolute monotonic deadline, preventing system clock manipulation from inducing infinite sleep loops.
- **Default Bounded Backoff:** If `Retry-After` is missing or invalid, jittered exponential backoff is applied up to a bounded maximum of 60 seconds.
- **Cancellation Responsiveness:** All retry sleeps listen to the task's `CancellationToken` and exit immediately upon cancellation or pause.
