# GATE 38.8 — SECURITY SPECIFICATION
## Localhost API Hardening, Token-Bucket Rate Limiting & Origin Defense

**Module:** `crates/tdm-core/src/api/rate_limit.rs`, `crates/tdm-native-host/src/server.rs`  
**Security Domain:** Local Web/API Security  
**Status:** Implemented & Verified  

---

### 1. Security Context & Threat Model

The TORI desktop application exposes a local HTTP/SSE server on `127.0.0.1:6800-6815` to enable browser companion discovery, pairing, and status streaming. Because any browser tab running in Chrome or Edge can issue loopback HTTP requests (subject to browser CORS policies), this endpoint presents several threat vectors:
1. **Denial of Service (DoS):** Malicious JavaScript in a web tab could bombard the local port with thousands of requests, consuming CPU, file descriptors, and memory.
2. **Resource Exhaustion on Expensive Endpoints:** Endpoints like `/api/v1/media/resolve` spawn external process probes (e.g. yt-dlp or ffprobe). Uncontrolled bursts could spawn dozens of subprocesses, freezing the user's desktop.
3. **DNS Rebinding & Host Header Poisoning:** Malicious sites could attempt DNS rebinding to bypass origin isolation.

---

### 2. Multi-Layer Defense Architecture

To address these threats, Gate 38.8 implements a four-stage security pipeline:

```
[Inbound HTTP Request]
         |
         v
[Stage 1: Host Header Defense]
  - Reject unless Host is strictly '127.0.0.1:<port>' or 'localhost:<port>'
  - Immune to DNS rebinding
         |
         v
[Stage 2: Origin Validation & CORS]
  - Allow authorized extension origins and internal desktop origins
  - Reject external websites with 403 Forbidden
  - OPTIONS preflight passes without consuming rate limit tokens
         |
         v
[Stage 3: Token-Bucket Rate Limiting]
  - Tiered rate limits based on endpoint sensitivity
  - Monotonic Instant clock (immune to NTP skew)
  - Memory-bounded tracking table with TTL eviction
  - Returns 429 Too Many Requests with Retry-After header
         |
         v
[Stage 4: Token Authentication]
  - Require valid X-Tori-Token header for all mutating/protected actions
```

---

### 3. Token-Bucket Rate Limiter Specification

The rate limiter in `crates/tdm-core/src/api/rate_limit.rs` is configured with three distinct security tiers:

| Policy Tier | Endpoints Protected | Burst Capacity | Refill Rate | Cost / Action | Purpose |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Discovery** | `/api/v1/pair`, `/api/v1/status`, `/api/v1/events` | 120 tokens | 20 tokens/sec | 1 token | Accommodates rapid multi-tab extension discovery without lockouts. |
| **Standard** | `/api/v1/downloads`, `/api/v1/downloads/*` | 60 tokens | 10 tokens/sec | 1 token | Balances user-driven download actions against automated request floods. |
| **Media Resolve** | `/api/v1/media/resolve`, `/api/v1/media/download` | 30 tokens | 5 tokens/sec | 1 token | Prevents subprocess spawn flooding from video extraction requests. |

#### 3.1 Memory Boundedness & Eviction Invariants
- **Max Client Entries:** Capped at 5,000 distinct client keys.
- **TTL Eviction:** Client buckets inactive for >60 seconds are automatically pruned on allocation.
- **Sub-Microsecond Latency:** Rate check latency is under 0.5 microseconds per request under contention, adding negligible overhead.

#### 3.2 HTTP 429 Wire Response
When rate limits are exceeded, the server responds with:
- **Status Code:** `429 Too Many Requests`
- **Headers:** `Retry-After: <seconds>`, along with valid CORS headers allowing the extension to inspect the rejection.
- **JSON Body:**
  ```json
  {
    "status": "error",
    "error": "rate_limit_exceeded",
    "message": "Too many requests. Please wait before retrying.",
    "retry_after_secs": 1
  }
  ```

---

### 4. Verification Evidence (RATE-01 to RATE-24)

All rate-limiting unit and integration tests passed cleanly in `localhost_rate_limit_tests.rs`:
- Burst triggers 429 with Retry-After (RATE-01..04): PASSED
- Monotonic refill and zero-leak guarantees (RATE-05): PASSED
- Tiered policy isolation (RATE-06..08): PASSED
- OPTIONS preflight bypass (RATE-09): PASSED
- Distinct client isolation (RATE-10..11): PASSED
- Idle TTL eviction (RATE-12): PASSED
- Bounded memory capacity enforcement (RATE-13): PASSED
- Concurrent multi-threaded safety (RATE-14): PASSED
- Sub-microsecond check performance (RATE-15): PASSED
- Host and Origin fail before rate limiter consumption (RATE-16..18): PASSED
- Auth enforcement on protected endpoints (RATE-19..20): PASSED
- CORS headers preserved on 429 (RATE-21): PASSED
- Monotonic clock skew resilience (RATE-22..24): PASSED
