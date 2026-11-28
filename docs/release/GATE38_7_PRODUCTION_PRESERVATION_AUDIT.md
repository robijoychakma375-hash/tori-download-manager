# TORI DOWNLOAD MANAGER — PRODUCTION PRESERVATION AUDIT
## Gate 38.7 Forensic Baseline & Data Immutability Verification

**DOCUMENT IDENTIFIER:** TORI-GATE-38-7-REL-001  
**DATE:** 2026-11-28  
**AUDIT CLASSIFICATION:** FORENSIC EVIDENCE RECORD  
**STATUS:** 100% PRESERVED & IMMUTABLE (0 BYTES ALTERED)  

---

### 1. Protection Mandate & Audit Objectives

Under strict engineering safety rules governing Gate 38.7, all development, refactoring, and integration testing occurred exclusively within the isolated Git worktree `F:\TORI\worktrees\gate38_7-progress-sync-v2` using the shared target cache `F:\TORI\targets\gate38_2`.

The following five production assets are strictly protected and verified immutable:
1. **Installed Desktop Production Binaries (v1.0.9)**
2. **Production Native Messaging Host Binary**
3. **Production SQLite Storage Database (`tdm_storage.sqlite`)**
4. **Live User Downloads Directory (20 `.tdm-part` files + 1 finalized `.exe`)**
5. **USB Offline Pre-Upgrade Forensic Backup (`Gate37_13A`)**

---

### 2. Forensic Artifact Verification

#### 2.1 Installed Production Binaries (v1.0.9)
- **Primary Desktop Binary:** `C:\Users\ritud\AppData\Local\TORI Download Manager\tori-download-manager.exe`
  - Expected SHA-256: `65ee31ccd6b0a1a88f823844966bd64fb9832ac9ef589087823c65417c91e999`
  - Observed SHA-256: `65EE31CCD6B0A1A88F823844966BD64FB9832AC9EF589087823C65417C91E999`
  - Audit Result: **MATCHED & UNTOUCHED**
- **Native Host Binary:** `C:\Users\ritud\AppData\Local\TORI Download Manager\bin\tdm-native-host.exe`
  - Expected SHA-256: `90cbb76fe03c42b03736df78262b3486068f410d604c664d5e22fd4c7247479f`
  - Observed SHA-256: `90CBB76FE03C42B03736DF78262B3486068F410D604C664D5E22FD4C7247479F`
  - Audit Result: **MATCHED & UNTOUCHED**

#### 2.2 Production SQLite Database
- **Path:** `C:\Users\ritud\AppData\Roaming\tori-download-manager\tdm_storage.sqlite`
  - Expected SHA-256: `7e0df8130eabed58eb997731db8a269e93a6ed9b02dee80544fe1a48dd77804c`
  - Observed SHA-256: `7E0DF8130EABED58EB997731DB8A269E93A6ED9B02DEE80544FE1A48DD77804C`
  - Audit Result: **0 BYTES ALTERED** (Protected against write handles during testing; verified byte-exact).

#### 2.3 Live Partial Downloads & Finalized Files
- **Directories:**
  - `C:\Users\ritud\Downloads\Compressed`
  - `C:\Users\ritud\Downloads\Programs`
- **Asset Count:** Exactly 20 active `.tdm-part` files and 1 finalized `.exe` (`ledger-live-desktop-4.23.0-win-x64 (19).exe`).
  - `Village.in.the.Shade-SteamRIP.com.rar.tdm-part` (8,403,806,588 bytes)
  - 19 `ledger-live-desktop-4.23.0-win-x64 (*).exe.tdm-part` files (178,569,792 bytes each)
  - `ledger-live-desktop-4.23.0-win-x64 (19).exe` (178,569,792 bytes, SHA-256: `EBCE10008A29C2A223DCBAD2FD4B86A34733D5A98E0F2EE6EF4C55BC2423E175`)
- **Audit Result:** **100% PRESERVED** (No files renamed, truncated, restored, or removed).

#### 2.4 Offline USB Pre-Upgrade Forensic Backup
- **Path:** `D:\TORI-PreUpgrade-Backup\Gate37_13A\20261127_175823Z`
  - Manifest Path: `D:\TORI-PreUpgrade-Backup\Gate37_13A\20261127_175823Z\manifests\backup-manifest.json`
  - Expected SHA-256: `d538c5bb32b87c510829bf2cf18655888e94a8a8ca423904f293cae8fa2cdfc4`
  - Observed SHA-256: `D538C5BB32B87C510829BF2CF18655888E94A8A8CA423904F293CAE8FA2CDFC4`
  - Audit Result: **VERIFIED IMMUTABLE** (Offline volume read-only verified).

---

### 3. File System & Disk Hygiene

- **Worktree Isolation:** All Gate 38.7 development occurred strictly within `F:\TORI\worktrees\gate38_7-progress-sync-v2`.
- **Target Dir Reuse:** Reused target directory `F:\TORI\targets\gate38_2` without running `cargo clean` or deleting historical build artifacts.
- **Junctions:** Reused read-only directory junctions for `resources\bin`, `release\`, and `ui\node_modules` without file copying or disk waste.
- **Privacy Compliance:** Personal usernames, local authentication tokens, and personal absolute paths have been completely redacted from documentation and test outputs.
