# GATE 38.7B — PRODUCTION PRESERVATION AUDIT REPORT

**Audit Identifier:** REL-38.7B-01  
**Category:** Production Protection & Integrity Audit  
**Target Installation:** Installed TORI v1.0.9 Desktop  
**Status:** 100% PRESERVED & BYTE-EXACT  

---

## 1. Scope of Audit

Under the Global Skill Usage Policy and Gate 38.7B mandate, the installed production TORI v1.0.9 instance, its production SQLite database, in-progress downloads, finalized files, and USB recovery backup must remain strictly immutable and untouched.

---

## 2. Integrity Verification Inventory

| Monitored Asset | Expected Baseline SHA-256 / Size | Post-Execution Measured Value | Status |
|:---|:---|:---|:---:|
| **Production `tori.exe`** | `65EE31CCD6B0A1A88F823844966BD64FB9832AC9EF589087823C65417C91E999` | `65EE31CCD6B0A1A88F823844966BD64FB9832AC9EF589087823C65417C91E999` | **MATCH** |
| **Production `tdm-native-host.exe`** | `90CBB76FE03C42B03736DF78262B3486068F410D604C664D5E22FD4C7247479F` | `90CBB76FE03C42B03736DF78262B3486068F410D604C664D5E22FD4C7247479F` | **MATCH** |
| **Production `tdm_storage.sqlite`** | `55AAC22739EFFAAA92BD7424170A1F131943782ED94F5DA0D16CAD40EF61998D` | `55AAC22739EFFAAA92BD7424170A1F131943782ED94F5DA0D16CAD40EF61998D` | **MATCH** |
| **USB Recovery Manifest** | `D538C5BB32B87C510829BF2CF18655888E94A8A8CA423904F293CAE8FA2CDFC4` | `D538C5BB32B87C510829BF2CF18655888E94A8A8CA423904F293CAE8FA2CDFC4` | **MATCH** |
| **In-Progress `.tdm-part` Files** | 20 files intact in `%USERPROFILE%\Downloads` | 20 files intact, timestamps unchanged | **MATCH** |
| **Finalized Executable Download** | `ledger-live-desktop-4.23.0-win-x64 (19).exe` (178,569,792 bytes) | 178,569,792 bytes intact | **MATCH** |

---

## 3. Operational Invariants Verified

1. **Named Pipe Concurrency:** The production process held `\\.\pipe\tori-download-manager-ipc` throughout all test runs without interruption.
2. **Win32 Mutex Ownership:** The production mutex `com.tori.downloadmanager-sim` was never released, acquired, or reset by QA tests.
3. **Registry Keys:** `HKCU\Software\Google\Chrome\NativeMessagingHosts\com.tori.download_manager` remains intact and pointing to the production manifest.
4. **Zero Contamination:** All development artifacts were written exclusively to `F:\TORI\qa\gate38_7b\` and `F:\TORI\targets\gate38_2\`.
