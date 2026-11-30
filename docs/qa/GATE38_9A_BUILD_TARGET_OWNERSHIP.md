# GATE 38.9A — BUILD TARGET OWNERSHIP & COMPATIBILITY STRATEGY

**DOCUMENT IDENTIFIER:** `GATE38_9A_BUILD_TARGET_OWNERSHIP`  
**WORKTREE:** `F:\TORI\worktrees\gate38_9a-final-closure`  
**POLICY CLASS:** Storage Preservation & Compiler Dependency Management  
**DATE:** 2026-12-01  
**STATUS:** ACTIVE

---

## 1. Ownership & Target Selection Strategy

To eliminate redundant compilation cycles and prevent uncontrolled growth of intermediate binary objects on Drive F:, build target ownership is established as follows:

### Primary Reuse Target:
- **Canonical Target Directory:** `F:\TORI\worktrees\gate38_9a-evidence-recovery\target` (Size: 6.21 GiB).
- **Toolchain Match:** Built with `rustc 1.98.0 (88d9e12ae 2026-08-18)` and `cargo 1.98.0`.
- **Target Triple:** `x86_64-pc-windows-msvc`.
- **Profile:** Debug (`dev`) and Test (`test`).
- **Safety Mechanism:** Reused via `$env:CARGO_TARGET_DIR = "F:\TORI\worktrees\gate38_9a-evidence-recovery\target"`.

### Protected Historical Targets:
1. `F:\TORI\targets\gate38_2` (44.80 GiB): Foundational pre-built dependencies; read-only invariant; no unapproved mutation or deletion.
2. `F:\TORI\worktrees\gate38_7-progress-sync-v2\target` (12.41 GiB): Protected historical checkpoint.
3. `F:\TORI\worktrees\gate38_8-companion-bridge\target` (8.46 GiB): Protected historical checkpoint.
4. `F:\TORI\worktrees\gate38_9-e2e-soak-qa\target` (9.20 GiB): Protected historical checkpoint.

---

## 2. Process-Level Environment Invariant

Every Cargo invocation within the continuation worktree must be wrapped with the following explicit environment declarations:

```powershell
$env:CARGO_INCREMENTAL = "0"
$env:CARGO_TARGET_DIR = "F:\TORI\worktrees\gate38_9a-evidence-recovery\target"
```

### Verification Gate:
```powershell
if ($env:CARGO_INCREMENTAL -ne "0") { throw "CARGO_INCREMENTAL is not 0" }
if (-not (Test-Path $env:CARGO_TARGET_DIR)) { throw "CARGO_TARGET_DIR not found" }
```

---

## 3. Storage Savings Realized

By reusing the compiled dependencies in `gate38_9a-evidence-recovery\target` with incremental compilation disabled:
- **Projected Target Growth for Continuation Tests:** < 150 MB (only new test binaries and metadata).
- **Prevented Redundant Recompilation:** Avoided generating 6.2 GiB of duplicate intermediate `.rlib`, `.rmeta`, and `.pdb` files.
- **Drive F: Reserve Preserved:** The full 25.97 GiB storage pool remains protected above the 10.0 GiB reserve ceiling.
