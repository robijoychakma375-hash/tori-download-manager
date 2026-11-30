# TORI DOWNLOAD MANAGER — GATE 38.9
## Phase B: SSRF and Named Pipe Effective Access Security Analysis

**Document ID:** `GATE38_9_SSRF_AND_NAMED_PIPE_EFFECTIVE_ACCESS`  
**Execution Class:** Security Architecture & Access Control Specification  
**Baseline Commit:** `af8ec78f9c5998e2d24e8f9398fcddf928cdba1b`  
**Auditor:** TORI Principal Systems & Security Auditor  
**Date:** 2026-11-30  

---

### 1. Windows Named Pipe Access Control Architecture

#### 1.1 Named Pipe Endpoint
The TORI desktop application and native messaging companion exchange IPC commands over dedicated Windows Named Pipes:
- Production Default: `\\.\pipe\tori-desktop-ipc`
- QA / Isolated Worktrees: `\\.\pipe\tori-qa-dir-<hash>-ipc`

#### 1.2 Security Descriptor & DACL Analysis
In Gate 38.8, `crates/tdm-native-host/src/pipe_acl.rs` introduced `create_secured_named_pipe_server`:
```rust
let sddl = "D:(A;;GA;;;WD)";
```
- `D:` indicates a Discretionary Access Control List (DACL).
- `(A;;GA;;;WD)` grants:
  - `A` = ACCESS_ALLOWED_ACE_TYPE
  - `GA` = GENERIC_ALL (read, write, execute, pipe query/set attributes)
  - `WD` = World (Everyone) SID (`S-1-1-0`)

#### 1.3 Boundary Protection: `PIPE_REJECT_REMOTE_CLIENTS`
Allowing `WD` is required in Windows desktop environments because browser extensions run their Native Messaging Host inside browser sandboxes or medium/low integrity environments where the caller's token may not possess the primary interactive user SID directly.

However, granting `WD` without boundary enforcement would allow remote machines on the local network (LAN) to access the pipe over SMB/RPC (`\\host\pipe\...`).

To eliminate this vulnerability completely, TORI enforces:
```rust
PIPE_REJECT_REMOTE_CLIENTS (0x00000008)
```
in `dwPipeMode`. Under Windows Vista and all subsequent Windows versions (including Windows 10/11), `PIPE_REJECT_REMOTE_CLIENTS` causes the Windows kernel (`NPFS.SYS`) to unconditionally reject any connection attempt originating from a remote computer. Connections are strictly restricted to local callers on the host.

#### 1.4 Handle Inheritance Stripping
When spawning child worker processes or helper tools (e.g., `ffmpeg.exe`, `ffprobe.exe`), inherited stdio pipe handles can result in persistent locks or handle leaks. TORI invokes:
```rust
SetHandleInformation(io::stdin().as_raw_handle(), HANDLE_FLAG_INHERIT, 0);
SetHandleInformation(io::stdout().as_raw_handle(), HANDLE_FLAG_INHERIT, 0);
SetHandleInformation(io::stderr().as_raw_handle(), HANDLE_FLAG_INHERIT, 0);
```
ensuring child processes receive zero inheritable access to the native host or desktop IPC pipe handles.

---

### 2. Server-Side Request Forgery (SSRF) Prevention

#### 2.1 Threat Model
TORI ingests URLs from multiple sources:
1. Native WebView2 UI user input (Add Download modal).
2. Native Messaging Host (`tdm-native-host.exe`) from Chrome/Edge/Firefox companions.
3. Localhost HTTP server (`127.0.0.1:57124`).

If unvetted, malicious websites or companion scripts could trick TORI into performing HTTP requests against sensitive internal infrastructure (cloud metadata APIs, local routers, NAS appliances, internal development services).

#### 2.2 Strict Production Protections (`crates/tdm-core/src/v2/security.rs`)
The V2 engine enforces `validate_download_url()` prior to creating any transfer session:
1. **Scheme Validation:** Only `http` and `https` schemes are permitted. Schemes like `file://`, `ftp://`, `gopher://`, `smb://`, or `javascript:` are rejected immediately with `V2Error::SecurityViolation`.
2. **IP Parsing & Range Filtering:**
   - Evaluates hostnames and direct IP addresses.
   - Forbids all IPv4 private and reserved blocks:
     - `10.0.0.0/8`
     - `172.16.0.0/12`
     - `192.168.0.0/16`
     - `127.0.0.0/8` (Loopback)
     - `169.254.0.0/16` (Link-local / Cloud metadata `169.254.169.254`)
     - `0.0.0.0/8`
     - `100.64.0.0/10` (Carrier-grade NAT)
     - `224.0.0.0/4` (Multicast)
   - Forbids all IPv6 private and reserved blocks:
     - `::1/128` (Loopback)
     - `fc00::/7` (Unique Local Address)
     - `fe80::/10` (Link-local)
     - `ff00::/8` (Multicast)
3. **Controlled Testing Bypass:**
   - Loopback connections are strictly blocked by default.
   - Only when `TORI_ALLOW_LOOPBACK=1` is explicitly set in an isolated test environment is loopback (`127.0.0.1`) allowed for local mock HTTP server testing.

---

### 3. Localhost HTTP Daemon Hardening (`57124`)

In Gate 38.8, `tdm-core` added token-bucket rate limiters guarding the HTTP API routes:
- **Discovery Endpoint (`/api/v1/discover`):** 60 requests/minute (burst 10).
- **Media Resolution (`/api/v1/media/resolve`):** 30 requests/minute (burst 5).
- **General API Endpoints:** 120 requests/minute (burst 30).

Any client exceeding these limits receives `429 Too Many Requests` with a descriptive payload, preventing local denial of service.

---

### 4. Verification & Audit Sign-Off

All tests in `crates/tdm-native-host/tests/pipe_security_tests.rs` and `crates/tdm-native-host/tests/localhost_rate_limit_tests.rs` pass cleanly with 100% assertion success, confirming that the effective access rules operate as specified.

