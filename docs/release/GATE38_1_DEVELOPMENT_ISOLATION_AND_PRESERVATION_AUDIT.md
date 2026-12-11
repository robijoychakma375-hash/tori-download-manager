# TORI Download Manager — Gate 38.1 Development Isolation & Preservation Audit
## Phase 1A Six-Fixture Classification · Phase 18 Host, SQLite, Backup & Git Preservation Evidence

- **Gate:** Gate 38.1 — Download System V2 Foundation Implementation
- **Audit Mode:** Live cryptographic & Git verification executed post-implementation and post-testing

---

## 1. Git Worktree & Branch Isolation

| Item | Verified Value | Status |
| :--- | :--- | :---: |
| **Original Active Worktree** | `F:\TORI\final tori download manager` | **UNCHANGED** |
| **Original Active Branch** | `ci/gate37_3-clean-windows-qa-pr` | **UNCHANGED** |
| **Original Active HEAD** | `7f7ff381105477fb3c94cc77c3524879ed01b2bd` | **UNCHANGED** |
| **Source Baseline Commit** | `af11fe28dff52aa2028231975da4a4c28e49dd44` (`release/gate36_3-desktop-v109-public-stable`) | **VERIFIED (`0` source diff vs tag `v1.0.9` `b60770b`)** |
| **New Isolated Worktree** | `F:\TORI\worktrees\gate38_1-download-system-v2` | **CREATED SAFELY** |
| **New Feature Branch** | `feature/gate38_1-download-system-v2-foundation` (merge-base = `af11fe2`) | **ISOLATED / LOCAL ONLY** |
| **Dedicated `CARGO_TARGET_DIR`** | `F:\TORI\targets\gate38_1` (`40.71 GB` free on `F:\` pre-run) | **ISOLATED (`target\_oem_state_backups` untouched; zero `cargo clean`)** |
| **Remote Push / History Rewrite / Force Ops** | None | **`0` executed** |

---

## 2. Phase 1A — Six Historical Media Fixtures Audit (`crates/tdm-core/`)

All six `.m4s` / `.webm` files committed in `af11fe2` under `crates/tdm-core/` were inspected, hashed, cross-referenced against all tests and `src-tauri/tauri.conf.json`, and **strictly preserved untouched (`0` deleted, `0` modified)** in both worktrees:

| Filename (`crates/tdm-core/`) | Tracked in `af11fe2`? | Size (B) | SHA-256 | Referenced by Tests / Packaging? | Classification |
| :--- | :---: | :---: | :--- | :--- | :--- |
| `chunk-stream0-00001.m4s` | Yes | 6,667 | `b2260da40c70c9d04e0b2aec87b8afd44d723dacff72402b2c7aa8adeb38e8d7` | No (`gate5_dash_tests` & `verify_gate14_4_9` generate their own files in temp/target dirs; `tauri.conf.json` does not bundle `crates/tdm-core/`) | `UNREFERENCED_HISTORICAL_ARTIFACT` |
| `chunk-stream0-00001.webm` | Yes | 7,373 | `20a559bc2e4804113a376545de3ba9b4361890984af64862ac3947d2985b647b` | No (`0` references; not packaged) | `UNREFERENCED_HISTORICAL_ARTIFACT` |
| `chunk-stream1-00001.m4s` | Yes | 4,637 | `dcb335a97b3e25ed18be283abc2258a229649676f50bb3cec41c3883a9c38dfa` | No (generated dynamically in `target/dash_vod_fixture`; not packaged) | `UNREFERENCED_HISTORICAL_ARTIFACT` |
| `init-stream0.m4s` | Yes | 815 | `22fa166ba4a8ef2a322372725a5b314439b0dabd137bb81c935a1ebdd4966d53` | No (generated dynamically; not packaged) | `UNREFERENCED_HISTORICAL_ARTIFACT` |
| `init-stream0.webm` | Yes | 371 | `991af9b87a0da32433dd3b60cbb4e5708e06239de76c9364afc6447737c40c97` | No (`0` references; not packaged) | `UNREFERENCED_HISTORICAL_ARTIFACT` |
| `init-stream1.m4s` | Yes | 764 | `e1b5f9cc8a2e3bd04a73bb79ba3687eb907b6c872244b3804792f97d592549eb` | No (generated dynamically; not packaged) | `UNREFERENCED_HISTORICAL_ARTIFACT` |

- **Packaging Risk:** `NONE` (`src-tauri/tauri.conf.json` bundles only explicit paths under `../resources/`).
- **Future Cleanup Proposal:** In a future owner-approved housekeeping commit, these 6 files (`20,627 B` total, leftover CWD outputs from historical FFmpeg `-f dash` runs) may be removed safely via `git rm` once explicitly authorized. Preserved `100%` untouched in Gate 38.1 (`ACTIVE_WT_SIX_FIXTURES_EXACT_MATCH = True`, `NEW_WT_SIX_FIXTURES_EXACT_MATCH = True`).

---

## 3. Production Host, SQLite, Partial Payloads & `D:\` Backup Preservation

| Protected Asset | Verification Result | Gate 38.1 Mutation? |
| :--- | :--- | :---: |
| **Installed Desktop `v1.0.9`** (`%LOCALAPPDATA%\TORI Download Manager\tori-download-manager.exe`) | SHA-256 `65ee31ccd6b0a1a88f823844966bd64fb9832ac9ef589087823c65417c91e999` (exact match) | **NO** |
| **Installed Native Host `v1.0.9`** (`%LOCALAPPDATA%\TORI Download Manager\bin\tdm-native-host.exe`) | SHA-256 `90cbb76fe03c42b03736df78262b3486068f410d604c664d5e22fd4c7247479f` (exact match) | **NO** |
| **Windows Registry & Native Messaging Manifests** | Zero registry or manifest tools executed | **NO** |
| **Production SQLite** (`%APPDATA%\tori-download-manager\tdm_storage.sqlite`) | Main file SHA-256 `4a2d77719d965d651e9fdb0fb84777b20a0eeb4d4482715673400ff125ce9f66` (`2,715,648 B`); WAL changed from `2,525,592 B` -> `3,543,232 B` strictly from natural live owner Desktop `v1.0.9` runtime activity. Zero Gate 38.1 process opened production `%APPDATA%` (enforced by fail-closed `forbid_production_appdata: true` guard and ephemeral `TempDir` isolation). | **NO (0 Gate 38.1 writes)** |
| **21 Historical Partial `.tdm-part` Files** | Zero Gate 38.1 code or test targeted owner download directories (`11,975,202,428 B` logical protected) | **NO** |
| **Protected `D:\` USB Backup** (`D:\TORI-PreUpgrade-Backup\Gate37_13A\20261127_175823Z`) | Manifest SHA-256 `d538c5bb32b87c510829bf2cf18655888e94a8a8ca423904f293cae8fa2cdfc4` (exact match); free space `28,614,324,224 B` (exact match); read-only copy of snapshot into `%TEMP%` deleted immediately after verification. | **NO** |
| **Public Releases / Website / Signing Keys / External Tools Manifest Rev 2 / VMs** | Zero operations executed | **NO** |
