# GATE 38.8 — SECURITY SPECIFICATION
## Windows Named Pipe DACL Security Architecture & User SID Isolation

**Security Milestone:** IPC Hardening  
**Module:** `crates/tdm-native-host/src/pipe_acl.rs`  
**Classification:** Critical Win32 Process Security  

---

### 1. Threat Model & Vulnerability Analysis

In multi-user Windows desktop environments (e.g., shared family PCs, enterprise workstations, Terminal Services), default Win32 Named Pipes created without an explicit `SECURITY_ATTRIBUTES` structure inherit the default DACL from the creating process's primary access token. 

This default configuration introduces severe security risks:
1. **Cross-User Pipe Impersonation:** An unprivileged user on the same machine could connect to TORI's Named Pipe, spoofing commands such as `start_download`, `pause_download`, or `delete_download`.
2. **Network Pipe Sniffing:** If `PIPE_REJECT_REMOTE_CLIENTS` is omitted, remote network clients across the LAN or domain could connect via SMB/RPC, exposing internal desktop controls to the local network.
3. **Denial of Service:** Other local processes could exhaust pipe instances or wedge the listener.

---

### 2. Security Architecture Implementation

In Gate 38.8, `crates/tdm-native-host/src/pipe_acl.rs` implements comprehensive Win32 Security Descriptor Definition Language (SDDL) controls and pipe creation parameters.

#### 2.1 Explicit Protected SDDL String
The security descriptor is built dynamically using the current process token's User SID:
```
D:P(A;;GA;;;SY)(A;;0x12019f;;;<USER_SID>)
```

Where:
- `D:P`: Discretionary Access Control List (DACL) with the `PROTECTED` flag set. The `P` flag disables inheritance from parent containers, guaranteeing that external ACLs cannot weaken this descriptor.
- `(A;;GA;;;SY)`: Access Allowed (`A`), Generic All (`GA`, full control), granted to Local System (`SY`).
- `(A;;0x12019f;;;<USER_SID>)`: Access Allowed (`A`), granted explicitly to the logged-in User SID (`<USER_SID>`).
  - `0x12019f` represents the precise bitmask:
    - `FILE_READ_DATA` (`0x0001`)
    - `FILE_WRITE_DATA` (`0x0002`)
    - `FILE_CREATE_PIPE_INSTANCE` (`0x0004`)
    - `FILE_READ_ATTRIBUTES` (`0x0080`)
    - `FILE_WRITE_ATTRIBUTES` (`0x0100`)
    - `SYNCHRONIZE` (`0x00100000`)
    - `READ_CONTROL` (`0x00020000`)

#### 2.2 Network Boundary Hardening (`PIPE_REJECT_REMOTE_CLIENTS`)
Every pipe instance is created using `CreateNamedPipeW` with the open mode flag:
```rust
const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x00000008;
```
This forces the Windows Object Manager to reject any connection originating over the network or SMB redirection, restricting communication exclusively to local loopback clients.

#### 2.3 User-Scoped Pipe Naming
To prevent pipe name squatting or collisions across different user sessions on the same machine, pipe names are derived using the hashed User SID:
```rust
pub fn get_user_scoped_pipe_name(base_name: &str) -> io::Result<String> {
    let sid = get_current_user_sid_string()?;
    let mut hasher = DefaultHasher::new();
    sid.hash(&mut hasher);
    let hash = hasher.finish();
    Ok(format!(r"\\.\pipe\{}-{:016x}", base_name, hash))
}
```

---

### 3. Fail-Closed Invariant

If `ConvertStringSecurityDescriptorToSecurityDescriptorW` or token retrieval fails (e.g. running under a corrupt Windows security context), the function **fails closed** (`Err(...)`), immediately preventing the creation of any unsecured pipe instance.

---

### 4. Verification Evidence (PIPE-01 to PIPE-16)

The test suite `crates/tdm-native-host/tests/pipe_security_tests.rs` validates all 16 security invariants:
- `test_pipe_01_sddl_contains_current_user_sid`: PASSED
- `test_pipe_02_sddl_grants_system_full_control`: PASSED
- `test_pipe_03_sddl_contains_protected_dacl_flag`: PASSED
- `test_pipe_04_create_secured_pipe_returns_valid_server`: PASSED
- `test_pipe_05_current_user_client_connects_successfully`: PASSED
- `test_pipe_06_reject_remote_clients_flag_present`: PASSED
- `test_pipe_07_instance_limit_and_subsequent_instances`: PASSED
- `test_pipe_08_pipe_naming_isolation`: PASSED
- `test_pipe_09_10_secured_pipe_framing_roundtrip`: PASSED
- `test_pipe_11_client_disconnect_handling`: PASSED
- `test_pipe_12_no_handle_leak_on_repeated_allocations`: PASSED
- `test_pipe_13_concurrent_pipe_creations`: PASSED
- `test_pipe_14_malformed_pipe_path_fails_safely`: PASSED
- `test_pipe_15_fail_closed_guarantee`: PASSED
- `test_pipe_16_buffer_capacity_constants`: PASSED
- `test_pipe_17_18_ipc_loop_cancellation_and_cleanup`: PASSED
