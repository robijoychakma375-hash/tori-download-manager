# GATE 38.3 — PRODUCTION PRESERVATION AUDIT

- **Audit Timestamp:** `2026-11-28`
- **Audit Mode:** Independent read-only post-build/post-test verification across Git repositories, installed Desktop `v1.0.9`, production SQLite, protected partial downloads, historical media fixtures, `D:` USB backup, and `F:` storage budget.

---

## 1. Git Repositories & Historical Checkpoints

| Asset | Path | Expected Identity | Observed Post-Gate Identity | Modified? |
| :--- | :--- | :--- | :--- | :---: |
| **Original Protected Repo** | `F:\TORI\final tori download manager` | `ci/gate37_3-clean-windows-qa-pr` @ `7f7ff381105477fb3c94cc77c3524879ed01b2bd` | `7f7ff381105477fb3c94cc77c3524879ed01b2bd` (`73` pre-existing dirty lines preserved) | **NO** |
| **Gate 38.1 Worktree** | `F:\TORI\worktrees\gate38_1-download-system-v2` | `e305a1bc1b9d50d05f38a73dcaa08aaed3d4678d` | `e305a1bc1b9d50d05f38a73dcaa08aaed3d4678d` (pre-existing owner editor files untouched) | **NO** |
| **Gate 38.2 Worktree** | `F:\TORI\worktrees\gate38_2-media-discovery-v2` | `f73272edc311f516b4220a917e1caabc41f215d3` (`0` dirty) | `f73272edc311f516b4220a917e1caabc41f215d3` (`0` dirty) | **NO** |
| **Gate 38.3 Worktree (New)** | `F:\TORI\worktrees\gate38_3-format-selection-v2` | Branched from `f73272edc311f516b4220a917e1caabc41f215d3` | `feature/gate38_3-format-selection-v2` (isolated new worktree; `0` Cargo dep changes) | **NEW ISOLATED** |

---

## 2. Installed Desktop `v1.0.9` & Native Host Binaries

| Binary (`%LOCALAPPDATA%\TORI Download Manager`) | Size (Bytes) | Expected SHA-256 | Observed Post-Gate SHA-256 | Match? |
| :--- | ---: | :--- | :--- | :---: |
| `tori-download-manager.exe` | `32,290,304` | `65ee31ccd6b0a1a88f823844966bd64fb9832ac9ef589087823c65417c91e999` | `65ee31ccd6b0a1a88f823844966bd64fb9832ac9ef589087823c65417c91e999` | **EXACT** |
| `bin\tdm-native-host.exe` | `19,449,344` | `90cbb76fe03c42b03736df78262b3486068f410d604c664d5e22fd4c7247479f` | `90cbb76fe03c42b03736df78262b3486068f410d604c664d5e22fd4c7247479f` | **EXACT** |

---

## 3. Production SQLite, Protected Downloads & USB Backup

- **Production SQLite (`%APPDATA%\tori-download-manager\tdm_storage.sqlite` — read-only inspection):**
  - `PRAGMA user_version = 0` (no migration executed on production DB).
  - `downloads = 56`, `download_chunks = 516`, `orphans = 13`, `engine_settings = 9`.
  - Zero Gate 38.3 processes opened production SQLite for writing.
- **Protected Partial Downloads:** `20` live `.tdm-part` files (`11,796,632,636` bytes logical total) — **UNTOUCHED**.
- **Finalized Historical Download (`02b2bc4a-72a5-4aeb-a153-3fbc24c19438`):** `state = completed`, `exists = true`, `178,569,792` bytes exact — **UNTOUCHED**.
- **`D:` USB Backup (`D:\TORI-PreUpgrade-Backup\Gate37_13A\20261127_175823Z`):**
  - `manifests\backup-manifest.json` SHA-256: `d538c5bb32b87c510829bf2cf18655888e94a8a8ca423904f293cae8fa2cdfc4` (**EXACT**).
  - `D:\` free space: `28,614,324,224` bytes (`26.65 GiB`) — **IMMUTABLE**.
- **Six Historical `.m4s`/`.webm` Media Fixtures (`crates/tdm-core/`):** All 6 SHA-256 hashes verified exact in both original repo and Gate 38.3 worktree (`b2260da40c70...`, `20a559bc2e48...`, `dcb335a97b3e...`, `22fa166ba4a8...`, `991af9b87a0d...`, `e1b5f9cc8a2e...`).

---

## 4. Storage Budget, Cargo Reuse & Public Deployment Checks

- **`F:\` Free Space Before Gate 38.3:** `100,790,566,912` bytes (`93.87 GiB`).
- **`F:\` Free Space After Gate 38.3:** `95,194,537,984` bytes (`88.66 GiB`) — incremental compilation delta `5.21 GiB`.
- **Cargo Target Reused:** `F:\TORI\targets\gate38_2` (`CARGO_TARGET_DIR=F:\TORI\targets\gate38_2`).
- **Cargo Cleanup Executed:** `NO` (`0` `cargo clean`, `0` deleted incremental caches, `target\_oem_state_backups` untouched).
- **Public Release / Website / Companion / External Tools Manifest Rev 2 / Signing Keys:** **NONE MODIFIED OR DEPLOYED**.
