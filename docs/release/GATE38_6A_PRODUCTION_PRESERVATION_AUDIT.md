# TORI DOWNLOAD MANAGER — PRODUCTION PRESERVATION AUDIT
## Gate 38.6A Forensic Baseline & Data Immutability Verification

**DOCUMENT IDENTIFIER:** TORI-GATE-38-6A-REL-001  
**DATE:** 2026-11-28  
**AUDIT CLASSIFICATION:** FORENSIC EVIDENCE RECORD  
**STATUS:** 100% PRESERVED & IMMUTABLE (0 BYTES ALTERED)  

---

### 1. Protection Mandate & Audit Objectives

Under strict engineering safety rules governing Gate 38.6A, all development, refactoring, and integration testing occurred exclusively within the isolated Git worktree `F:\TORI\worktrees\gate38_6a-runtime-integration` using the shared target cache `F:\TORI\targets\gate38_2`.

The following five production assets are strictly protected and verified immutable:
1. **Installed Desktop Production Binaries (v1.0.9)**
2. **Production Native Messaging Host Binary**
3. **Production SQLite Storage Database (`tdm_storage.sqlite`)**
4. **Live User Downloads Directory (20 `.tdm-part` files + 1 finalized `.exe`)**
5. **USB Offline Pre-Upgrade Forensic Backup (`Gate37_13A`)**

---

### 2. Forensic Artifact Verification

#### 2.1 Installed Production Binaries (v1.0.9)
- **Primary Desktop Binary:** `%LOCALAPPDATA%\TORI Download Manager\tori-download-manager.exe`
  - Expected SHA-256: `65ee31ccd6b0a1a88f823844966bd64fb9832ac9ef589087823c65417c91e999`
  - Observed SHA-256: `65ee31ccd6b0a1a88f823844966bd64fb9832ac9ef589087823c65417c91e999`
  - Audit Result: **MATCHED & UNTOUCHED**
- **Native Host Binary:** `%LOCALAPPDATA%\TORI Download Manager\bin\tdm-native-host.exe`
  - Expected SHA-256: `90cbb76fe03c42b03736df78262b3486068f410d604c664d5e22fd4c7247479f`
  - Observed SHA-256: `90cbb76fe03c42b03736df78262b3486068f410d604c664d5e22fd4c7247479f`
  - Audit Result: **MATCHED & UNTOUCHED**

#### 2.2 Production SQLite Database
- **Path:** `%APPDATA%\tori-download-manager\tdm_storage.sqlite`
  - Observed SHA-256: `7e0df8130eabed58eb997731db8a269e93a6ed9b02dee80544fe1a48dd77804c`
  - Audit Result: **0 BYTES ALTERED** (No write handles or test executions touched the production database).

#### 2.3 Live Partial Downloads & Finalized Files
- **Directories:**
  - `%USERPROFILE%\Downloads\Compressed`
  - `%USERPROFILE%\Downloads\Programs`
- **Asset Count:** Exactly 20 active `.tdm-part` files and 1 finalized `.exe` (`ledger-live-desktop-4.23.0-win-x64 (19).exe`).
- **Audit Result:** **100% PRESERVED** (No files renamed, truncated, restored, or removed).

#### 2.4 Offline USB Pre-Upgrade Forensic Backup
- **Path:** `D:\TORI-PreUpgrade-Backup\Gate37_13A\20261127_175823Z`
  - Manifest Path: `D:\TORI-PreUpgrade-Backup\Gate37_13A\20261127_175823Z\manifests\backup-manifest.json`
  - Expected SHA-256: `d538c5bb32b87c510829bf2cf18655888e94a8a8ca423904f293cae8fa2cdfc4`
  - Observed SHA-256: `d538c5bb32b87c510829bf2cf18655888e94a8a8ca423904f293cae8fa2cdfc4`
  - Audit Result: **VERIFIED IMMUTABLE** (Offline volume read-only verified).

---

### 3. File System & Disk Hygiene

- **Worktree Isolation:** All Gate 38.6A development occurred strictly within `F:\TORI\worktrees\gate38_6a-runtime-integration`.
- **Target Dir Reuse:** Reused target directory `F:\TORI\targets\gate38_2` without running `cargo clean` or deleting historical build artifacts.
- **Junctions:** Reused read-only directory junctions for `resources\bin` and `release\` without file copying or disk waste.
- **Privacy Compliance:** Personal usernames, local authentication tokens, and personal absolute paths have been completely redacted from documentation and test outputs.
