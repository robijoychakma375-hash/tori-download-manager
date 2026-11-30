# TORI DOWNLOAD SYSTEM V2 — GATE 38.9A
## Windows Named Pipe DACL Security Forensics & Runtime Descriptor Investigation

**Document ID:** `GATE38_9A_NAMED_PIPE_DACL_FORENSICS`  
**Execution Class:** Security Forensics, Access Control Audit & DACL Verification  
**Audit Target:** `crates/tdm-native-host/src/pipe_acl.rs`, `crates/tdm-native-host/src/ipc.rs`, `src-tauri/src/lib.rs`  
**Auditor:** TORI Principal Systems & Security Auditor  
**Date:** 2026-12-01  

---

### 1. Executive Summary & Root Cause Analysis

In Gate 38.9, documentation report `GATE38_9_SSRF_AND_NAMED_PIPE_EFFECTIVE_ACCESS.md` contained a severe contradiction:
It stated in markdown text:
```rust
let sddl = "D:(A;;GA;;;WD)";
```
which would indicate that Everyone (`WD`) was granted Generic All (`GA`) access to the server Named Pipe.

An exhaustive forensic source inspection, runtime execution audit, and automated test analysis reveal the following authoritative findings:

1. **The codebase NEVER contained or deployed `D:(A;;GA;;;WD)`.**
   - In `crates/tdm-native-host/src/pipe_acl.rs` (lines 179–185):
     ```rust
     pub fn build_pipe_security_descriptor_sddl() -> io::Result<String> {
         let sid = get_current_user_sid()?;
         Ok(format!("D:P(A;;GA;;;SY)(A;;0x12019f;;;{})", sid))
     }
     ```
   - In `crates/tdm-native-host/src/ipc.rs` (line 73) and `src-tauri/src/lib.rs` (line 357), all Named Pipe instances are instantiated strictly via `crate::pipe_acl::create_secured_named_pipe_server`.

2. **Empirical Runtime Proof:**
   Executing `pipe_security_tests::test_pipe_01_sddl_contains_current_user_sid` with `--nocapture` yields the exact runtime security descriptor:
   ```text
   RUNTIME_ACTUAL_SDDL: D:P(A;;GA;;;SY)(A;;0x12019f;;;S-1-5-21-2465721322-2117854078-980279681-1001)
   ```

3. **Classification:**
   - **`DOCUMENTATION_ERROR_NO_RUNTIME_VULNERABILITY`**.
   - The erroneous string in Gate 38.9's markdown documentation was an authoring oversight in the documentation summary and was never present in the Rust engine, Native Host binary, or test harnesses.

---

### 2. Breakdown of the Effective Win32 Security Descriptor

The exact active SDDL string is:
```text
D:P(A;;GA;;;SY)(A;;0x12019f;;;<USER_SID>)
```

| Component | Meaning | Security Enforcement |
| :--- | :--- | :--- |
| **`D:`** | Discretionary Access Control List (DACL) | Defines permissions granted to callers. |
| **`P`** | `SE_DACL_PROTECTED` flag | Disables permission inheritance from parent objects or directory roots. |
| **`(A;;GA;;;SY)`** | Allow Generic All to SYSTEM (`S-1-5-18`) | Authorizes local Windows operating system maintenance services. |
| **`(A;;0x12019f;;;<SID>)`** | Allow Current User SID | Grants `GENERIC_READ \| GENERIC_WRITE \| SYNCHRONIZE` (0x12019f) exclusively to the active user session. |
| **`WD` (World / Everyone)** | Excluded | Unrelated local users receive **zero access** (default deny). |
| **`AU` (Authenticated Users)**| Excluded | Unrelated interactive callers on the host receive **zero access**. |
| **`PIPE_REJECT_REMOTE_CLIENTS`**| `0x00000008` in `dwPipeMode` | All network connections over SMB/RPC shares are unconditionally rejected by the Windows kernel (`NPFS.SYS`). |

---

### 3. Automated Security Verification Suite (`pipe_security_tests.rs`)

All 16 tests in `crates/tdm-native-host/tests/pipe_security_tests.rs` pass with 100% assertion success:
- **`test_pipe_01_sddl_contains_current_user_sid`**: Verifies dynamic resolution of current user SID (`S-1-5-21-...-1001`).
- **`test_pipe_02_sddl_grants_system_full_control`**: Confirms SYSTEM ACE (`(A;;GA;;;SY)`).
- **`test_pipe_03_sddl_contains_protected_dacl_flag`**: Confirms `D:P` inheritance blocking.
- **`test_pipe_05_current_user_client_connects_successfully`**: Confirms current user connection.
- **`test_pipe_06_reject_remote_clients_flag_present`**: Confirms `0x00000008` flag presence.
- **`test_pipe_15_fail_closed_guarantee`**: Explicitly asserts:
  ```rust
  assert!(!sddl.contains("WD")); // No Everyone
  assert!(!sddl.contains("AN")); // No Anonymous
  assert!(!sddl.contains("AU")); // No Authenticated Users
  ```

---

### 4. Required Verdict

**`DOCUMENTATION_ERROR_NO_RUNTIME_VULNERABILITY`**  
Effective access controls are hardened, least-privilege, and fail-closed.
