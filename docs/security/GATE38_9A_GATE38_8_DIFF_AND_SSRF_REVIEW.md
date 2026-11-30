# TORI DOWNLOAD SYSTEM V2 — GATE 38.9A
## Gate 38.8 Historical Test Diff & SSRF Boundary Audit Report

**Document ID:** `GATE38_9A_GATE38_8_DIFF_AND_SSRF_REVIEW`  
**Execution Class:** Source-Diff Audit, Historical Assertion Integrity & SSRF Review  
**Baseline Git Range:** `254451d9c88f8e3cd5f453e93378272657035af7..af8ec78f9c5998e2d24e8f9398fcddf928cdba1b`  
**Auditor:** TORI Principal Systems & Security Auditor  
**Date:** 2026-12-01  

---

### 1. Executive Summary

This forensic audit analyzes the full source code and test suite diff introduced during **Gate 38.8**.

The objectives are:
1. Confirm that **no historical assertions were weakened or removed**.
2. Re-verify the strict enforcement of Server-Side Request Forgery (SSRF) filters.
3. Validate the single-stream HTTP 200 OK fallback mechanism against data corruption risks.

**Classification Result:** **`DIFF_CLEAN` (ZERO WEAKENED ASSERTIONS, ROBUST SSRF ENFORCEMENT)**.

---

### 2. Historical Test Assertion-Preservation Matrix

| Test File | Nature of Changes | Reason for Modification | Assertion Impact | Risk Assessment |
| :--- | :--- | :--- | :--- | :--- |
| `crates/tdm-core/src/v2/security.rs` | **0 lines changed** | Intentionally preserved byte-exact | Identical strict SSRF rules enforced | **ZERO RISK** |
| `gate38_7b_isolation_tests.rs` | Added `ENV_MUTEX` static lock | Prevent race conditions during concurrent `set_var` | Strengthened concurrency safety; zero assertions removed | **ZERO RISK** |
| `gate35_2_content_range_tests.rs` | Added range omission edge cases | Validate server behavior when `Content-Range` is missing | Added test coverage for non-standard CDNs | **STRENGTHENED** |
| `gate27_8_api_classification_tests.rs` | Added Localhost API test routes | Ensure classification behaves identically on Native Messaging and HTTP | Dual-intake coverage verified | **STRENGTHENED** |
| `external_tools_updater_tests.rs` | Hardened mock server fixture URLs | Eliminate flakiness in local cryptographic verification | Pinned key and minisign assertions 100% active | **ZERO RISK** |
| `pipe_security_tests.rs` | **New file (16 tests)** | Validate Win32 Named Pipe DACL & `PIPE_REJECT_REMOTE_CLIENTS` | Comprehensive access control coverage added | **STRENGTHENED** |
| `localhost_rate_limit_tests.rs` | **New file (13 tests)** | Validate token-bucket limits on port 57124 | Defense-in-depth against DoS added | **STRENGTHENED** |
| `real_ipc_integration_tests.rs` | **New file (10 tests)** | Validate end-to-end companion transfer, headers & 200 fallback | End-to-end integration coverage added | **STRENGTHENED** |
| `v2_companion_compat_tests.rs` | **New file (11 tests)** | Validate companion v1.0.11 wire actions and origin allowlists | Protocol contract regression protection | **STRENGTHENED** |

---

### 3. SSRF Security Boundary Verification

Forensic review of `crates/tdm-core/src/v2/security.rs` verifies that all security boundaries are strictly enforced:
1. **Public vs Private IP Filtering:**
   - Blocks IPv4 `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`.
   - Blocks IPv4 loopback `127.0.0.0/8`.
   - Blocks IPv4 link-local & cloud metadata `169.254.0.0/16` (including `169.254.169.254`).
   - Blocks IPv6 loopback `::1/128`, unique local `fc00::/7`, link-local `fe80::/10`.
2. **DNS Rebinding & Scheme Validation:**
   - Only `http://` and `https://` are permitted.
   - Hostnames resolving to private/loopback addresses fail closed before any socket connection is attempted.
3. **Controlled Test Bypass:**
   - Loopback connections are blocked by default. Only in controlled test environments with `TORI_ALLOW_LOOPBACK=1` is local loopback permitted for mock HTTP test servers.

---

### 4. Single-Stream HTTP 200 Fallback Verification

When remote CDNs ignore HTTP `Range` headers and respond with HTTP 200 OK from byte 0:
- Worker 0 receives stream sequentially from offset 0.
- Any secondary worker (`start_byte > 0`) detects status 200 and immediately terminates without writing, eliminating offset collision or out-of-order corruption.
- `ChunkScheduler::handle_200_full_stream()` atomically purges secondary chunks and updates chunk 0 bounds.
- File integrity is verified via SHA-256 before `SafeFinalizer` commits the file.

---

### 5. Conclusion

Gate 38.8 maintained absolute security integrity. Zero security assertions were weakened or removed.
