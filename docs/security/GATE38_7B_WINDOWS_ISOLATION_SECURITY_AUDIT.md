# GATE 38.7B — WINDOWS ISOLATION SECURITY AUDIT

**Document Identifier:** SEC-38.7B-02  
**Category:** Security Architecture & Host Defense  
**Scope:** Development/QA Profile Boundary Protection  
**Status:** AUDITED & VERIFIED  

---

## 1. Security Objectives

Ensure that development, continuous integration, and QA instances cannot, under any circumstance:
1. Mutate or overwrite the production SQLite database (`tdm_storage.sqlite`).
2. Collide with or corrupt production Named Pipes or Native Messaging hosts.
3. Overwrite files in the user's primary `%USERPROFILE%\Downloads` folder.
4. Exploit path traversal in profile identifiers to escape the isolated QA root.

---

## 2. Threat Analysis & Boundary Defenses

### 2.1 Threat: Path Traversal via Malicious Profile Identifier
- **Vector:** An attacker or malicious test harness passes `TORI_QA_PROFILE=../../System32`.
- **Defense:** `validate_profile_id` regex enforces `^[a-zA-Z0-9_\-]{1,32}$`. Any slash, backslash, dot, or control character is rejected immediately before directory path construction.
- **Verification:** Verified by `test_iso_11_malformed_qa_profile_name_fails_closed`.

### 2.2 Threat: Production Database Contamination
- **Vector:** Test runner mistakenly sets `TORI_DATA_DIR` to `%APPDATA%\tori-download-manager`.
- **Defense:** `assert_not_production_data_dir` and `assert_not_production_db` canonicalize both paths, resolve directory junctions / symlinks, and compare against canonical production paths. If equal, the process panics/fails closed with `IsolationError::ProductionConflict`.
- **Verification:** Verified by `test_iso_10_qa_profile_fails_closed_on_production_directory`.

### 2.3 Threat: Named Pipe Spoofing & Eavesdropping
- **Vector:** Malicious local process creates `\\.\pipe\tori-qa-gate38_7b-ipc` before TORI launches to intercept credentials.
- **Defense:** Pipe server creates instance using `ServerOptions::new().first_pipe_instance(true)`. If a rogue pipe already exists, creation fails closed rather than attaching as a client.
- **Verification:** Verified in `gate38_7b_isolation_tests.rs`.

### 2.4 Threat: Native Messaging Registry Tampering
- **Vector:** QA instance attempts to re-register `HKCU\Software\Google\Chrome\NativeMessagingHosts\com.tori.download_manager`.
- **Defense:** Registration logic is restricted to production mode or explicit `--register` CLI flag. QA instances never invoke registry mutation.
- **Verification:** Verified by `test_iso_12_production_native_messaging_registry_unchanged`.

---

## 3. Audit Summary

The isolation architecture implements defense-in-depth across the filesystem, kernel synchronization primitives, and registry boundaries. All assertions are fail-closed.
