# TORI Download Manager — Gate 38.1 Rust Test & Regression Matrix
## Complete New V2 Foundation Matrix (`45/45` + Cloned DB Drill) · `v1.0.9` Regression Verification · Static Analysis

- **Gate:** Gate 38.1 — Download System V2 Foundation Implementation
- **Toolchain:** `rustc 1.98.0 (88d9e12ae 2026-08-18)` · `cargo 1.98.0 (797e8a9bc 2026-08-05)`
- **Isolated `CARGO_TARGET_DIR`:** `F:\TORI\targets\gate38_1`

---

## 1. New Gate 38.1 Foundation Test Matrix (`45/45` + `1/1` Real Clone Drill PASS)

| Suite File | Required IDs | Executed | Passed | Failed | Ignored | Notes |
| :--- | :--- | :---: | :---: | :---: | :---: | :--- |
| `gate38_1_domain_and_state_tests.rs` | `DOM-01..08`, `STM-01..10`, `PRG-01..05` | 23 | **23** | 0 | 0 | Exhaustive 14×14 state transition matrix, immutable `TaskPlan`, stale `RunId`, unknown-total & `< 100%` guards |
| `gate38_1_migrations_and_concurrency_tests.rs` | `DB-01..10` | 10 | **10** | 0 | 1* | `v0->v1->v2` additive migrations, `VACUUM INTO` snapshot with WAL, rollback, exact 13-orphan parity, 40-task `AsyncDatabase` stress |
| `gate38_1_migrations_and_concurrency_tests.rs` (`--ignored`) | External Gate 37.13A clone drill | 1 | **1** | 0 | 0 | Executed against disposable `%TEMP%` copy of Gate 37.13A snapshot (`56`/`531`/`7`/`3`/`36` + exact `13` orphans byte-identical) |
| `gate38_1_security_foundation_tests.rs` | `SEC-01..12` | 12 | **12** | 0 | 0 | SSRF, `TORI_ALLOW_LOOPBACK` narrowing, `169.254.169.254` block, DNS rebinding, 5-hop redirect limit, real Windows `mklink /J` NTFS junction rejection, secret redaction |
| **Total Gate 38.1 New Tests** | **All Phase 13 IDs** | **46** | **46** | **0** | **0** | **`100% PASS`** |

*\*`db_external_clone_migration_verification` is marked `#[ignore]` by default so standard `cargo test` has zero external filesystem dependency; executed explicitly with `TORI_G38_1_CLONE_DB_PATH` pointing to an ephemeral `%TEMP%` clone and PASSED.*

---

## 2. Existing `v1.0.9` Regression Test Matrix (Zero Gate 38.1 Regressions)

| Crate / Integration Suite | Passed | Failed | Ignored | Root Cause / Status |
| :--- | :---: | :---: | :---: | :--- |
| `tdm-core --lib` (unit tests) | **61** | 0 | 0 | PASS (`0` regressions) |
| `tdm-cli` | **0** | 0 | 0 | Compiled & linked cleanly (`0` regressions) |
| `tdm-native-host` (unit + `host_tests` + `server_tests` + `referer` + `user_agent` + `gate15_1` + `gate27_8`) | **32** | 0 | 0 | PASS — 100% Companion `v1.0.11`, Native Messaging & `V106-SEC-01..04` intact |
| `deterministic_media_resolver_tests` | **4** | 0 | 0 | PASS (`TORI_ALLOW_LOOPBACK=1` compatible after narrowing!) |
| `external_tools_security_matrix_tests` | **5** | 0 | 0 | PASS (Ed25519 + OpenPGP keyring intact) |
| `gate2_adaptive_tests` | **8** | 0 | 0 | PASS |
| `gate4_hls_tests` | **9** | 0 | 0 | PASS |
| `gate5_dash_tests` | **9** | 0 | 0 | PASS |
| `gate6_torrent_tests` | **8** | 0 | 0 | PASS |
| `gate7_live_tests` | **8** | 0 | 0 | PASS |
| `gate8_protocol_matrix_tests` | **8** | 0 | 0 | PASS |
| `gate12_7_folder_and_category_tests` | **2** | 0 | 0 | PASS |
| `gate15_1_format_cache_tests` | **8** | 0 | 0 | PASS |
| `gate17_4_queue_recovery_tests` | **9** | 0 | 0 | PASS |
| `gate17_4_2_scheduler_tests` | **10** | 0 | 0 | PASS |
| `gate26_1_large_file_and_handoff_tests` | **4** | 0 | 0 | PASS |
| `gate27_5_large_mkv_capture_tests` | **9** | 0 | 0 | PASS |
| `gate27_8_mkv_classification_tests` | **5** | 0 | 0 | PASS |
| `gate29_2_progress_backend_tests` | **3** | 0 | 0 | PASS |
| `gate29_5_2_resolver_priority_tests` | **10** | 0 | 0 | PASS |
| `gate35_2_content_range_tests` | **11** | 0 | 0 | PASS |
| `gate35_2_startup_and_tray_tests` | **5** | 0 | 0 | PASS |
| `gate35_security_hardening_tests` | **10** | 0 | 0 | PASS |
| `integration_tests` | **9** | 0 | 0 | PASS |
| `external_tools_updater_tests` | **3** | 8* | 0 | *Pre-existing fresh-worktree precondition:* `.gitignore`d `resources/bin/ffmpeg.exe` is untracked in Git and absent in fresh worktree (`Os { code: 3, NotFound }`). **Zero Gate 38.1 regression.** |
| `updater_cryptography_tests` | **7** | 4* | 0 | *Pre-existing fresh-worktree precondition:* `.gitignore`d historical `release/v1.0.{5,6,7,8}-rc/*.exe` installers are untracked in Git; `v1.0.9` RC & signature rejection tests PASSED. **Zero Gate 38.1 regression.** |
| `gate10_5`, `gate12_5`, `gate12_8`, `gate12_9*`, `gate8_stress_tests`, `speed_audit_tests` | — | — | Not Run | Intentionally not run: external live-YouTube / heavy legacy stress suites excluded per Gate 38.1 Section 4 ("Running live benchmarks against external websites: Prohibited"; superseded for local baseline by `gate38_1_perf_baseline_tests`). |
| **Total Existing `v1.0.9` Executed** | **257** | **12*** | **0** | **0 Gate 38.1 Regressions** |

---

## 3. Build, Format & Static Analysis Verification

- **`rustfmt --edition 2021 --check` (all Gate 38.1 files):** **`PASS`** (`exit = 0`).
- **`cargo check -p tdm-core -p tdm-cli -p tdm-native-host --tests`:** **`PASS`** (`exit = 0`).
- **`cargo check -p tori-download-manager --tests`** (with `TAURI_CONFIG='{"bundle":{"resources":[]},"build":{"frontendDist":"../ui/public"}}'`): **`PASS`** (`exit = 0`, verifies `src-tauri/src/lifecycle.rs`).
- **`cargo clippy` on all Gate 38.1 files (`src/v2/*`, `db/{migrations,actor,repo,schema}`, `resolver/ssrf`, `engine/client`, `live/recorder`, `gate38_1_*` tests):** **`0` warnings** (`GATE38_1_TOTAL_CLIPPY_WARNINGS=0`). *(Note: untouched historical `v1.0.9` files emit pre-existing `rustc 1.98` clippy lints in `engine/writer.rs`, `engine/manager.rs`, `tools/providers.rs`, `tools/trust.rs`, and older tests — left untouched to maintain strict Gate 38.1 scope.)*
- **Frontend Build (`ui/`):** Not applicable in Gate 38.1 (zero frontend source files modified; scheduled for Gate 38.4).
