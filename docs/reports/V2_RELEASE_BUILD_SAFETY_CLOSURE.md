# TORI Download System V2 — `2.0.0-rc.1` Release Build Safety Closure

**Release Worktree:** `F:\TORI\worktrees\v2-fasttrack-release`  
**Branch:** `release/v2-fasttrack-rc` (uncommitted remediation state)  
**Baseline Commit:** `85518a55d2960029e483879db2f06b4fabc0b3c7`  

---

## 1. Confirmed Defects Closed In This Phase

1. **NSIS Process Ownership & Anti-TOCTOU Gap (`hooks.nsh`):**
   - **Defect Found:** `src-tauri/nsis/hooks.nsh` called `nsis_tauri_utils::FindProcessCurrentUser` + `KillProcessCurrentUser` for `tdm-native-host.exe`, `tdm-cli.exe`, and `tori-download-manager.exe`. PE export inspection confirmed `nsis_tauri_utils.dll` exposes only basename+SID matching (`FindProcess`, `FindProcessCurrentUser`, `KillProcess`, `KillProcessCurrentUser`, `RunAsUser`, `SemverCompare`, `StrReplace`), lacking path, junction/reparse, file-identity, held-handle PID-reuse, and graceful shutdown guarantees.
   - **Correction Made:** Added pure-`std` Win32 workspace binary `crates/tdm-process-guard` (`Cargo.toml`, `Cargo.lock`, `src-tauri/tauri.conf.json` resource `bin/tdm-process-guard.exe`) and replaced ALL `FindProcessCurrentUser` / `KillProcessCurrentUser` calls in `hooks.nsh` with fail-closed `tdm-process-guard.exe` execution:
     - `NSIS_HOOK_PREINSTALL` embeds `tdm-process-guard.exe` into `$PLUGINSDIR\tdm-process-guard.exe` (`$%TDM_PROCESS_GUARD_BIN%`) and aborts fail-closed (`Abort`) if identity cannot be proven or a cross-user/access-denied lock occurs.
     - `tdm-process-guard` pins `HANDLE`s via `OpenProcess`, checks `EqualSid` (`TokenUser`), verifies live `QueryFullProcessImageNameW` + canonical `GetFinalPathNameByHandleW` (boundary-exact match, no substring, no UNC, blocks `FILE_ATTRIBUTE_REPARSE_POINT`), verifies `BY_HANDLE_FILE_INFORMATION` (`VolumeSerial` + `FileIndex`), re-verifies `GetProcessTimes` creation `FILETIME` across query & termination handles to defeat PID reuse, attempts graceful `EnumWindows` + `PostMessageW(WM_CLOSE)` before bounded `TerminateProcess`, and protects foreign same-user `tori-download-manager.exe` instances (`ExitCode 32`) BEFORE Tauri's embedded upstream `CheckIfAppIsRunning` macro executes.
   - **Honest Runtime Boundary:** `tdm-process-guard.exe` has NOT been compiled yet (`NO RELEASE BUILD`); native Win32 execution and NSIS install/upgrade tests remain `NOT_VERIFIED` (`NSIS_RUNTIME_IDENTITY_VERIFICATION_PENDING`).

2. **CSP tightening & relative asset paths (`tauri.conf.json`, `ui/index.html`):**
   - Verified `ui/src` contains `0` `<video>`, `<audio>`, `<iframe>`, `<embed>`, `<object>`, `eval()`, `new Function`, or `blob:` / `URL.createObjectURL` usages, and `255` JSX inline `style={{ ... }}` props requiring `style-src 'self' 'unsafe-inline'`.
   - Tightened `tauri.conf.json` CSP (`img-src 'self' data: https:`, removing unused `blob:`) and updated `ui/index.html` to `./theme-init.css` and `./theme-init.js` matching `vite.config.ts` (`base: './'`). Actual WebView2 runtime compatibility remains `NOT_VERIFIED`.

3. **Release Resource Override & Non-Debug Enforcement (`prepare_isolated_release_config.ps1`, `build_nsis_installer.ps1`, `generate_release_metadata.js`):**
   - Excluded Gate 38.9B debug QA hashes (`5521b84b...`, `02080b21...`) and stale `v1.0.9` hashes (`90cbb76f...`, `f25c2937...`) in `-Profile release` and `generate_release_metadata.js` (`UPD-11`), enforced `PE32+` `x86_64` (`0x8664` / `0x020b`) header validation (`UPD-07`), and added `build-provenance.json` emission in `build_nsis_installer.ps1`.
   - Verified `tdm-cli` (`crates/tdm-cli`) has `0` runtime callers inside Desktop/NativeHost/Extension while aligned to `2.0.0-rc.1` (`download` CLI compatibility kept intact for release installer QA scripts).

4. **Storage Feasibility Assessment (`Phase H`):**
   - Current measured free space: `F:` = `18.641 GiB` (mandatory reserve `10.000 GiB`, headroom `8.641 GiB`), `C:` = `57.29 GiB`–`57.72 GiB`, `D:` = `26.649 GiB` (protected USB backup).
   - Empirical baseline sizes: `F:\TORI\targets\gate38_9b-v2-desktop` (`debug`, 2 bins) = `6.205 GiB`; pre-cleanup historical `target/release` (`pre_cleanup_stats.json`) = `6.913 GiB` (`7,423,246,291` bytes) + NSIS bundle/compression/staging/logs = **`~9.000 GiB` conservative peak**.
   - **Strategy Matrix:**
     - **Strategy A (New target on `F:`):** **BLOCKED** (`18.641 - 9.000 = 9.641 GiB < 10.000 GiB`).
     - **Strategy B (Reuse Gate 38.9B `F:\TORI\targets\gate38_9b-v2-desktop`):** Not recommended (mutates historical Gate 38.9B artifact and still adds ~`5-7 GiB` release deps/bundle on `F:`).
     - **Strategy C (Separate External/Secondary SSD, `>= 50 GiB` free):** **APPROVED ARCHITECTURE / RECOMMENDED** (`0 GiB` F: Cargo growth).
     - **Strategy D (Separate Windows Build/QA Machine):** **RECOMMENDED** (`0 GiB` host growth; also solves isolated browser/pipe/soak QA).

---

## 2. Exact Proposed Future Release-Build Commands (Requires Separate Owner Approval)

Prerequisites before executing:
1. Owner approves immutable source snapshot (either an authorized commit on `release/v2-fasttrack-rc` OR exported `git diff` + archive hash provenance).
2. Owner supplies an approved target path off `F:` (`<APPROVED_TARGET_DIR>` on external SSD / separate QA build PC, or explicit `C:` authorization) AND explicit approval for UI deps (`ui\node_modules`), release compile, and (separately) Minisign signing.

```powershell
# 1. Preflight & verification on approved target path (non-mutating):
powershell -NoProfile -ExecutionPolicy Bypass -File "F:\TORI\worktrees\v2-fasttrack-release\scripts\build_nsis_installer.ps1" `
  -TargetDir "<APPROVED_TARGET_DIR>" `
  -ToolsBinDir "F:\TORI\rc\v2-rc1-85518a55\artifacts\bin" `
  -VerifyOnly

# 2. Authorized release-profile UI + Native Host + CLI + Process Guard + NSIS build (unsigned first for verification):
$env:CARGO_INCREMENTAL = "0"
# Ensure ui\node_modules is present inside isolated worktree via approved offline/clean install before build:
powershell -NoProfile -ExecutionPolicy Bypass -File "F:\TORI\worktrees\v2-fasttrack-release\scripts\build_nsis_installer.ps1" `
  -TargetDir "<APPROVED_TARGET_DIR>" `
  -ToolsBinDir "F:\TORI\rc\v2-rc1-85518a55\artifacts\bin" `
  -AuthorizeReleaseBuild

# 3. Verify built binaries + compile/run tdm-process-guard unit tests on target dir:
cargo test --manifest-path "F:\TORI\worktrees\v2-fasttrack-release\Cargo.toml" --target-dir "<APPROVED_TARGET_DIR>" --locked --offline -p tdm-process-guard

# 4. Separate authorization step — Minisign signing + non-public RC metadata generation:
powershell -NoProfile -ExecutionPolicy Bypass -File "F:\TORI\worktrees\v2-fasttrack-release\scripts\build_nsis_installer.ps1" `
  -TargetDir "<APPROVED_TARGET_DIR>" `
  -ToolsBinDir "F:\TORI\rc\v2-rc1-85518a55\artifacts\bin" `
  -AuthorizeReleaseBuild -SignUpdater

node "F:\TORI\worktrees\v2-fasttrack-release\scripts\generate_release_metadata.js" `
  --project-root "F:\TORI\worktrees\v2-fasttrack-release" `
  --channel rc `
  --out-dir "<APPROVED_RC_STAGE_DIR>" `
  --installer-dir "<APPROVED_TARGET_DIR>\release\bundle\nsis" `
  --bin-dir "<APPROVED_TARGET_DIR>\release"
```
