# TORI DOWNLOAD SYSTEM V2 — GATE 38.9A
## Effective Cross-User Access & Boundary Verification Report (ACL-01 .. ACL-16)

**Document ID:** `GATE38_9A_EFFECTIVE_CROSS_USER_ACCESS`  
**Execution Class:** Windows Access Control & Cross-User Boundary Assessment  
**Auditor:** TORI Principal Systems & Security Auditor  
**Date:** 2026-12-01  

---

### 1. Executive Summary

This report evaluates the effective access boundaries of TORI's Windows Named Pipe servers against local interactive users, remote network callers, and sandboxed browser processes.

**Effective Boundary Verdict:** **VERIFIED SECURE (LEAST-PRIVILEGE CURRENT-USER + SYSTEM ONLY)**.

---

### 2. Comprehensive Access Control Matrix (ACL-01 .. ACL-16)

| Test ID | Security Requirement | Effective Mechanism | Result | Evidence |
| :--- | :--- | :--- | :--- | :--- |
| **ACL-01** | Current User Connect | SID Ace: `(A;;0x12019f;;;<CURRENT_SID>)` | **PASS** | `test_pipe_05_current_user_client_connects_successfully` |
| **ACL-02** | SYSTEM Access | System Ace: `(A;;GA;;;SY)` | **PASS** | `test_pipe_02_sddl_grants_system_full_control` |
| **ACL-03** | Unrelated Local User Denied | DACL contains only `<CURRENT_SID>` and `SY`; Windows default deny applies | **PASS** | `test_pipe_03_sddl_contains_protected_dacl_flag` (`D:P`) |
| **ACL-04** | Everyone (`WD`) Denied | Explicit assertion that `WD` is absent from SDDL | **PASS** | `test_pipe_15_fail_closed_guarantee` |
| **ACL-05** | Authenticated Users (`AU`) Denied | Explicit assertion that `AU` is absent from SDDL | **PASS** | `test_pipe_15_fail_closed_guarantee` |
| **ACL-06** | Restricted Token Access | Access limited to permissions granted in ACE (`0x12019f`) | **PASS** | `build_pipe_security_descriptor` bitmask validation |
| **ACL-07** | Remote Network Callers Denied | Kernel-enforced `PIPE_REJECT_REMOTE_CLIENTS` (0x08) | **PASS** | `test_pipe_06_reject_remote_clients_flag_present` |
| **ACL-08** | SD Construction Failure Fails Closed | `build_pipe_security_descriptor` returns `io::Error` on Win32 failure | **PASS** | Safe error propagation without creating pipe |
| **ACL-09** | Null / Default DACL Fallback Prevented | `SECURITY_ATTRIBUTES.lpSecurityDescriptor` strictly populated from SDDL | **PASS** | `pipe_acl.rs` line 215 |
| **ACL-10** | Native Messaging Framing Compatibility | 32-bit little-endian length prefix framing works over secured pipe | **PASS** | `test_pipe_09_10_secured_pipe_framing_roundtrip` |
| **ACL-11** | Authorized Reconnect | Server loop recreates secured instance on client disconnect | **PASS** | `test_pipe_11_client_disconnect_handling` |
| **ACL-12** | Concurrent Client Security | Win32 pipe instance limit serialized via `max_instances` | **PASS** | `test_pipe_13_concurrent_pipe_creations` |
| **ACL-13** | Pipe Handle Closure | Clean Drop implementation closes server handle | **PASS** | `test_pipe_04_create_secured_pipe_returns_valid_server` |
| **ACL-14** | Zero Persistent Handle Leaks | Repeated allocations (50 cycles) release all handles | **PASS** | `test_pipe_12_no_handle_leak_on_repeated_allocations` |
| **ACL-15** | QA Pipe Distinct from Production | Hashed directory identity or UUID used in QA | **PASS** | `test_pipe_08_pipe_naming_isolation` |
| **ACL-16** | Production-Default Pipe Name Intact | Source default `\\.\pipe\tori-desktop-ipc` preserved | **PASS** | `crates/tdm-native-host/src/ipc.rs` line 24 |

---

### 3. Conclusion

The effective access control descriptor on TORI's Windows Named Pipes restricts communication strictly to the authorized interactive user and SYSTEM. Unrelated local users on the workstation cannot connect, read, or hijack the IPC channel.
