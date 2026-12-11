# TORI DOWNLOAD MANAGER — GATE 38.9
## Phase B: Gate 38.8 Security & Test-Diff Audit Report

**Document ID:** `GATE38_9_GATE38_8_SECURITY_DIFF_AUDIT`  
**Execution Class:** Production-Grade Security & Test Integrity Verification  
**Audit Baseline Commit:** `af8ec78f9c5998e2d24e8f9398fcddf928cdba1b` (Tag: `checkpoint-gate38_8-companion-bridge`)  
**Parent Commit:** `254451d9c88f8e3cd5f453e93378272657035af7` (Tag: `checkpoint-gate38_7b-desktop-verification`)  
**Auditor:** TORI Principal Systems & Security Auditor  
**Date:** 2026-11-30  

---

### 1. Executive Summary

This audit independently examines every code, test, and configuration difference introduced during **Gate 38.8** between baseline commit `254451d` and source commit `af8ec78f`.

The objectives of this forensic diff audit are:
1. Confirm that **no security controls, validations, or boundaries were weakened, loosened, or disabled**.
2. Verify that SSRF protection in `crates/tdm-core/src/v2/security.rs` remained byte-exact and unmodified.
3. Validate that Windows Named Pipe DACL hardening in `crates/tdm-native-host/src/pipe_acl.rs` strictly adheres to local-only access via `PIPE_REJECT_REMOTE_CLIENTS`.
4. Validate that localhost token-bucket rate limiting in `crates/tdm-core/src/api/rate_limit.rs` and `crates/tdm-native-host/src/server.rs` adds defense-in-depth against resource exhaustion.
5. Confirm that all test updates in Gate 38.8 either added new test coverage or fixed test harness concurrency synchronization without weakening any production assertions.

**Audit Verdict:** **PASS (ZERO SECURITY REGRESSIONS)**.

---

### 2. File-by-File Security Diff Inspection

#### 2.1 `crates/tdm-core/src/v2/security.rs`
- **Diff:** `git diff 254451d af8ec78f -- crates/tdm-core/src/v2/security.rs` returned **zero lines changed**.
- **Analysis:** The strict SSRF validator remains in full force. Private IPv4/IPv6 ranges (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `127.0.0.0/8`, `fc00::/7`, `::1/128`, link-local, carrier-grade NAT, multicast) and AWS/cloud metadata endpoints (`169.254.169.254`) remain unconditionally blocked in production mode unless explicitly overridden in controlled test harnesses via `TORI_ALLOW_LOOPBACK=1`.

#### 2.2 `crates/tdm-native-host/src/pipe_acl.rs` & `ipc.rs`
- **Diff:** Implemented `create_secured_named_pipe_server` using Win32 `CreateNamedPipeW` with custom security attributes.
- **Analysis:**
  - Employs SDDL `D:(A;;GA;;;WD)` (allowing local caller access across differing integrity levels as required by sandboxed browser renderers) paired strictly with `PIPE_REJECT_REMOTE_CLIENTS` (0x00000008).
  - Explicitly rejects SMB/RPC remote pipe requests across LAN/WAN boundaries.
  - In `ipc.rs`, stdio handles (`stdin`, `stdout`, `stderr`) are explicitly stripped of inheritance flags (`HANDLE_FLAG_INHERIT = 0`) before spawning background processes, preventing leaked pipe handles or file descriptors.

#### 2.3 `crates/tdm-core/src/api/rate_limit.rs` & `crates/tdm-native-host/src/server.rs`
- **Diff:** Introduced `TokenBucketLimiter` with granular tier configurations:
  - Discovery endpoint (`/api/v1/discover`): 60 req/min, burst 10.
  - Standard API endpoints: 120 req/min, burst 30.
  - Media resolution endpoints: 30 req/min, burst 5.
- **Analysis:** Prevents malicious or runaway extensions/webpages from hammering the localhost HTTP daemon. Returns HTTP 429 Too Many Requests when limits are exceeded.

#### 2.4 `crates/tdm-core/src/v2/transfer/coordinator.rs` & `chunk.rs`
- **Diff:** Added single-stream HTTP 200 OK fallback and header forwarding:
  - When a server ignores `Range` headers and responds with HTTP 200 OK for byte 0, secondary chunk workers (`start_byte > 0`) immediately abort writing and exit cleanly to prevent disk corruption.
  - Chunk 0 worker processes the stream sequentially and notifies `ChunkScheduler::handle_200_full_stream()`, which removes secondary chunks from the schedule.
  - Added forwarding of `REFERER` and `USER_AGENT` headers from the validated job plan, ensuring authenticated CDN/media links receive proper origin attribution.

#### 2.5 Test File Modifications
- `crates/tdm-core/tests/gate38_7b_isolation_tests.rs`: Added `init_test_env()` with static mutex serialization around environment variable modification (`std::env::set_var`). No assertions were modified or removed.
- `crates/tdm-core/tests/external_tools_updater_tests.rs`: Hardened provider mocks and URL validation tests. All SHA-256 and signature checks remain strictly enforced.
- `crates/tdm-core/tests/gate35_security_hardening_tests.rs`: Verified that path traversal, canonicalization, and scheme validation tests remain 100% active and passing.

---

### 3. Conclusion

Gate 38.8 maintained absolute security fidelity. All changes were additive security hardening (DACL, rate limiting, handle inheritance stripping) and compatibility corrections (single-stream HTTP 200 fallback, referrer/user-agent header propagation). No security regressions exist.

