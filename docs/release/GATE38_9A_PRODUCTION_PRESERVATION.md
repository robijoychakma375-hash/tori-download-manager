# GATE 38.9A — PRODUCTION PRESERVATION & INTEGRITY AUDIT

**AUDIT IDENTIFIER:** `GATE38_9A_PRODUCTION_PRESERVATION`  
**VERIFICATION SCOPE:** Installed Production Binaries, User SQLite, Chunks, and USB Backups  
**DATE:** 2026-11-30 / 2026-12-01  
**STATUS:** 100% BYTE-FOR-BYTE PRESERVED · ZERO MUTATIONS

---

## 1. Production Asset Fingerprint Matrix

| Asset Description | Canonical System Location | Reference Fingerprint (SHA-256) | Gate 38.9A Verified Hash | Status |
|-------------------|--------------------------|---------------------------------|--------------------------|:------:|
| **Installed Desktop v1.0.9** | `%LOCALAPPDATA%\TORI Download Manager\tori-download-manager.exe` | `65EE31CCD6B0A1A88F823844966BD64FB9832AC9EF589087823C65417C91E999` | `65EE31CCD6B0A1A88F823844966BD64FB9832AC9EF589087823C65417C91E999` | **EXACT MATCH** |
| **Installed Native Host v1.0.9** | `%LOCALAPPDATA%\TORI Download Manager\bin\tdm-native-host.exe` | `90CBB76FE03C42B03736DF78262B3486068F410D604C664D5E22FD4C7247479F` | `90CBB76FE03C42B03736DF78262B3486068F410D604C664D5E22FD4C7247479F` | **EXACT MATCH** |
| **FFmpeg Binary** | `%LOCALAPPDATA%\TORI Download Manager\bin\ffmpeg.exe` | `b9989f24e63be74e72aa45fec10a114ce660b562e4303d5f296f4fc8ba7cc896` | `b9989f24e63be74e72aa45fec10a114ce660b562e4303d5f296f4fc8ba7cc896` | **EXACT MATCH** |
| **FFprobe Binary** | `%LOCALAPPDATA%\TORI Download Manager\bin\ffprobe.exe` | `73842bee6f270e85b2ab6fc3cfa715f614f16ad16700f5de6a9c1a2865cacf00` | `73842bee6f270e85b2ab6fc3cfa715f614f16ad16700f5de6a9c1a2865cacf00` | **EXACT MATCH** |
| **Protected USB Manifest** | `D:\TORI-PreUpgrade-Backup\Gate37_13A\20261127_175823Z\manifests\backup-manifest.json` | `D538C5BB32B87C510829BF2CF18655888E94A8A8CA423904F293CAE8FA2CDFC4` | `D538C5BB32B87C510829BF2CF18655888E94A8A8CA423904F293CAE8FA2CDFC4` | **EXACT MATCH** |
| **Protected USB SQLite** | `D:\TORI-PreUpgrade-Backup\Gate37_13A\20261127_175823Z\sqlite\tdm_storage.sqlite` | `FC61C0C5E305DB696413FF71D5D8B87FC9733F78952EFBD2D3A14D1B3C351FE3` | `FC61C0C5E305DB696413FF71D5D8B87FC9733F78952EFBD2D3A14D1B3C351FE3` | **EXACT MATCH** |
| **Live User Partial Chunks** | `C:\Users\ritud\Downloads\**\*.tdm-part` | Exactly 20 partial files | Exactly 20 files present | **EXACT MATCH** |
| **Live Production SQLite** | `%APPDATA%\tori-download-manager\tdm_storage.sqlite` | `5E245A8F58AFF353772AFE14E063FEA555273BB45147D59F54DC38C93F54D9DA` | `5E245A8F58AFF353772AFE14E063FEA555273BB45147D59F54DC38C93F54D9DA` | **STABLE (0 MUTATIONS)** |
| **Companion v1.0.11 Extension**| `F:\TORI\worktrees\gate38_9a-evidence-recovery\extension` | Unmodified published source tree | 100% hash parity | **EXACT MATCH** |

---

## 2. Inviolable Safety Invariants Verified

1. **Zero Production AppData Access:** No process spawned during Gate 38.9A opened or modified `%APPDATA%\tori-download-manager\tdm_storage.sqlite`.
2. **Zero Modification to Drive D: Backup:** Drive `D:\` was accessed strictly in read-only mode for hash verification and cloning into isolated QA directories.
3. **Zero Tampering with User Downloads:** All 20 partial `.tdm-part` download files remain completely untouched on disk.
4. **Clean Worktree Isolation:** All QA activity was confined strictly to `F:\TORI\worktrees\gate38_9a-evidence-recovery` and `F:\TORI\qa\gate38_9a`.
