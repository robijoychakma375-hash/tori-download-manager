# TORI DOWNLOAD SYSTEM V2
# PERSISTENT STORAGE & BUILD GOVERNANCE POLICY

**DOCUMENT IDENTIFIER:** `TORI_STORAGE_AND_BUILD_GOVERNANCE`  
**SCOPE:** All subsequent TORI Gate workflows, Rust builds, Tauri compilations, QA test harnesses, and CI/CD operations  
**GOVERNANCE CLASS:** Mandatory Engineering Policy & Storage Guardrails  
**EFFECTIVE DATE:** 2026-12-01  
**STATUS:** ACTIVE & ENFORCEABLE

---

## 1. Governance Charter & Absolute Invariants

This policy establishes persistent, enforceable build and storage rules across all TORI repositories and worktrees. Uncontrolled Cargo target growth and uncoordinated cache bloat pose existential risks to build reproducibility and host disk availability.

### Absolute Invariants:
1. **AUTOMATIC CLEANUP IS STRICTLY PROHIBITED:**
   - Under no circumstances may an automated script, CI job, or AI agent execute `cargo clean`, `git clean`, `git reset --hard`, `git worktree prune`, or `Remove-Item` against historical target directories, build caches, or PDB files.
   - Any future cleanup requires an explicit, exact-path forensic safety audit and prior written owner authorization.
2. **PRODUCTION DATA IS IMMUTABLE:**
   - The production desktop binary (`%LOCALAPPDATA%\TORI Download Manager\tori-download-manager.exe`), native host binary, live SQLite database (`%APPDATA%\tori-download-manager\tdm_storage.sqlite`), 20 user partial `.tdm-part` downloads, and the offline USB backup (`D:\TORI-PreUpgrade-Backup\Gate37_13A\20261127_175823Z`) are strictly protected from read/write interference or schema migrations.

---

## 2. Mandatory Incremental Compilation Control

### 2.1 The Rule
Incremental compilation must be explicitly disabled across every Rust build, test, Clippy, and benchmark invocation in Antigravity or automation shells:
```powershell
$env:CARGO_INCREMENTAL = "0"
```

### 2.2 Verification Requirement
Every build harness must programmatically verify and report the effective variable value before invoking `cargo`:
```text
CARGO_INCREMENTAL_EFFECTIVE=0
```
If `$env:CARGO_INCREMENTAL` is not equal to `"0"`, the build invocation must fail closed immediately.

### 2.3 Scope
Applies to:
- `cargo build`
- `cargo test`
- `cargo clippy`
- `cargo bench`
- `cargo run --example ...`
- `tauri build` / `tauri dev`

---

## 3. Cargo Target Reuse & Ownership Strategy

To avoid duplicating 40+ GiB target trees across each isolated worktree, the build harness must adhere to this hierarchy:

1. **Target Reuse Order:**
   - Reuse compatible existing compiled target dependencies when toolchain (`rustc 1.98.0`), target triple (`x86_64-pc-windows-msvc`), and profile match.
   - Do not create a new enormous target directory solely because a new worktree exists.
   - Set `$env:CARGO_TARGET_DIR` to an approved compatible target path (e.g. `F:\TORI\worktrees\gate38_9a-evidence-recovery\target`) when executing non-conflicting regression tests.
2. **Locking & Concurrency:**
   - Rely on Cargo's file locks; never run concurrent conflicting compilations against the same target directory.
3. **Protected Targets:**
   - `F:\TORI\targets\gate38_2` (44.8 GiB) contains foundational dependencies and historical artifacts. It must not be deleted or modified out-of-band.

---

## 4. Operational Storage Thresholds & Fail-Closed Rules

Before initiating any heavy build or long-running QA workload, available storage on Drive F: must be inspected against these thresholds:

| Drive F: Free Space | Operational Classification | Authorized Action |
|:-------------------:|:--------------------------:|-------------------|
| **> 30 GiB** | Safe Zone | Controlled builds and tests proceed with projected budget verification. |
| **20 – 30 GiB** | Caution Zone | Explicit storage budget required before compilation or soak execution. |
| **10 – 20 GiB** | High Risk Zone | Block new large builds and long-running storage-intensive runs. |
| **< 10 GiB** | Stop Zone (Reserve Floor) | **FAIL-CLOSED:** Stop all new storage-intensive operations immediately. |
| **< 5 GiB** | Critical Emergency Zone | Absolute halt: no compilation or artifact generation permitted. |

### 4.1 Storage Budget Calculation Formula
A proposed workload may proceed if and only if:
$$\text{CurrentFreeGiB} - \text{ProjectedPeakUsageGiB} \ge \text{RequiredReserveGiB}$$
- **RequiredReserveGiB:** **10.0 GiB** (Hard reserve floor on Drive F:).
- If the projected free space falls below 10.0 GiB, the workload is **BLOCKED**.

---

## 5. Artifact & Log Governance

1. **Ephemeral File Cleanup:** Test fixtures, drill files, and mock download chunks generated in `qa/.../soak/raw/` must be unlinked immediately after integrity verification.
2. **Log Bounding:** QA logs and process traces must use bounded buffering; do not capture unbounded stdout or infinite video dumps.
3. **No Redundant Fixtures:** Do not store duplicate binary payloads in Git or worktree directories.

---

## 6. Audit & Verification Compliance

Every Gate checkpoint must verify:
- Start Free GiB and End Free GiB.
- Effective `CARGO_INCREMENTAL` state.
- Target directory path and size.
- Exact accounting of any temporary files deleted (which must strictly be ephemeral QA fixtures, never build caches or source code).
