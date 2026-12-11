# GATE 38.8 — COMPREHENSIVE SECURITY REVIEW
## Threat Modeling, IPC Isolation & Production Boundaries Audit

**Review Period:** Gate 38.8 Closure  
**Review Scope:** `tdm-native-host`, `tdm-core` IPC interfaces, Named Pipe Security, Localhost API  
**Auditor:** Principal Concurrency & Systems Security Engineer  

---

### 1. Executive Security Evaluation

Gate 38.8 transitions TORI from a development-grade companion interface to an enterprise-hardened desktop integration layer. The introduction of explicit Win32 DACL controls on Named Pipes and tiered token-bucket rate limiting on the localhost HTTP server closes the primary attack surfaces identified during the Gate 38.7B security audit.

The security review confirms:
1. **Zero High or Critical Vulnerabilities:** All discovered risks have been addressed with fail-closed architectural patterns.
2. **Strict Host Isolation:** Localhost servers bind exclusively to `127.0.0.1` and enforce Host header validation, preventing DNS rebinding.
3. **Cross-User Protection:** Named Pipes are locked to the calling User SID and SYSTEM, neutralizing local privilege escalations and cross-session snooping.
4. **Denial-of-Service Resilience:** Subprocess spawn endpoints and discovery endpoints are bounded in cardinality and rate-limited.

---

### 2. Threat Vector Assessment & Remediation Matrix

| Threat ID | Threat Description | Attack Vector | Mitigating Control Implemented | Verification Status |
| :--- | :--- | :--- | :--- | :--- |
| **THR-01** | Cross-User Named Pipe Hijacking | Other users on shared Windows machine connect to open pipe. | Explicit SDDL DACL with `(A;;0x12019f;;;<USER_SID>)` and `PROTECTED` flag. | **VERIFIED (PIPE-01..05)** |
| **THR-02** | Network SMB Pipe Snooping | Attacker on LAN accesses pipe via network share. | `PIPE_REJECT_REMOTE_CLIENTS` (`0x00000008`) flag on `CreateNamedPipeW`. | **VERIFIED (PIPE-06)** |
| **THR-03** | Localhost Endpoint DoS Flood | Malicious website floods `127.0.0.1:6800` via fetch(). | Tiered token-bucket rate limiting returning HTTP 429 + `Retry-After`. | **VERIFIED (RATE-01..04)** |
| **THR-04** | DNS Rebinding Attack | Web origin points DNS to `127.0.0.1` to access API. | Host header validation rejecting anything other than `127.0.0.1:<port>`. | **VERIFIED (RATE-16)** |
| **THR-05** | Extension Origin Spoofing | Malicious extension attempts to send native messages. | Origin allowlist matching explicit Chrome/Edge IDs; 403 on mismatch. | **VERIFIED (RATE-17..18)** |
| **THR-06** | Pipe Instance Squatting / Exhaustion | Rogue app consumes all available pipe server instances. | User-scoped hashed pipe names (`pipe\tori-*-<hash>`). | **VERIFIED (PIPE-07..08)** |
| **THR-07** | Clock-Tampering Rate Limiting Bypass | Attacker modifies system wall-clock time to reset bucket. | Monotonic clock (`Instant::now()`) used exclusively for token refill. | **VERIFIED (RATE-22..24)** |
| **THR-08** | Memory Exhaustion in Rate Limiter | Millions of fake client keys exhaust daemon memory. | Max table capacity capped at 5,000 entries; 60s idle TTL eviction. | **VERIFIED (RATE-13)** |

---

### 3. Fail-Closed Guarantees

Every security-sensitive subsystem adheres to the fail-closed principle:
- If security descriptor creation fails -> pipe creation fails with `Err(io::Error)`.
- If URL validation fails -> intake returns structured error without enqueuing.
- If origin is unrecognized -> returns `403 Forbidden`.
- If token authentication fails -> returns `401 Unauthorized`.
- If memory limit is reached -> excess client allocations fail safely.

---

### 4. Residual Risks & Future Gate Tracking

No open high-risk vulnerabilities remain. The forensic tracking of the SQLite WAL difference (identified during Gate 38.7B between 12:50 and 11:49) remains documented in `GATE38_8_EXISTING_SQLITE_FORENSIC_RISK_REGISTER.md` as `CHANGE_INTERVAL_IDENTIFIED_CAUSE_UNKNOWN`, safely isolated and untouched.
