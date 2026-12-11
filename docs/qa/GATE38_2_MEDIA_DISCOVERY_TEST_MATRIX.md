# GATE 38.2 — MEDIA DISCOVERY TEST & REGRESSION MATRIX

All tests below were actually executed inside the isolated worktree `F:\TORI\worktrees\gate38_2-media-discovery-v2` with `CARGO_TARGET_DIR=F:\TORI\targets\gate38_2`.

---

## 1. Gate 38.2 Automated QA Matrix (`50/50` PASSED, `0` Failed)

| Suite / Target | Test IDs Covered | Executed | Passed | Failed | Ignored | Result |
|---|---|---:|---:|---:|---:|---|
| `gate38_2_input_and_youtube_tests` | `INP-01..INP-08`, `YT-01..YT-10` | 18 | 18 | 0 | 0 | PASS |
| `gate38_2_streaming_and_live_tests` | `STR-01..STR-10`, `LIVE-01..LIVE-06` | 10 | 10 | 0 | 0 | PASS |
| `gate38_2_bounded_and_probe_tests` | `BND-01..BND-09`, `PRB-01..PRB-08` | 8 | 8 | 0 | 0 | PASS |
| `gate38_2_cancellation_and_coordinator_tests` | `CAN-01..CAN-08`, `CMP-01..CMP-08` | 7 | 7 | 0 | 0 | PASS |
| `gate38_2_cache_v3_migration_tests` (default) | `DB3-01..DB3-12` | 5 | 5 | 0 | 1* | PASS |
| `gate38_2_cache_v3_migration_tests` (`--ignored`) | Disposable `%TEMP%` Gate 37.13A clone `v0 -> v3` | 1 | 1 | 0 | 0 | PASS |
| `gate38_2_discovery_bench_tests` (debug & `--release`) | Phase 17 Benchmarks `1..12` | 1 | 1 | 0 | 0 | PASS |
| **Total Gate 38.2 New Tests** | **All 74 required Phase 15 IDs + Clone + 12 Benchmarks** | **50** | **50** | **0** | **0** | **PASS** |

*\*Note: The single `#[ignore]`d test (`db3_external_clone_v0_to_v3_migration_verification`) was explicitly executed against an ephemeral `%TEMP%` clone and passed.*

### Real Defect Caught & Remediated During QA
- During initial execution of `str_04_and_str_06_dash_static_mpd_with_video_audio_and_subtitles`, self-closing `<AdaptationSet id="t0" contentType="text" mimeType="text/vtt" lang="en"/>` returned 0 subtitles because `crates/tdm-core/src/dash/parser.rs` did not push `Event::Empty("AdaptationSet")` or `Event::Empty("Representation")` onto their parent vectors. Fixed cleanly in `dash/parser.rs`, after which both `gate38_2_streaming_and_live_tests` (`10/10`) and `gate5_dash_tests` (`9/9`) passed with zero regressions.

---

## 2. Gate 38.1 Regression Verification (`45/45` PASSED, `0` Failed)

| Target | Executed | Passed | Failed | Ignored | Notes |
|---|---:|---:|---:|---:|---|
| `gate38_1_domain_and_state_tests` | 23 | 23 | 0 | 0 | PASS |
| `gate38_1_security_foundation_tests` | 12 | 12 | 0 | 0 | PASS (`SEC-01..12`, incl. NTFS junction escape) |
| `gate38_1_migrations_and_concurrency_tests` | 10 | 10 | 0 | 1* | PASS (version expectations updated `2 -> LATEST_SCHEMA_VERSION (3)`) |
| `gate38_1_perf_baseline_tests` | 0 | 0 | 0 | 1* | `#[ignore]`d Gate 38.1 baseline |
| **Total Gate 38.1 Regressions** | **45** | **45** | **0** | **2** | **PASS** |

*\*Note: `db_external_clone_migration_verification` (`v0 -> v2`) is superseded by Gate 38.2's executed `db3_external_clone_v0_to_v3_migration_verification` (`v0 -> v3`).*

---

## 3. Existing `v1.0.9` Regression Suite & Phase 16 Historical Fixture Resolution (`314/314` PASSED, `0` Regressions)

| Scope | Executed | Passed | Failed | Notes |
|---|---:|---:|---:|---|
| `tdm-core --lib` + `tdm-cli` + `tdm-native-host` | 93 | 93 | 0 | PASS (`61` lib + `tdm-cli` + `tdm-native-host`) |
| 28 non-fixture `tdm-core` integration suites | 190 | 190 | 0 | PASS (includes `gate4_hls`, `gate6_torrent`, `gate7_live`, `gate15_1_format_cache`, `gate35_security_hardening`, etc.) |
| `gate5_dash_tests` | 9 | 9 | 0 | PASS |
| **Phase 16 Before Temp Provisioning:** `external_tools_updater_tests` + `updater_cryptography_tests` | 22 | 10 | 12 | Reproduced exact 12 missing `.gitignore`d binary fixture failures from Gate 38.1 (`8` updater + `4` crypto) |
| **Phase 16 After Verified Local Provisioning (and Cleaned Up):** `external_tools_updater_tests` | 11 | 11 | 0 | PASS (`resources/bin/{ffmpeg,ffprobe,yt-dlp}.exe` SHA-256 verified from owner's local repo, temporarily provisioned, then deleted) |
| **Phase 16 After Verified Local Provisioning (and Cleaned Up):** `updater_cryptography_tests` | 11 | 11 | 0 | PASS (`release/v1.0.{5,6,7,8}-rc` + `v1.0.5-v1.0.9-final-rc` verified from owner's local repo, temporarily provisioned, then deleted) |
| **Grand Total Existing `v1.0.9` Verified** | **314** | **314** | **0** | **0 New Regressions; 12/12 Missing-Fixture Cases Independently Confirmed Non-Regressions** |

### Verified Local Fixture SHA-256 Fingerprints (Phase 16 Audit)
- `resources/bin/ffmpeg.exe` (`145,858,048 B`): `b9989f24e63be74e72aa45fec10a114ce660b562e4303d5f296f4fc8ba7cc896`
- `resources/bin/ffprobe.exe` (`145,645,568 B`): `73842bee6f270e85b2ab6fc3cfa715f614f16ad16700f5de6a9c1a2865cacf00`
- `resources/bin/yt-dlp.exe` (`17,840,399 B`): `66674953fe251b89f4d08c5f0e35e0728679bd67ab3d7d05c0562af101dd3e7a`
- `release/v1.0.5-rc/TORI Download Manager_1.0.5_x64-setup.exe` (`117,783,770 B`): `cab4156fc85a42ce74d5d4292e2976223ba14ad4c8e7d5bbfea533e4ca72f3cb`
- `release/v1.0.6-rc/TORI Download Manager_1.0.6_x64-setup.exe` (`117,794,132 B`): `c29ee1080b0c3587d29a2e95fd4374524d49fc16055dfa74f9f66554161c6c7c`
- `release/v1.0.7-rc/TORI Download Manager_1.0.7_x64-setup.exe` (`118,097,450 B`): `142e4528410a70c43cf7166acda87d8b27e293348237113b2350a025467966cb`
- `release/v1.0.8-rc/TORI Download Manager_1.0.8_x64-setup.exe` (`118,132,865 B`): `659f5f239c80510d4e2da8d50a7f2ab92e1ba6a48fa63cd6c7ad2604078a5c02`

All temporary fixture copies were deleted immediately after verification so zero untracked binaries remain in the Gate 38.2 worktree.

---

## 4. Build, Lint & Format Verification

- **`rustfmt --edition 2021 --check`** (all 17 Gate 38.2 source/test files): **PASS (`exit 0`)**.
- **`cargo clippy -p tdm-core --lib --test gate38_2_*`**: **PASS (`0` warnings introduced by Gate 38.2; `6` pre-existing untouched `v1.0.9` warnings)**.
- **`cargo clippy -p tori-download-manager --tests`** (with `TAURI_CONFIG` override): **PASS (`0` Gate 38.2 warnings; `2` pre-existing `src-tauri` + `7` pre-existing `tdm-native-host` warnings)**.
- **`cargo check -p tori-download-manager --tests`**: **PASS (`exit 0`)**, proving all 61 legacy Desktop commands and 3 additive V2 discovery commands compile cleanly.
- **Not Tested / Separate Scope:** Live public internet YouTube extraction was intentionally omitted from deterministic acceptance per Phase 17 ("Do not benchmark live YouTube as if it were reproducible").
