# TORI Download System V2 — Fast-Track Release Blocker Remediation Report

## 1. Baseline & Isolated Worktree Identity

- **Protected Baseline Commit:** `85518a55d2960029e483879db2f06b4fabc0b3c7`
- **Protected Baseline Worktree:** `F:\TORI\worktrees\gate38_9a-final-closure` (untouched)
- **Protected Original Repository:** `F:\TORI\final tori download manager` (`7f7ff381105477fb3c94cc77c3524879ed01b2bd`, untouched)
- **Protected Staged RC Artifacts:** `F:\TORI\rc\v2-rc1-85518a55` (untouched)
- **New Release Branch (Uncommitted):** `release/v2-fasttrack-rc`
- **New Isolated Worktree:** `F:\TORI\worktrees\v2-fasttrack-release` (`HEAD = 85518a55d2960029e483879db2f06b4fabc0b3c7`, zero reparse points/junctions)

---

## 2. Changed & Added Files (Uncommitted in `v2-fasttrack-release`)

### Modified (`12` tracked files, `+473 / -272` lines)
- `Cargo.toml` — `[workspace.package] version` updated `1.0.9 -> 2.0.0-rc.1`
- `Cargo.lock` — updated `version` ONLY on workspace packages `tdm-cli`, `tdm-core`, `tdm-native-host`, `tori-download-manager` (`1.0.9 -> 2.0.0-rc.1`; zero third-party crate edits)
- `src-tauri/tauri.conf.json` — `"version": "2.0.0-rc.1"` + strict `"app.security.csp"` enabled
- `src-tauri/nsis/hooks.nsh` — added current-user process stops for `tdm-native-host.exe` & `tdm-cli.exe` in `NSIS_HOOK_PREINSTALL` and `NSIS_HOOK_PREUNINSTALL`
- `ui/package.json` — `"version": "2.0.0-rc.1"`
- `ui/package-lock.json` — root `"version"` and `packages[""].version` synced to `"2.0.0-rc.1"` without `npm install`
- `ui/index.html` — removed inline `<style>` & `<script>`; linked `/theme-init.css` and `/theme-init.js`
- `ui/vite.config.ts` — injects `__APP_VERSION__` from `ui/package.json` at build/test time
- `ui/src/updater.ts` — replaced stale `'1.0.4'` fallback with authoritative `FALLBACK_APP_VERSION`
- `ui/src/components/SettingsModal.tsx` — replaced `'1.0.9'` initial state with `FALLBACK_APP_VERSION`; updated Release Notes copy to Download System V2 + Companion `v1.0.11`
- `scripts/generate_release_metadata.js` — removed hardcoded `'1.0.0'`; implemented manifest sync verification, SemVer `> 1.0.9` ordering, RC/stable channel separation, Minisign validation, and stale `v1.0.9` binary rejection
- `scripts/build_nsis_installer.ps1` — removed hardcoded `Set-Location "F:\TORI\final tori download manager"` and junction copying; added `-AuthorizeReleaseBuild`, `-SignUpdater`, `CARGO_INCREMENTAL=0`, and isolated resource override execution

### New Files (Inside Isolated Worktree Only)
- `scripts/prepare_isolated_release_config.ps1`
- `scripts/validate_v2_release_readiness.mjs`
- `ui/public/theme-init.css`
- `ui/public/theme-init.js`
- `ui/src/vite-env.d.ts`
- `docs/reports/V2_FASTTRACK_RELEASE_BLOCKER_REMEDIATION.md` (this report)

---

## 3. Version Source-of-Truth Decision & RC Configuration

- **Published Baseline:** `1.0.9` (git tag `v1.0.9`).
- **Internal Release Candidate Version:** `2.0.0-rc.1` (`Cargo.toml`, `Cargo.lock`, `src-tauri/tauri.conf.json`, `ui/package.json`, `ui/package-lock.json`, and `ui/vite.config.ts` `__APP_VERSION__`).
- **Future Stable Release Target:** `2.0.0` (only after isolated runtime QA passes and explicit owner sign-off).
- **NSIS / Updater Semantics Verified Read-Only:**
  - `tauri-winres-0.3.7` builds numeric `FILEVERSION`/`PRODUCTVERSION` from major/minor/patch (`2.0.0.0`) and preserves `"2.0.0-rc.1"` string metadata.
  - `cargo-tauri` NSIS populates numeric `VIProductVersion = 2.0.0.0` while installer filename & uninstall metadata preserve `2.0.0-rc.1`.
  - `tauri-plugin-updater-2.14.1` compares `semver::Version` (`1.0.9 < 2.0.0-rc.1 < 2.0.0`). Because `2.0.0-rc.1 > 1.0.9`, `scripts/generate_release_metadata.js` enforces channel separation (`rc_latest.json` pointing to `/releases/download/v2.0.0-rc.1/...`, refusing to emit public `latest.json` when prerelease identifiers exist).

---

## 4. Release Metadata Generator Correction

`scripts/generate_release_metadata.js` now:
1. Reads & enforces exact parity across `Cargo.toml`, `src-tauri/tauri.conf.json`, `ui/package.json`, and `ui/package-lock.json`.
2. Requires monotonic SemVer `> 1.0.9`.
3. Refuses prerelease versions on `--channel stable` and refuses missing installers, missing `.sig` files, SHA-256 hex strings masquerading as signatures, KeyID mismatches (`!= CDC23D8CC8DA5397`), cryptographic verify failures, malformed HTTPS URLs, and stale `v1.0.9` Desktop/Host/CLI SHA-256 digests.
4. Emits both `windows-x86_64` and `windows-x86_64-nsis` platform entries matching `tauri-plugin-updater-2.14.1`.

---

## 5. Native Host & CLI Packaging Strategy

- **Junction Isolation:** `v2-fasttrack-release` contains `0` reparse points. Both `scripts/prepare_isolated_release_config.ps1` and `scripts/build_nsis_installer.ps1` fail closed if `resources\bin` or `release` is a junction or if `-ToolsBinDir` points into `F:\TORI\final tori download manager\resources\bin`.
- **Native Host Strategy:** `prepare_isolated_release_config.ps1` nulls out `"../resources/bin/*"` via `--config` RFC 7396 override and binds `$TargetDir\<Profile>\tdm-native-host.exe`, rejecting stale `v1.0.9` (`90cbb76fe03c42b03736df78262b3486068f410d604c664d5e22fd4c7247479f`). Because Gate 38.9B produced a `debug` Host (`02080b21...`), a separate release-profile build (`--release -p tdm-native-host`) is required prior to NSIS release packaging.
- **CLI (`tdm-cli.exe`) Verdict:** Static search confirmed `0` runtime calls to `tdm-cli` inside `crates/tdm-core/src`, `crates/tdm-native-host/src`, `src-tauri/src`, `extension/`, `ui/src/`, and `hooks.nsh`. However, `crates/tdm-cli` was already updated for `DownloadEvent::V2Progress` in the V2 workspace, is listed in `tauri.conf.json` `bundle.resources`, and is expected by installer QA scripts. Therefore `tdm-cli.exe` must be compiled cleanly alongside `tdm-native-host.exe` during the release build (`-p tdm-cli`) and stale `v1.0.9` (`f25c2937...`) is fail-closed rejected.

---

## 6. CSP Security & Related Controls

- Moved inline pre-paint `<style>` and `<script>` from `ui/index.html` into static local assets `ui/public/theme-init.css` and `ui/public/theme-init.js`.
- Replaced `"csp": null` in `src-tauri/tauri.conf.json` with:
  `default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https:; font-src 'self' data:; connect-src 'self' ipc: http://ipc.localhost; object-src 'none'; frame-src 'none'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'`
- `src-tauri/capabilities/default.json` grants no `shell:*`, `fs:*`, or `http:*` permissions; `open_external_url` enforces `validate_http_url_syntax`.
- **Status Boundary:** Static CSP checks passed; actual runtime WebView2 rendering & zero-CSP-violation verification remain `NOT_VERIFIED` until native WebView2 execution in isolated QA.

---

## 7. Updater & NSIS/Rollback Review

- **Updater:** Pubkey KeyID `CDC23D8CC8DA5397` and HTTPS GitHub `latest.json` endpoint verified read-only without accessing private signing material (`SIGNING_PERFORMED=NO`, `PUBLIC_LATEST_JSON_MODIFIED=NO`).
- **NSIS Hooks (`hooks.nsh`):** `NSIS_HOOK_PREINSTALL` and `NSIS_HOOK_PREUNINSTALL` now stop current-user `tdm-native-host.exe` & `tdm-cli.exe` via `FindProcessCurrentUser` / `KillProcessCurrentUser` before binary copy/removal while preserving SQLite history, `.tdm-part` files, downloads, and `\temp\`/`_qa` path guards. Real clean install and `v1.0.9 -> V2` upgrade/rollback rehearsals remain `BLOCKED` pending isolated Windows QA provisioning.

---

## 8. Validation Results & Remaining Blockers

- **Executed & Passed (`10/10` in `scripts/validate_v2_release_readiness.mjs`):**
  - `[PASS] [T01]` Workspace Cargo/Lock/Tauri/UI versions match `2.0.0-rc.1`
  - `[PASS] [T02]` UI fallback versions and V2 release notes synchronized
  - `[PASS] [T03]` SemVer precedence `1.0.9 < 2.0.0-rc.1 < 2.0.0` verified
  - `[PASS] [T04]` Tauri updater pubkey `CDC23D8CC8DA5397` & HTTPS endpoint valid
  - `[PASS] [T05]` `generate_release_metadata.js` fail-closed negative & positive RC manifest fixtures passed
  - `[PASS] [T06]` Restrictive CSP + zero inline scripts/styles in `ui/index.html` verified
  - `[PASS] [T07]` Tauri default capabilities grant zero shell/fs/http permissions
  - `[PASS] [T08]` Isolated `TAURI_CONFIG` resource override + stale Host rejection verified
  - `[PASS] [T09]` NSIS hooks stop current-user helpers cleanly and preserve SQLite/downloads
  - `[PASS] [T10]` `tdm-cli` has 0 desktop/host runtime refs & inherits workspace `2.0.0-rc.1`
- **Additional Static Checks Passed:** Python `tomllib` load of `Cargo.toml` & `Cargo.lock`; `scripts/build_nsis_installer.ps1 -VerifyOnly` and missing-authorization block test (`AUTHORIZATION_BLOCK`).
- **Unverified / Blocked (No Build or Isolated QA Env Yet):** `ui/` Vite/TypeScript build in `v2-fasttrack-release` (no `node_modules` junction created), Cargo `--release` build, NSIS compilation, Ed25519 signing, WebView2 CSP runtime execution, cross-user Named Pipe (`PIPE-03`/`PIPE-02`), Chrome/Edge/Firefox Companion `v1.0.11` E2E, `14,400`-second soak, and clean/`v1.0.9 -> V2` upgrade/rollback rehearsal.

---

## 9. Required Authorizations & Next Action

1. **Isolated Windows QA Environment Authorization (for existing debug QA binaries `F:\TORI\rc\v2-rc1-85518a55\artifacts` or future RC installer):** Approve Option C (separate Windows 10/11 x64 QA PC + credentials) OR Option B (Hyper-V VM on dedicated `>=120 GiB` SSD or `45–50 GiB` on `C:`, Windows 11 ISO, `4 GiB` RAM, dual Windows users).
2. **Release Build & NSIS Packaging Authorization (when ready to compile `2.0.0-rc.1` / `2.0.0` installer):** Authorize `CARGO_INCREMENTAL=0`, release target directory outside constrained `F:` (e.g., secondary SSD or explicit `C:` allocation of `~6-8 GiB`), `npm --prefix ui install --offline` / Vite build, `cargo build --release --locked -p tdm-native-host -p tdm-cli`, `cargo tauri build --bundles nsis`, and optional Minisign signing (`-SignUpdater`).

**Proposed Next Execution Command (after owner QA environment authorization or release build target approval):**
```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File "F:\TORI\worktrees\v2-fasttrack-release\scripts\build_nsis_installer.ps1" -TargetDir "<APPROVED_RELEASE_TARGET_DIR>" -ToolsBinDir "F:\TORI\rc\v2-rc1-85518a55\artifacts\bin" -AuthorizeReleaseBuild
```
