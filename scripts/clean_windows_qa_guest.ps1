<#
.SYNOPSIS
  TORI Download Manager — Gate 37.2 Hardened Clean Windows 10/11 & CI Smoke Release QA Guest Harness
.DESCRIPTION
  Runs strictly inside a disposable clean Windows 10/11 Client VM OR an ephemeral Windows Server CI runner.
  Security & Reliability Controls:
    - Enforces safe disposable -TestRoot normalization (blocks drive roots, Windows/User profiles & '..' traversal).
    - Enforces exact -RequiredEnvironmentClass match (WINDOWS_SERVER_CI_RUNNER, WINDOWS_10_CLIENT_VM, WINDOWS_11_CLIENT_VM).
    - Verifies installer existence, exact -ExpectedInstallerSha256, PE Authenticode status, and optional
      -TauriSigPath Ed25519 signature BEFORE executing the installer binary.
    - Enforces per-test bounded timeouts (-PerTestTimeoutSec), tracks child PIDs, redacts pairing tokens,
      preserves failed-test evidence, and outputs standardized `qa-results.json` + `qa-summary.md`.
    - Supports -DryRunValidation (validates parameters, test root, environment class, installer hash & sig
      WITHOUT mutating the machine) and controlled -SimulateFault modes for Phase 14 negative testing.
#>
param(
    [Parameter(Mandatory = $true)]
    [string]$InstallerPath,
    [string]$ExpectedInstallerSha256 = "",
    [string]$TauriSigPath = "",
    [string]$PreviousInstallerPath = "",
    [string]$ExpectedVersion = "1.0.9",
    [switch]$AllowPrerelease,
    [string]$TestRoot = "$env:TEMP\tori_clean_windows_qa",
    [string]$OutputDir = "",
    [ValidateSet("", "WINDOWS_SERVER_CI_RUNNER", "WINDOWS_10_CLIENT_VM", "WINDOWS_11_CLIENT_VM", "LOCAL_WINDOWS_HOST_SMOKE", "MOCK_OR_STATIC_VALIDATION")]
    [string]$RequiredEnvironmentClass = "",
    [string]$RunnerOrVmId = $env:COMPUTERNAME,
    [string]$CheckpointName = "",
    [int]$PerTestTimeoutSec = 90,
    [switch]$SkipLiveNetwork,
    [switch]$DryRunValidation,
    [ValidateSet("", "TIMEOUT", "MISSING_WEBVIEW2", "NM_REG_FAIL", "INSTALLER_NONZERO", "UNAPPROVED_PROD_MUTATION")]
    [string]$SimulateFault = "",
    [switch]$AllowCleanMachineMutation
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
$runId = "cwqa_" + (Get-Date).ToUniversalTime().ToString("yyyyMMdd_HHmmss") + "_" + ([Guid]::NewGuid().ToString("N").Substring(0, 6))

function Test-SafeTestRootPath {
    param([string]$RawPath)
    if ([string]::IsNullOrWhiteSpace($RawPath)) { throw "INVALID_TEST_ROOT: TestRoot is empty." }
    if ($RawPath -match '\.\.') { throw "INVALID_TEST_ROOT: Path traversal '..' is prohibited ($RawPath)." }
    $full = [System.IO.Path]::GetFullPath($RawPath).TrimEnd('\', '/')
    $forbidden = @(
        "C:", "F:", "C:\Windows", "C:\Program Files", "C:\Program Files (x86)", "C:\Users",
        ($env:USERPROFILE.TrimEnd('\', '/')),
        ($env:APPDATA.TrimEnd('\', '/')),
        ($env:LOCALAPPDATA.TrimEnd('\', '/'))
    )
    foreach ($f in $forbidden) {
        if ($f -and ($full.ToLower() -eq $f.ToLower())) {
            throw "INVALID_TEST_ROOT: Refusing protected root directory '$full'."
        }
    }
    if ($full -notmatch '(?i)(tori.*qa|clean_windows_qa|gate3\d|runner_temp|temp\\tori|tmp\\tori)') {
        throw "INVALID_TEST_ROOT: Path '$full' must lie inside a clearly named disposable TORI QA root."
    }
    return $full
}

function Redact-LogText {
    param([string]$Text)
    if (-not $Text) { return "" }
    $t = $Text -replace 'ghp_[A-Za-z0-9]{20,}', '[REDACTED_GH_TOKEN]'
    $t = $t -replace 'github_pat_[A-Za-z0-9_]{20,}', '[REDACTED_GH_PAT]'
    $t = $t -replace '("token"\s*:\s*)"[^"]+"', '$1"[REDACTED]"'
    return $t
}

# 1. Fail-closed parameter & safety-root validation BEFORE touching disk
$verPattern = if ($AllowPrerelease.IsPresent) { '^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$' } else { '^\d+\.\d+\.\d+$' }
if ($ExpectedVersion -notmatch $verPattern) {
    throw "INVALID_PARAMETER: ExpectedVersion '$ExpectedVersion' does not match required SemVer format."
}
if ($ExpectedInstallerSha256 -and ($ExpectedInstallerSha256 -notmatch '^[a-fA-F0-9]{64}$')) {
    throw "INVALID_PARAMETER: ExpectedInstallerSha256 must be 64 hex characters."
}
$SafeTestRoot = Test-SafeTestRootPath -RawPath $TestRoot
if (-not $OutputDir) { $OutputDir = Join-Path $SafeTestRoot "out" }
$SafeOutputDir = Test-SafeTestRootPath -RawPath $OutputDir

if ($SimulateFault -eq "UNAPPROVED_PROD_MUTATION") {
    throw "SAFETY_ABORT_UNAPPROVED_PRODUCTION_MUTATION: Guest QA harness is strictly read-only toward remote GitHub/website/production keys."
}
if (-not $DryRunValidation.IsPresent -and (-not $AllowCleanMachineMutation.IsPresent)) {
    throw "SAFETY GUARD: clean_windows_qa_guest.ps1 installs and uninstalls TORI in the active Windows profile. Pass -AllowCleanMachineMutation ONLY inside a disposable clean Windows 10/11 VM or ephemeral CI runner (or use -DryRunValidation for non-mutating preflight)."
}
if (-not (Test-Path $InstallerPath)) {
    throw "MISSING_INSTALLER: Installer not found at '$InstallerPath'."
}

New-Item -ItemType Directory -Force -Path $SafeOutputDir | Out-Null

# 2. Actual OS & Environment Classification (fail-closed mismatch guard)
$osInfo   = Get-CimInstance Win32_OperatingSystem
$isServer = ($osInfo.ProductType -ne 1) -or ($osInfo.Caption -match "Server")
$buildNum = [int]$osInfo.BuildNumber
$isVmHint = ($CheckpointName -ne "") -or ($RunnerOrVmId -match "^TORI-(Win10|Win11)-")
$envClass = if ($isServer) {
    "WINDOWS_SERVER_CI_RUNNER"
} elseif ($DryRunValidation.IsPresent -and (-not $isVmHint)) {
    "LOCAL_WINDOWS_HOST_SMOKE"
} elseif ($isVmHint) {
    if ($buildNum -ge 22000) { "WINDOWS_11_CLIENT_VM" } else { "WINDOWS_10_CLIENT_VM" }
} else {
    "LOCAL_WINDOWS_HOST_SMOKE"
}

if ($RequiredEnvironmentClass -and ($envClass -ne $RequiredEnvironmentClass)) {
    throw "ENVIRONMENT_CLASS_MISMATCH: Host detected as '$envClass' ($($osInfo.Caption), build $buildNum), which does not satisfy required '$RequiredEnvironmentClass'."
}

$cases = New-Object System.Collections.ArrayList
function Record-Case {
    param(
        [string]$Suite,
        [string]$Id,
        [string]$Name,
        [ValidateSet("PASS", "FAIL", "SKIP", "TIMEOUT", "NOT_TESTED", "BLOCKED")]
        [string]$Status,
        [int]$DurationMs = 0,
        [int]$ExitCode = 0,
        [string]$Detail = "",
        [string]$ErrorSummary = $null,
        [string]$EvidencePath = $null
    )
    $cleanDetail = Redact-LogText $Detail
    $cleanErr    = if ($ErrorSummary) { Redact-LogText $ErrorSummary } else { $null }
    [void]$cases.Add([ordered]@{
        suite         = $Suite
        id            = $Id
        name          = $Name
        status        = $Status
        duration_ms   = $DurationMs
        exit_code     = $ExitCode
        error_summary = $cleanErr
        detail        = $cleanDetail
        evidence_path = $EvidencePath
    })
    Write-Host "[$Status] [$Suite/$Id] $Name$(if ($cleanDetail) { ' -> ' + $cleanDetail })"
}

# 3. Untrusted Binary Pre-Execution Verification (SHA-256 + PE Authenticode + Optional Tauri Ed25519)
$sw = [System.Diagnostics.Stopwatch]::StartNew()
$actualInstSha = (Get-FileHash $InstallerPath -Algorithm SHA256).Hash.ToLower()
$shaOk = if ($ExpectedInstallerSha256) { $actualInstSha -eq $ExpectedInstallerSha256.ToLower() } else { $true }
$authInfo = Get-AuthenticodeSignature -FilePath $InstallerPath
$instPeVer = (Get-Item $InstallerPath).VersionInfo.ProductVersion
$verOk = ($instPeVer -like "$ExpectedVersion*")
$sw.Stop()

Record-Case -Suite "supply_chain" -Id "CWQA-INT-01" -Name "Installer SHA-256 & PE version verified before execution" `
    -Status $(if ($shaOk -and $verOk) { "PASS" } else { "FAIL" }) -DurationMs $sw.ElapsedMilliseconds `
    -ExitCode $(if ($shaOk -and $verOk) { 0 } else { 2 }) `
    -Detail "sha256=$actualInstSha, peVer=$instPeVer, expectedVer=$ExpectedVersion, authenticode=$($authInfo.Status)" `
    -ErrorSummary $(if (-not $shaOk) { "INSTALLER_SHA256_MISMATCH" } elseif (-not $verOk) { "INSTALLER_VERSION_MISMATCH" } else { $null })

if ($TauriSigPath) {
    $swSig = [System.Diagnostics.Stopwatch]::StartNew()
    $peScript = Join-Path $RepoRoot "scripts\verify_pe_authenticode.ps1"
    $sigOk = $false; $sigDetail = ""
    if ((Test-Path $TauriSigPath) -and (Test-Path $peScript)) {
        $prevEap = $ErrorActionPreference; $ErrorActionPreference = "Continue"
        $sigOut = (& powershell -NoProfile -ExecutionPolicy Bypass -File $peScript -TargetPath $InstallerPath -TauriSigPath $TauriSigPath -TestTamperRejection 2>&1 | Out-String)
        $sigCode = $LASTEXITCODE
        $ErrorActionPreference = $prevEap
        $sigOk = ($sigCode -eq 0)
        $sigDetail = "exit=$sigCode, sigFile=$(Split-Path -Leaf $TauriSigPath)"
    } else {
        $sigDetail = "Missing TauriSigPath or verify_pe_authenticode.ps1"
    }
    $swSig.Stop()
    Record-Case -Suite "supply_chain" -Id "CWQA-INT-02" -Name "Tauri Ed25519 signature & tamper rejection verified before execution" `
        -Status $(if ($sigOk) { "PASS" } else { "FAIL" }) -DurationMs $swSig.ElapsedMilliseconds -ExitCode $(if ($sigOk) { 0 } else { 3 }) `
        -Detail $sigDetail -ErrorSummary $(if (-not $sigOk) { "TAURI_SIGNATURE_INVALID" } else { $null })
}

# Controlled fault simulations (Phase 14 negative testing)
if ($SimulateFault -eq "TIMEOUT") {
    Record-Case -Suite "negative_sim" -Id "CWQA-FAULT-TIMEOUT" -Name "Simulated guest test timeout enforcement" -Status "TIMEOUT" -DurationMs ($PerTestTimeoutSec * 1000) -ExitCode 124 -ErrorSummary "GUEST_TEST_TIMEOUT_EXCEEDED"
}
if ($SimulateFault -eq "MISSING_WEBVIEW2") {
    Record-Case -Suite "runtime" -Id "CWQA-03" -Name "Microsoft Edge WebView2 Runtime availability" -Status "FAIL" -ExitCode 1 -ErrorSummary "WEBVIEW2_RUNTIME_MISSING"
}
if ($SimulateFault -eq "NM_REG_FAIL") {
    Record-Case -Suite "native_messaging" -Id "CWQA-06" -Name "Browser Native Messaging HKCU registration" -Status "FAIL" -ExitCode 1 -ErrorSummary "NATIVE_MESSAGING_REGISTRATION_MISSING"
}
if ($SimulateFault -eq "INSTALLER_NONZERO") {
    Record-Case -Suite "installer" -Id "CWQA-01" -Name "NSIS installer exit-code verification" -Status "FAIL" -ExitCode 1603 -ErrorSummary "NSIS_INSTALLER_NONZERO_EXIT_1603"
}

$preFailCount = @($cases | Where-Object { $_.status -in @("FAIL", "TIMEOUT") }).Count

# 4. Live Clean-Machine Execution (SKIPPED when -DryRunValidation or pre-execution supply-chain check failed!)
if ((-not $DryRunValidation.IsPresent) -and ($preFailCount -eq 0)) {
    $installDir = Join-Path $env:LOCALAPPDATA "TORI Download Manager"
    $appDataDir = Join-Path $env:APPDATA "tori-download-manager"
    $exePath    = Join-Path $installDir "tori-download-manager.exe"
    $hostPath   = Join-Path $installDir "bin\tdm-native-host.exe"
    $cliPath    = Join-Path $installDir "bin\tdm-cli.exe"
    $dbPath     = Join-Path $appDataDir "tdm_storage.sqlite"

    # Security / Defender / SmartScreen Observation (never suppresses or weakens Windows security!)
    $isElevated = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    $defenderRtp = try { (Get-MpComputerStatus -ErrorAction Stop).RealTimeProtectionEnabled } catch { "Unavailable" }
    $smartScreen = (Get-ItemProperty "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer" -Name "SmartScreenEnabled" -ErrorAction SilentlyContinue).SmartScreenEnabled
    Record-Case -Suite "environment" -Id "CWQA-00" -Name "OS security posture & privilege boundaries observed" -Status "PASS" `
        -Detail "envClass=$envClass, elevated=$isElevated, defenderRTP=$defenderRtp, smartScreen=$smartScreen, authenticode=$($authInfo.Status)"

    # Optional In-Place Upgrade Baseline (keeps v1.0.9 running & seeds SQLite + .tdm-part inside appDataDir)
    $upgradePartialPath = Join-Path $appDataDir "upgrade_seed.bin.tdm-part"
    $upgradePartialHash = ""
    $prevLivePid = $null
    $prevLiveProc = $null
    if ($PreviousInstallerPath -and (Test-Path $PreviousInstallerPath)) {
        $swU = [System.Diagnostics.Stopwatch]::StartNew()
        $prevProc = Start-Process -FilePath $PreviousInstallerPath -ArgumentList "/S" -PassThru
        $donePrev = $prevProc.WaitForExit($PerTestTimeoutSec * 1000)
        if (-not $donePrev) { try { $prevProc.Kill() } catch {} }
        $prevExit = if ($donePrev) { $prevProc.ExitCode } else { 124 }
        $prevOk = $donePrev -and ($prevProc.ExitCode -eq 0) -and (Test-Path $exePath)
        $seedOk = $false
        $seedDetail = ""
        if ($prevOk) {
            $pa = Start-Process -FilePath $exePath -ArgumentList "--minimized" -PassThru
            Start-Sleep -Seconds 5
            if (-not $pa.HasExited) {
                $prevLivePid = $pa.Id
                $prevLiveProc = $pa
            }
            for ($dbWait = 0; $dbWait -lt 10 -and -not (Test-Path $dbPath); $dbWait++) {
                Start-Sleep -Seconds 1
            }
            if ((Test-Path $dbPath) -and (Get-Command python -ErrorAction SilentlyContinue)) {
                $pySeed = @'
import json, sqlite3, sys
try:
    c = sqlite3.connect(sys.argv[1], timeout=15.0)
    c.execute("DELETE FROM engine_settings WHERE key='single_theme_migrated_v2'")
    legacy_cfg = {"con": 10, "theme": "light", "accent": "ocean", "motion": True, "closeToTray": True}
    c.execute("INSERT OR REPLACE INTO engine_settings (key, value) VALUES ('app_settings', ?)", (json.dumps(legacy_cfg),))
    now = "2026-12-09T00:00:00Z"
    c.execute(
        "INSERT OR REPLACE INTO downloads (id, url, filename, state, target_path, temp_path, total_bytes, downloaded_bytes, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        ('cwqa-upg-keep', 'https://example.invalid/keep.bin', 'keep.bin', 'completed', 'C:\\temp\\keep.bin', 'C:\\temp\\keep.bin.tdm-part', 1024, 1024, now, now)
    )
    c.execute(
        "INSERT OR REPLACE INTO downloads (id, url, filename, state, target_path, temp_path, total_bytes, downloaded_bytes, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        ('cwqa-upg-part', 'https://example.invalid/part.bin', 'part.bin', 'paused', 'C:\\temp\\part.bin', 'C:\\temp\\part.bin.tdm-part', 2048, 1024, now, now)
    )
    c.commit()
    c.close()
    print("SEED_OK")
except Exception as exc:
    sys.stderr.write(f"SEED_ERROR:{type(exc).__name__}:{exc}\n")
    sys.exit(1)
'@
                $prevEapSeed = $ErrorActionPreference; $ErrorActionPreference = "Continue"
                $seedOut = ($pySeed | & python - $dbPath 2>&1 | Out-String).Trim()
                $seedExit = $LASTEXITCODE
                $ErrorActionPreference = $prevEapSeed
                $seedOk = ($seedExit -eq 0) -and ($seedOut -match "SEED_OK")
                if (-not $seedOk) {
                    $seedOneLine = ($seedOut -replace '[\r\n]+', ' ').Trim()
                    if ($seedOneLine.Length -gt 240) { $seedOneLine = $seedOneLine.Substring(0, 240) + "..." }
                    $seedDetail = "pyExit=$seedExit; $seedOneLine"
                }
            } else {
                $seedDetail = "dbExists=$(Test-Path $dbPath), hasPython=$([bool](Get-Command python -ErrorAction SilentlyContinue))"
            }
        }
        New-Item -ItemType Directory -Force -Path $appDataDir | Out-Null
        Set-Content -Path $upgradePartialPath -Value ("TORI_UPG_SEED_" + ("B" * 1024)) -NoNewline -Encoding ASCII
        $upgradePartialHash = (Get-FileHash $upgradePartialPath -Algorithm SHA256).Hash.ToLower()
        $swU.Stop()
        $upg01Ok = $prevOk -and (Test-Path $dbPath) -and [bool]$prevLivePid -and $seedOk
        $upg01Detail = "baselineExit=$prevExit, activePid=$prevLivePid, seedOk=$seedOk" + $(if (-not $seedOk -and $seedDetail) { ", seedErr=$seedDetail" } else { "" })
        Record-Case -Suite "upgrade" -Id "CWQA-UPG-01" -Name "Baseline prior version installed & left active for Process Guard upgrade" `
            -Status $(if ($upg01Ok) { "PASS" } else { "FAIL" }) -DurationMs $swU.ElapsedMilliseconds `
            -ExitCode $(if ($upg01Ok) { 0 } elseif ($prevExit -ne 0) { $prevExit } else { 1 }) -Detail $upg01Detail
    } else {
        Record-Case -Suite "upgrade" -Id "CWQA-UPG-01" -Name "In-place upgrade baseline (not requested)" -Status "NOT_TESTED" -Detail "Pass -PreviousInstallerPath to run upgrade smoke"
    }

    # NSIS Installation (bounded timeout)
    $swI = [System.Diagnostics.Stopwatch]::StartNew()
    $instProc = Start-Process -FilePath $InstallerPath -ArgumentList "/S" -PassThru
    $doneInst = $instProc.WaitForExit($PerTestTimeoutSec * 1000)
    if (-not $doneInst) { try { $instProc.Kill() } catch {} }
    $instOk = $doneInst -and ($instProc.ExitCode -eq 0) -and (Test-Path $exePath)
    $installedPeVer = if (Test-Path $exePath) { (Get-Item $exePath).VersionInfo.ProductVersion } else { "" }
    $swI.Stop()
    Record-Case -Suite "installer" -Id "CWQA-01" -Name "NSIS installation completes with verified PE version" `
        -Status $(if (-not $doneInst) { "TIMEOUT" } elseif ($instOk -and ($installedPeVer -like "$ExpectedVersion*")) { "PASS" } else { "FAIL" }) `
        -DurationMs $swI.ElapsedMilliseconds -ExitCode $(if ($doneInst) { $instProc.ExitCode } else { 124 }) `
        -Detail "exit=$($instProc.ExitCode), peVer=$installedPeVer"

    if ($prevLiveProc) {
        $prevStoppedByGuard = $prevLiveProc.HasExited
        Record-Case -Suite "security" -Id "CWQA-UPG-GUARD" -Name "Upgrade NSIS PageLeaveReinstall / Process Guard stopped live prior version" `
            -Status $(if ($prevStoppedByGuard) { "PASS" } else { "FAIL" }) -Detail "priorPid=$prevLivePid, stoppedDuringUpgrade=$prevStoppedByGuard"
    }

    if ($upgradePartialHash) {
        $postHash = (Get-FileHash $upgradePartialPath -Algorithm SHA256).Hash.ToLower()
        $rowsPreserved = $false
        $upgPyErr = ""
        if ((Test-Path $dbPath) -and (Get-Command python -ErrorAction SilentlyContinue)) {
            $pyPostUpg = @'
import json, sqlite3, sys
try:
    c = sqlite3.connect(sys.argv[1], timeout=15.0)
    rows = {r[0]: r[1] for r in c.execute("SELECT id, state FROM downloads WHERE id IN ('cwqa-upg-keep', 'cwqa-upg-part')")}
    c.close()
    print(json.dumps({"ok": rows.get("cwqa-upg-keep") == "completed" and rows.get("cwqa-upg-part") == "paused", "rows": rows}))
except Exception as exc:
    sys.stderr.write(f"POST_UPG_ERROR:{type(exc).__name__}:{exc}\n")
    sys.exit(1)
'@
            $prevEapUpg = $ErrorActionPreference; $ErrorActionPreference = "Continue"
            $upgRowsOut = ($pyPostUpg | & python - $dbPath 2>&1 | Out-String).Trim()
            $upgPyExit = $LASTEXITCODE
            $ErrorActionPreference = $prevEapUpg
            if ($upgPyExit -eq 0 -and $upgRowsOut) {
                try {
                    $parsedUpg = $upgRowsOut | ConvertFrom-Json
                    $rowsPreserved = ($parsedUpg.ok -eq $true)
                    if (-not $rowsPreserved) {
                        $upgPyErr = ($upgRowsOut -replace '[\r\n]+', ' ')
                    }
                } catch {
                    $upgPyErr = "jsonParseErr=$($_.Exception.Message); out=$($upgRowsOut -replace '[\r\n]+', ' ')"
                }
            } else {
                $oneLineErr = ($upgRowsOut -replace '[\r\n]+', ' ').Trim()
                if ($oneLineErr.Length -gt 240) { $oneLineErr = $oneLineErr.Substring(0, 240) + "..." }
                $upgPyErr = "pyExit=$upgPyExit; $oneLineErr"
            }
        } else {
            $upgPyErr = "dbExists=$(Test-Path $dbPath), hasPython=$([bool](Get-Command python -ErrorAction SilentlyContinue))"
        }
        $upgOk = $seedOk -and ($postHash -eq $upgradePartialHash) -and (Test-Path $dbPath) -and $rowsPreserved
        $upg02Detail = "seedOk=$seedOk, partialIntact=$($postHash -eq $upgradePartialHash), rowsIntact=$rowsPreserved" + $(if ($upgPyErr) { ", dbDetail=$upgPyErr" } else { "" })
        Record-Case -Suite "upgrade" -Id "CWQA-UPG-02" -Name "In-place NSIS upgrade preserves SQLite rows & .tdm-part" `
            -Status $(if ($upgOk) { "PASS" } else { "FAIL" }) -ExitCode $(if ($upgOk) { 0 } else { 1 }) -Detail $upg02Detail
    }

    # WebView2 Check
    $wv2Ver = (Get-ItemProperty "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" -ErrorAction SilentlyContinue).pv
    if (-not $wv2Ver) { $wv2Ver = (Get-ItemProperty "HKCU:\Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" -ErrorAction SilentlyContinue).pv }
    Record-Case -Suite "runtime" -Id "CWQA-03" -Name "Microsoft Edge WebView2 Runtime available" `
        -Status $(if ([bool]$wv2Ver) { "PASS" } else { "FAIL" }) -ExitCode $(if ($wv2Ver) { 0 } else { 1 }) -Detail "version=$wv2Ver"

    # Bundled Resources, Process Guard & CLI Smoke
    $guardPath = Join-Path $installDir "bin\tdm-process-guard.exe"
    $bundledFiles = @("bin\yt-dlp.exe", "bin\ffmpeg.exe", "bin\ffprobe.exe", "bin\tdm-native-host.exe", "bin\tdm-cli.exe", "LICENSE-THIRD-PARTY.txt")
    if ($ExpectedVersion -match '^2\.') { $bundledFiles += "bin\tdm-process-guard.exe" }
    $missingBundled = @($bundledFiles | Where-Object { -not (Test-Path (Join-Path $installDir $_)) })
    Record-Case -Suite "runtime" -Id "CWQA-18" -Name "All bundled binaries & third-party licenses present" `
        -Status $(if ($missingBundled.Count -eq 0) { "PASS" } else { "FAIL" }) -Detail "missing=$($missingBundled -join ',')"

    if (Test-Path $guardPath) {
        $pgTarget = Join-Path $SafeTestRoot "pg_real"
        $pgJunc   = Join-Path $SafeTestRoot "pg_junction"
        New-Item -ItemType Directory -Force -Path $pgTarget | Out-Null
        if (Test-Path $pgJunc) { cmd.exe /c rmdir "$pgJunc" 2>$null }
        cmd.exe /c mklink /J "$pgJunc" "$pgTarget" | Out-Null
        $prevEapPg = $ErrorActionPreference; $ErrorActionPreference = "Continue"
        & $guardPath --install-dir $pgJunc --mode preinstall --verify-only *> $null
        $pgReparseCode = $LASTEXITCODE
        $ErrorActionPreference = $prevEapPg
        cmd.exe /c rmdir "$pgJunc" 2>$null
        Record-Case -Suite "security" -Id "CWQA-PG-01" -Name "Installed tdm-process-guard rejects junction target (exit 20)" `
            -Status $(if ($pgReparseCode -eq 20) { "PASS" } else { "FAIL" }) -ExitCode $pgReparseCode -Detail "guardExit=$pgReparseCode"
    }

    $cliOut = ""; $cliCode = 1
    if (Test-Path $cliPath) {
        $prevEap = $ErrorActionPreference; $ErrorActionPreference = "Continue"
        $cliOut = (& $cliPath --help 2>&1 | Out-String).Trim()
        $cliCode = $LASTEXITCODE
        $ErrorActionPreference = $prevEap
    }
    Record-Case -Suite "runtime" -Id "CWQA-CLI-01" -Name "Bundled tdm-cli.exe starts cleanly" `
        -Status $(if ($cliCode -eq 0 -and $cliOut.Length -gt 0) { "PASS" } else { "FAIL" }) -ExitCode $cliCode -Detail "exit=$cliCode"

    # Native Messaging HKCU Registration & Manifest Validation
    $nmChr  = (Get-ItemProperty "HKCU:\Software\Google\Chrome\NativeMessagingHosts\com.tori.download_manager" -ErrorAction SilentlyContinue)."(default)"
    $nmEdge = (Get-ItemProperty "HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\com.tori.download_manager" -ErrorAction SilentlyContinue)."(default)"
    $nmFf   = (Get-ItemProperty "HKCU:\Software\Mozilla\NativeMessagingHosts\com.tori.download_manager" -ErrorAction SilentlyContinue)."(default)"
    $nmJsonOk = $false
    if ($nmChr -and (Test-Path $nmChr) -and $nmEdge -and (Test-Path $nmEdge) -and $nmFf -and (Test-Path $nmFf)) {
        $cObj = Get-Content -Raw $nmChr | ConvertFrom-Json
        $fObj = Get-Content -Raw $nmFf  | ConvertFrom-Json
        $nmJsonOk = ($cObj.name -eq "com.tori.download_manager") -and ($fObj.name -eq "com.tori.download_manager") -and (Test-Path $cObj.path) -and ($fObj.allowed_extensions -contains "tori-download-manager@toridm.org")
    }
    Record-Case -Suite "native_messaging" -Id "CWQA-06" -Name "Chrome, Edge & Firefox Native Messaging HKCU & manifest JSON verified" `
        -Status $(if ($nmJsonOk) { "PASS" } else { "FAIL" }) -ExitCode $(if ($nmJsonOk) { 0 } else { 1 }) -Detail "chr=$nmChr, ff=$nmFf"

    # Hidden --minimized Launch, Process Count, Console Check & Native Host Stdio Pair + Concurrent Mutex
    $lifecycleLog = Join-Path $appDataDir "logs\lifecycle.log"
    $preLifecycleLines = if (Test-Path $lifecycleLog) { @(Get-Content -LiteralPath $lifecycleLog -ErrorAction SilentlyContinue).Count } else { 0 }
    $desktopStderrFile = Join-Path $SafeOutputDir "desktop_stderr.log"
    if (Test-Path $desktopStderrFile) { Remove-Item -LiteralPath $desktopStderrFile -Force -ErrorAction SilentlyContinue }
    $appProc = Start-Process -FilePath $exePath -ArgumentList "--minimized" -RedirectStandardError $desktopStderrFile -PassThru
    Start-Sleep -Seconds 6
    $alive = -not $appProc.HasExited
    $appExitCode = if ($alive) { 0 } else { $appProc.ExitCode }
    $toriProcs = @(Get-Process -Name "tori-download-manager" -ErrorAction SilentlyContinue)
    $visibleConsoles = @(Get-Process -Name "cmd", "conhost", "powershell" -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 -and $_.Parent.Id -eq $appProc.Id })
    $lifecycleTail = ""
    $stderrTail = ""
    if (-not $alive -or $toriProcs.Count -ne 1) {
        if (Test-Path $lifecycleLog) {
            $allLines = @(Get-Content -LiteralPath $lifecycleLog -ErrorAction SilentlyContinue)
            $newLines = if ($allLines.Count -gt $preLifecycleLines) {
                $allLines[$preLifecycleLines..($allLines.Count - 1)]
            } else {
                $allLines | Select-Object -Last 8
            }
            $lifecycleTail = (($newLines -join " | ") -replace '[\r\n]+', ' ').Trim()
            if ($lifecycleTail.Length -gt 350) { $lifecycleTail = $lifecycleTail.Substring(0, 350) + "..." }
            Copy-Item -LiteralPath $lifecycleLog -Destination (Join-Path $SafeOutputDir "desktop_lifecycle.log") -Force -ErrorAction SilentlyContinue
        }
        if (Test-Path $desktopStderrFile) {
            try {
                $fsErr = [System.IO.File]::Open($desktopStderrFile, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
                $srErr = New-Object System.IO.StreamReader($fsErr)
                $rawErr = $srErr.ReadToEnd()
                $srErr.Dispose(); $fsErr.Dispose()
                $stderrTail = (($rawErr -replace '[\r\n]+', ' ').Trim())
                if ($stderrTail.Length -gt 300) { $stderrTail = $stderrTail.Substring(0, 300) + "..." }
            } catch {}
        }
    }
    $cwqa02Ok = $alive -and ($toriProcs.Count -eq 1)
    $cwqa02Detail = "pid=$($appProc.Id), alive=$alive, exitCode=$(if ($alive) { 'running' } else { $appExitCode }), procCount=$($toriProcs.Count)"
    if ($lifecycleTail) { $cwqa02Detail += ", lifecycle=[$lifecycleTail]" }
    if ($stderrTail) { $cwqa02Detail += ", stderr=[$stderrTail]" }
    Record-Case -Suite "startup_tray" -Id "CWQA-02" -Name "Desktop launches cleanly (--minimized) with single process" `
        -Status $(if ($cwqa02Ok) { "PASS" } else { "FAIL" }) -ExitCode $(if ($cwqa02Ok) { 0 } else { $appExitCode }) `
        -ErrorSummary $(if ($cwqa02Ok) { $null } else { "DESKTOP_STARTUP_EXITED_OR_BAD_COUNT" }) -Detail $cwqa02Detail
    Record-Case -Suite "startup_tray" -Id "CWQA-17" -Name "Zero unexpected visible console windows" `
        -Status $(if ($visibleConsoles.Count -eq 0) { "PASS" } else { "FAIL" }) -Detail "visibleConsoles=$($visibleConsoles.Count)"

    if ((Test-Path $hostPath) -and (Get-Command node -ErrorAction SilentlyContinue)) {
        $nmJs = @'
const { spawn } = require('child_process');
function callPair(host) {
  return new Promise((res) => {
    const c = spawn(host, [], { stdio: ['pipe', 'pipe', 'pipe'] });
    let buf = Buffer.alloc(0);
    let errText = '';
    let settled = false;
    const finish = (obj) => {
      if (settled) return;
      settled = true;
      clearTimeout(t);
      try { c.kill(); } catch {}
      res(obj);
    };
    const t = setTimeout(() => {
      finish({ ok: false, reason: 'timeout', exitCode: null, signal: null, stderr: errText.trim().slice(0, 220), stdoutBytes: buf.length });
    }, 10000);
    c.stderr.on('data', (d) => {
      if (errText.length < 1024) errText += d.toString('utf8');
    });
    c.stdout.on('data', (d) => {
      buf = Buffer.concat([buf, d]);
      if (buf.length >= 4) {
        const n = buf.readUInt32LE(0);
        if (buf.length >= 4 + n) {
          try {
            const j = JSON.parse(buf.subarray(4, 4 + n).toString('utf8'));
            finish({ ok: j.status === 'ok' && Boolean(j.token), reason: j.status === 'ok' ? 'ok' : 'bad_status', status: j.status, hasToken: Boolean(j.token), port: j.port });
          } catch (e) {
            finish({ ok: false, reason: 'invalid_json', stderr: String(e && e.message || e), stdoutBytes: buf.length });
          }
        }
      }
    });
    c.on('error', (e) => {
      finish({ ok: false, reason: 'spawn_error', exitCode: null, stderr: String(e && e.message || e), stdoutBytes: buf.length });
    });
    c.on('exit', (code, signal) => {
      finish({ ok: false, reason: 'process_exit', exitCode: code, signal: signal || null, stderr: errText.trim().slice(0, 220), stdoutBytes: buf.length });
    });
    const body = Buffer.from(JSON.stringify({ action: 'pair' }), 'utf8');
    const hdr = Buffer.alloc(4); hdr.writeUInt32LE(body.length, 0);
    c.stdin.write(Buffer.concat([hdr, body])); c.stdin.end();
  });
}
const hostBin = process.argv[process.argv.length - 1];
if (!hostBin || hostBin === '-') { console.error('INVALID_HOST_ARG'); process.exit(2); }
Promise.all([0,1,2,3].map(() => callPair(hostBin))).then((r) => {
  const ok = r.filter(x => x.ok).length;
  const timeouts = r.filter(x => x.reason === 'timeout').length;
  const exits = r.filter(x => x.reason === 'process_exit').length;
  if (ok === 4) {
    console.log(JSON.stringify({ concurrentOk: ok, total: r.length, port: r[0].port }));
    process.exit(0);
  }
  const summary = {
    concurrentOk: ok,
    total: r.length,
    timeouts,
    processExits: exits,
    sampleFailure: r.find(x => !x.ok) || null
  };
  console.log(JSON.stringify(summary));
  process.exit(timeouts > 0 && exits === 0 ? 124 : 1);
});
'@
        $prevEap = $ErrorActionPreference; $ErrorActionPreference = "Continue"
        $nmOut = ($nmJs | & node - $hostPath 2>&1 | Out-String).Trim()
        $nmCode = $LASTEXITCODE
        $ErrorActionPreference = $prevEap
        $nmStatus = if ($nmCode -eq 0) { "PASS" } elseif ($nmCode -eq 124) { "TIMEOUT" } else { "FAIL" }
        Record-Case -Suite "native_messaging" -Id "CWQA-19" -Name "4x concurrent Native Messaging pairing & spawn mutex (tokens redacted)" `
            -Status $nmStatus -ExitCode $nmCode -ErrorSummary $(if ($nmCode -eq 0) { $null } elseif ($nmCode -eq 124) { "NATIVE_HOST_PAIR_TIMEOUT" } else { "NATIVE_HOST_PAIR_FAILED" }) -Detail ($nmOut -replace '[\r\n]+', ' ')
    } else {
        Record-Case -Suite "native_messaging" -Id "CWQA-19" -Name "Native Messaging stdio pairing" -Status "NOT_TESTED" -Detail "Node.js unavailable"
    }

    # SQLite & Settings
    $dbExists = Test-Path $dbPath
    $dbIntegrity = "skipped"; $toolsTbl = $false; $appSet = $false; $schemaVer = -1; $migratedV2 = $false; $stepsTbl = $false; $themeMigratedOk = $false
    if ($dbExists -and (Get-Command python -ErrorAction SilentlyContinue)) {
        $pyDbScript = @'
import json, sqlite3, sys
try:
    c = sqlite3.connect(sys.argv[1], timeout=15.0)
    ic = [r[0] for r in c.execute("PRAGMA integrity_check")]
    uv = c.execute("PRAGMA user_version").fetchone()[0]
    tbls = {r[0] for r in c.execute("SELECT name FROM sqlite_master WHERE type='table'")}
    st = dict(c.execute("SELECT key, value FROM engine_settings")) if "engine_settings" in tbls else {}
    c.close()
    app_cfg = {}
    if "app_settings" in st:
        try:
            app_cfg = json.loads(st["app_settings"])
        except Exception:
            app_cfg = {}
    theme_clean = ("single_theme_migrated_v2" in st) and ("theme" not in app_cfg) and ("accent" not in app_cfg)
    print(json.dumps({
        "ic": ic,
        "uv": uv,
        "hasApp": ("app_settings" in st),
        "hasTools": ("external_tools_registry" in tbls),
        "hasSteps": ("task_processing_steps" in tbls),
        "migratedV2": (st.get("single_theme_migrated_v2") == "true"),
        "themeClean": theme_clean,
        "con": app_cfg.get("con")
    }))
except Exception as exc:
    sys.stderr.write(f"DB_CHECK_ERROR:{type(exc).__name__}:{exc}\n")
    sys.exit(1)
'@
        $prevEap = $ErrorActionPreference; $ErrorActionPreference = "Continue"
        $pyOut = ($pyDbScript | & python - $dbPath 2>&1 | Out-String).Trim()
        $pyCode = $LASTEXITCODE
        $ErrorActionPreference = $prevEap
        if ($pyCode -eq 0 -and $pyOut) {
            try {
                $parsedDb = $pyOut | ConvertFrom-Json
                $dbIntegrity = ($parsedDb.ic -join ",")
                $schemaVer = [int]$parsedDb.uv
                $toolsTbl = [bool]$parsedDb.hasTools
                $appSet = [bool]$parsedDb.hasApp
                $stepsTbl = [bool]$parsedDb.hasSteps
                $migratedV2 = [bool]$parsedDb.migratedV2
                $themeMigratedOk = [bool]$parsedDb.themeClean
            } catch {
                $dbIntegrity = "json_parse_error: $($_.Exception.Message)"
            }
        } else {
            $oneLineDbErr = ($pyOut -replace '[\r\n]+', ' ').Trim()
            if ($oneLineDbErr.Length -gt 200) { $oneLineDbErr = $oneLineDbErr.Substring(0, 200) + "..." }
            $dbIntegrity = "python_error(exit=$pyCode): $oneLineDbErr"
        }
    }
    $cwqa05Ok = $dbExists -and ($dbIntegrity -eq "ok") -and ($schemaVer -ge 3) -and $toolsTbl -and $stepsTbl -and $appSet -and $migratedV2 -and $themeMigratedOk
    Record-Case -Suite "persistence" -Id "CWQA-05" -Name "SQLite migrated cleanly with PRAGMA integrity_check=ok & single-theme parity" `
        -Status $(if ($cwqa05Ok) { "PASS" } else { "FAIL" }) -Detail "integrity=$dbIntegrity, schemaVer=$schemaVer, toolsTable=$toolsTbl, stepsTable=$stepsTbl, appSettings=$appSet, migratedV2=$migratedV2, themeClean=$themeMigratedOk"

    # Interactive Desktop UI Check: NEVER fake PASS on non-interactive Server runners!
    if ($isServer) {
        Record-Case -Suite "interactive_ui" -Id "CWQA-14" -Name "Interactive tray restore, SmartScreen prompt & live browser capture" `
            -Status "SKIP" -Detail "Non-interactive Windows Server CI runner; requires interactive Windows 10/11 Client VM"
    } else {
        Record-Case -Suite "interactive_ui" -Id "CWQA-14" -Name "Interactive tray restore & browser capture" `
            -Status "NOT_TESTED" -Detail "Run companion browser suite inside interactive Client VM desktop session"
    }

    if (Test-Path $guardPath) {
        $pgEmpty = Join-Path $SafeTestRoot "pg_unrelated_install"
        New-Item -ItemType Directory -Force -Path $pgEmpty | Out-Null
        $targetAliveBeforeGuard = (-not $appProc.HasExited) -and (@(Get-Process -Id $appProc.Id -ErrorAction SilentlyContinue).Count -gt 0)
        $prevEapFg = $ErrorActionPreference; $ErrorActionPreference = "Continue"
        $pgFgOut = (& $guardPath --install-dir $pgEmpty --mode postinstall --guard-upstream-basename tori-download-manager.exe --verify-only 2>&1 | Out-String).Trim()
        $pgForeignCode = $LASTEXITCODE
        $ErrorActionPreference = $prevEapFg
        $stillAliveAfterGuard = (-not $appProc.HasExited) -and (@(Get-Process -Id $appProc.Id -ErrorAction SilentlyContinue).Count -gt 0)
        $pg02Ok = $targetAliveBeforeGuard -and ($pgForeignCode -eq 32) -and $stillAliveAfterGuard
        $pg02Err = if ($pg02Ok) {
            $null
        } elseif (-not $targetAliveBeforeGuard) {
            "PRECONDITION_APP_NOT_RUNNING_PRIOR_TO_GUARD"
        } else {
            "PROCESS_GUARD_PROTECTION_FAILURE"
        }
        $pg02Detail = "targetProcAliveBefore=$targetAliveBeforeGuard, appPid=$($appProc.Id), guardExit=$pgForeignCode, procPreserved=$stillAliveAfterGuard"
        if (-not $pg02Ok -and $pgFgOut) {
            $pg02Detail += ", guardOut=$(($pgFgOut -replace '[\r\n]+', ' ').Trim())"
        }
        Record-Case -Suite "security" -Id "CWQA-PG-02" -Name "Process Guard protects running out-of-dir tori-download-manager.exe (exit 32)" `
            -Status $(if ($pg02Ok) { "PASS" } else { "FAIL" }) -ExitCode $pgForeignCode -ErrorSummary $pg02Err -Detail $pg02Detail
    }

    if ((Test-Path $cliPath) -and (Get-Command node -ErrorAction SilentlyContinue)) {
        $cliDlDir = Join-Path $SafeTestRoot "cli_dl"
        New-Item -ItemType Directory -Force -Path $cliDlDir | Out-Null
        $loopJs = @'
const http = require('http');
const crypto = require('crypto');
const fs = require('fs');
const path = require('path');
const { spawn } = require('child_process');
const cliBin = process.argv[2];
const outDir = process.argv[3];
const buf = Buffer.alloc(2 * 1024 * 1024);
for (let i = 0; i < buf.length; i += 4) buf.writeUInt32BE((i * 2654435761) >>> 0, i);
const expected = crypto.createHash('sha256').update(buf).digest('hex');
const srv = http.createServer((req, res) => {
  res.writeHead(200, { 'Content-Type': 'application/octet-stream', 'Accept-Ranges': 'bytes', 'Content-Length': String(buf.length) });
  if (req.method !== 'HEAD') res.write(buf);
  res.end();
});
srv.listen(0, '127.0.0.1', () => {
  const { port } = srv.address();
  const c = spawn(cliBin, [`http://127.0.0.1:${port}/ci-loopback.bin`, outDir], {
    env: { ...process.env, TORI_ALLOW_LOOPBACK: '1' }, stdio: ['ignore', 'pipe', 'pipe']
  });
  let out = ''; c.stdout.on('data', d => out += d); c.stderr.on('data', d => out += d);
  const t = setTimeout(() => { try { c.kill(); } catch {} srv.close(); process.exit(124); }, 30000);
  c.on('exit', (code) => {
    clearTimeout(t); srv.close();
    const target = path.join(outDir, 'ci-loopback.bin');
    const actual = fs.existsSync(target) ? crypto.createHash('sha256').update(fs.readFileSync(target)).digest('hex') : null;
    console.log(JSON.stringify({ exit: code, match: actual === expected, bytes: fs.existsSync(target) ? fs.statSync(target).size : 0 }));
    process.exit(code === 0 && actual === expected ? 0 : 1);
  });
});
'@
        $prevEapLp = $ErrorActionPreference; $ErrorActionPreference = "Continue"
        $lpOut = ($loopJs | & node - $cliPath $cliDlDir 2>&1 | Out-String).Trim()
        $lpCode = $LASTEXITCODE
        $ErrorActionPreference = $prevEapLp
        Record-Case -Suite "runtime" -Id "CWQA-LOOP-01" -Name "Installed tdm-cli completes loopback download with matching SHA-256" `
            -Status $(if ($lpCode -eq 0) { "PASS" } else { "FAIL" }) -ExitCode $lpCode -Detail $lpOut
    }

    Stop-Process -Id $appProc.Id -Force -ErrorAction SilentlyContinue
    try { [void]$appProc.WaitForExit(5000) } catch {}
    Start-Sleep -Seconds 2

    # Bundled Tools (yt-dlp, FFmpeg, FFprobe)
    $prevEapTools = $ErrorActionPreference; $ErrorActionPreference = "Continue"
    $ytRaw = (& (Join-Path $installDir "bin\yt-dlp.exe") --version 2>&1 | Out-String).Trim()
    $ytExit = $LASTEXITCODE
    $ytVer = ($ytRaw -split "[\r\n]+" | Select-Object -Last 1).Trim()
    $ytOk = ($ytExit -eq 0) -and ($ytVer -match "^\d{4}\.\d{2}\.\d{2}")
    $ytDiag = if ($ytOk) { "version=$ytVer" } else { "exit=$ytExit, out=$(($ytRaw -replace '[\r\n]+', ' ').Trim())" }

    $muxMp4 = Join-Path $SafeOutputDir "clean_qa_mux.mp4"
    $ffRaw = (& (Join-Path $installDir "bin\ffmpeg.exe") -y -v error -f lavfi -i "testsrc=duration=1:size=320x180:rate=24" -f lavfi -i "sine=frequency=440:duration=1" -c:v libx264 -pix_fmt yuv420p -c:a aac $muxMp4 2>&1 | Out-String).Trim()
    $ffExit = $LASTEXITCODE
    $fpOut = ""
    $fpExit = 1
    if ($ffExit -eq 0 -and (Test-Path $muxMp4)) {
        $fpOut = (& (Join-Path $installDir "bin\ffprobe.exe") -v error -show_entries "format=duration:stream=codec_type" -of default=noprint_wrappers=1 $muxMp4 2>&1 | Out-String).Trim()
        $fpExit = $LASTEXITCODE
    }
    $ErrorActionPreference = $prevEapTools

    Record-Case -Suite "external_tools" -Id "CWQA-08" -Name "Bundled yt-dlp executes cleanly" -Status $(if ($ytOk) { "PASS" } else { "FAIL" }) -ExitCode $ytExit -Detail $ytDiag

    $ffOk = ($ffExit -eq 0) -and ($fpExit -eq 0) -and ($fpOut -match "codec_type=video") -and ($fpOut -match "codec_type=audio")
    $ffDiag = "ffExit=$ffExit, fpExit=$fpExit, bytes=$((Get-Item $muxMp4 -ErrorAction SilentlyContinue).Length)"
    if (-not $ffOk) {
        $errPart = (($ffRaw + " " + $fpOut) -replace '[\r\n]+', ' ').Trim()
        if ($errPart.Length -gt 200) { $errPart = $errPart.Substring(0, 200) + "..." }
        if ($errPart) { $ffDiag += ", err=$errPart" }
    }
    Record-Case -Suite "external_tools" -Id "CWQA-09" -Name "Bundled FFmpeg/FFprobe pass synthetic MP4 mux & probe" -Status $(if ($ffOk) { "PASS" } else { "FAIL" }) -ExitCode $(if ($ffOk) { 0 } elseif ($ffExit -ne 0) { $ffExit } else { $fpExit }) -Detail $ffDiag

    if (-not $SkipLiveNetwork.IsPresent) {
        $manOk = $false; $manDetail = ""
        try {
            $manResp = Invoke-WebRequest -Uri "https://toridownload.xyz/assets/tools/tools-manifest.json" -UseBasicParsing -TimeoutSec 20
            $sigResp = Invoke-WebRequest -Uri "https://toridownload.xyz/assets/tools/tools-manifest.json.sig" -UseBasicParsing -TimeoutSec 20
            $manObj  = $manResp.Content | ConvertFrom-Json
            $manOk   = ($manResp.StatusCode -eq 200) -and ($sigResp.StatusCode -eq 200) -and ($manObj.schema_version -eq 2) -and ($manObj.manifest_revision -ge 2)
            $manDetail = "rev=$($manObj.manifest_revision), key=$($manObj.signing_key_id)"
        } catch {
            $manDetail = "error=$($_.Exception.Message)"
        }
        Record-Case -Suite "external_tools" -Id "CWQA-10" -Name "Production External Tools manifest rev 2 & .sig reachable over HTTPS" -Status $(if ($manOk) { "PASS" } else { "FAIL" }) -ExitCode $(if ($manOk) { 0 } else { 1 }) -Detail $manDetail
    } else {
        Record-Case -Suite "external_tools" -Id "CWQA-10" -Name "Production External Tools manifest HTTPS check" -Status "SKIP" -Detail "Skipped via -SkipLiveNetwork"
    }

    # Uninstall, HKCU Registry Cleanup & Data Preservation + Repair Smoke
    $uninstExe = Join-Path $installDir "uninstall.exe"
    $uninstOk = $false; $dataPreserved = $false; $nmCleared = $false; $repairOk = $false; $uninstTimedOut = $false
    $exeRemoved = $false; $uninstRemoved = $false; $uninstWaitMs = 0; $uExit = 1; $auCount = 0
    if (Test-Path $uninstExe) {
        $swUn = [System.Diagnostics.Stopwatch]::StartNew()
        $uProc = Start-Process -FilePath $uninstExe -ArgumentList "/S" -PassThru
        $doneU = $uProc.WaitForExit($PerTestTimeoutSec * 1000)
        if (-not $doneU) { try { $uProc.Kill() } catch {} }
        $uExit = if ($doneU) { $uProc.ExitCode } else { 124 }

        $pollDeadline = [DateTime]::UtcNow.AddSeconds($PerTestTimeoutSec)
        do {
            $exeGone = -not (Test-Path $exePath)
            $uninstGone = -not (Test-Path $uninstExe)
            $auProcs = @(Get-CimInstance Win32_Process -Filter "Name='Au_.exe'" -ErrorAction SilentlyContinue | Where-Object {
                ($_.CommandLine -and ($_.CommandLine -like "*~nsu*" -or $_.CommandLine -like "*TORI*")) -or
                ($_.ExecutablePath -and $_.ExecutablePath -like "*~nsu*")
            })
            $auCount = $auProcs.Count
            $nmAfterU = @(
                (Get-ItemProperty "HKCU:\Software\Google\Chrome\NativeMessagingHosts\com.tori.download_manager" -ErrorAction SilentlyContinue),
                (Get-ItemProperty "HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\com.tori.download_manager" -ErrorAction SilentlyContinue),
                (Get-ItemProperty "HKCU:\Software\Mozilla\NativeMessagingHosts\com.tori.download_manager" -ErrorAction SilentlyContinue)
            ) | Where-Object { $null -ne $_ }
            $nmCleared = ($nmAfterU.Count -eq 0)
            if ($exeGone -and $uninstGone -and $nmCleared -and ($auCount -eq 0)) {
                break
            }
            Start-Sleep -Milliseconds 500
        } while ([DateTime]::UtcNow -lt $pollDeadline)
        $swUn.Stop()
        $uninstWaitMs = $swUn.ElapsedMilliseconds

        $exeRemoved = -not (Test-Path $exePath)
        $uninstRemoved = -not (Test-Path $uninstExe)
        $uninstOk = $doneU -and ($uExit -eq 0) -and $exeRemoved -and $uninstRemoved -and ($auCount -eq 0)
        $uninstTimedOut = (-not $doneU) -or ((-not $uninstOk) -and ($swUn.Elapsed.TotalSeconds -ge $PerTestTimeoutSec))
        $dataPreserved = Test-Path $dbPath
        if ($uninstOk -and $nmCleared) {
            $rProc = Start-Process -FilePath $InstallerPath -ArgumentList "/S" -PassThru
            $doneR = $rProc.WaitForExit($PerTestTimeoutSec * 1000)
            if (-not $doneR) { try { $rProc.Kill() } catch {} }
            $repairOk = $doneR -and ($rProc.ExitCode -eq 0) -and (Test-Path $exePath)
        }
    }
    $cwqa16Status = if ($uninstTimedOut) { "TIMEOUT" } elseif ($uninstOk -and $dataPreserved -and $nmCleared -and $repairOk) { "PASS" } else { "FAIL" }
    Record-Case -Suite "uninstall" -Id "CWQA-16" -Name "Clean uninstall clears HKCU Native Messaging, preserves SQLite & repair reinstall succeeds" `
        -Status $cwqa16Status -DurationMs $uninstWaitMs -ExitCode $(if ($cwqa16Status -eq "PASS") { 0 } elseif ($cwqa16Status -eq "TIMEOUT") { 124 } else { 1 }) `
        -Detail "uninstall=$uninstOk (exit=$uExit, exeGone=$exeRemoved, uninstGone=$uninstRemoved, auProcs=$auCount, timedOut=$uninstTimedOut), sqlitePreserved=$dataPreserved, nmCleared=$nmCleared, repair=$repairOk"

    # Fresh Clean-Install Default Downloads Directory & Zero-Settings-Edit Download (V2)
    if ($repairOk -and ($ExpectedVersion -match '^2\.')) {
        $defDirStopGuardOk = $true
        if (Test-Path $guardPath) {
            $prevEapDef = $ErrorActionPreference; $ErrorActionPreference = "Continue"
            & $guardPath --install-dir $installDir --mode preuninstall --guard-upstream-basename tori-download-manager.exe --allow-force-after-graceful *> $null
            if ($LASTEXITCODE -ne 0) { $defDirStopGuardOk = $false }
            $ErrorActionPreference = $prevEapDef
        }
        foreach ($p in @(Get-Process -Name "tori-download-manager" -ErrorAction SilentlyContinue)) {
            if ($p.Path -and ($p.Path -like "$installDir\*")) {
                Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
                try { [void]$p.WaitForExit(5000) } catch {}
            }
        }

        $wv2UserDir = Join-Path $env:LOCALAPPDATA "com.tori.downloadmanager"
        Get-Item (Join-Path $appDataDir "tdm_storage.sqlite*") -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue
        if (Test-Path $wv2UserDir) { Remove-Item -LiteralPath $wv2UserDir -Recurse -Force -ErrorAction SilentlyContinue }

        $expectedWinDownloads = [System.IO.Path]::GetFullPath((Join-Path $env:USERPROFILE "Downloads")).TrimEnd('\', '/')
        $defDirProbeFile = Join-Path $expectedWinDownloads "cwqa_defdir_smoke.bin"
        if (Test-Path $defDirProbeFile) { Remove-Item -LiteralPath $defDirProbeFile -Force -ErrorAction SilentlyContinue }
        $defDirOtherFile = Join-Path (Join-Path $expectedWinDownloads "Other") "cwqa_defdir_smoke.bin"
        if (Test-Path $defDirOtherFile) { Remove-Item -LiteralPath $defDirOtherFile -Force -ErrorAction SilentlyContinue }

        $freshAppStderr = Join-Path $SafeOutputDir "desktop_clean_defdir_stderr.log"
        if (Test-Path $freshAppStderr) { Remove-Item -LiteralPath $freshAppStderr -Force -ErrorAction SilentlyContinue }

        $prevAllowLoop = $env:TORI_ALLOW_LOOPBACK
        $env:TORI_ALLOW_LOOPBACK = "1"
        $cleanProc = Start-Process -FilePath $exePath -RedirectStandardError $freshAppStderr -PassThru

        $resolvedDir = ""; $cleanAlive = $false; $dbErrDetail = ""; $rawAppSettingsDir = ""
        $legacyPlaceholder = @("C:", "Users", "User", "Downloads") -join "\"
        $pollLimit = [DateTime]::UtcNow.AddSeconds([Math]::Min(30, $PerTestTimeoutSec))
        $pyReadAppSettings = @'
import json, sqlite3, sys
try:
    c = sqlite3.connect(sys.argv[1], timeout=5.0)
    row = c.execute("SELECT value FROM engine_settings WHERE key='app_settings'").fetchone()
    c.close()
    if not row:
        print(json.dumps({"present": False, "dir": ""}))
    else:
        cfg = json.loads(row[0])
        print(json.dumps({"present": True, "dir": cfg.get("dir", "")}))
except Exception as exc:
    sys.stderr.write(f"DEFDIR_DB_ERR:{type(exc).__name__}:{exc}\n")
    sys.exit(1)
'@

        while ([DateTime]::UtcNow -lt $pollLimit) {
            if ($cleanProc.HasExited) { break }
            if ((Test-Path $dbPath) -and (Get-Command python -ErrorAction SilentlyContinue)) {
                $prevEapPy = $ErrorActionPreference; $ErrorActionPreference = "Continue"
                $pyDefOut = ($pyReadAppSettings | & python - $dbPath 2>&1 | Out-String).Trim()
                $pyDefCode = $LASTEXITCODE
                $ErrorActionPreference = $prevEapPy
                if ($pyDefCode -eq 0 -and $pyDefOut) {
                    try {
                        $obj = $pyDefOut | ConvertFrom-Json
                        $rawAppSettingsDir = [string]$obj.dir
                        if (-not [string]::IsNullOrWhiteSpace($rawAppSettingsDir)) {
                            $resolvedDir = [System.IO.Path]::GetFullPath($rawAppSettingsDir.Trim()).TrimEnd('\', '/')
                            break
                        }
                    } catch {
                        $dbErrDetail = $_.Exception.Message
                    }
                } else {
                    $dbErrDetail = ($pyDefOut -replace '[\r\n]+', ' ').Trim()
                }
            }
            Start-Sleep -Milliseconds 500
        }

        $cleanAlive = (-not $cleanProc.HasExited)
        $defDirMatch = ($resolvedDir -ne "") -and
            ($resolvedDir.ToLowerInvariant() -ne $legacyPlaceholder.ToLowerInvariant()) -and
            ($resolvedDir -ne ".") -and
            ($resolvedDir.ToLowerInvariant() -eq $expectedWinDownloads.ToLowerInvariant())
        $cwqaDefDirOk = $defDirStopGuardOk -and $cleanAlive -and $defDirMatch
        $defDirDetail = "alive=$cleanAlive, expected=$expectedWinDownloads, persistedDir='$rawAppSettingsDir'"
        if ($dbErrDetail) { $defDirDetail += ", dbErr=$dbErrDetail" }
        Record-Case -Suite "clean_install" -Id "CWQA-DEFDIR-01" -Name "Clean install with zero saved settings resolves real Windows Downloads path" `
            -Status $(if ($cwqaDefDirOk) { "PASS" } else { "FAIL" }) -ExitCode $(if ($cwqaDefDirOk) { 0 } else { 1 }) -Detail $defDirDetail

        # Download real loopback file using default settings without changing Settings or specifying destination
        if ($cleanAlive -and (Test-Path $hostPath) -and (Get-Command node -ErrorAction SilentlyContinue)) {
            $defDlJs = @'
const { spawn } = require('child_process');
const http = require('http');
const crypto = require('crypto');
const fs = require('fs');
const path = require('path');

const hostBin = process.argv[2];
const expectedDownloadsRoot = path.resolve(process.argv[3]).toLowerCase();

function pairNativeHost() {
  return new Promise((resolve, reject) => {
    const c = spawn(hostBin, [], { stdio: ['pipe', 'pipe', 'pipe'] });
    let buf = Buffer.alloc(0);
    let errText = '';
    const t = setTimeout(() => { try { c.kill(); } catch {} reject(new Error('pair timeout: ' + errText)); }, 10000);
    c.stderr.on('data', (d) => { errText += d.toString('utf8'); });
    c.stdout.on('data', (d) => {
      buf = Buffer.concat([buf, d]);
      if (buf.length >= 4) {
        const len = buf.readUInt32LE(0);
        if (buf.length >= 4 + len) {
          clearTimeout(t);
          try {
            const j = JSON.parse(buf.subarray(4, 4 + len).toString('utf8'));
            resolve(j);
          } catch (e) { reject(e); }
        }
      }
    });
    const body = Buffer.from(JSON.stringify({ action: 'pair' }), 'utf8');
    const hdr = Buffer.alloc(4); hdr.writeUInt32LE(body.length, 0);
    c.stdin.write(Buffer.concat([hdr, body])); c.stdin.end();
  });
}

(async () => {
  const payload = Buffer.alloc(1024 * 1024);
  for (let i = 0; i < payload.length; i += 4) payload.writeUInt32BE((i * 2654435761) >>> 0, i);
  const expectedSha = crypto.createHash('sha256').update(payload).digest('hex');

  const srv = http.createServer((req, res) => {
    res.writeHead(200, { 'Content-Type': 'application/octet-stream', 'Accept-Ranges': 'bytes', 'Content-Length': String(payload.length) });
    if (req.method !== 'HEAD') res.write(payload);
    res.end();
  });
  await new Promise((r) => srv.listen(0, '127.0.0.1', r));
  const { port: srvPort } = srv.address();
  const smokeFileName = `cwqa_defdir_smoke_${Date.now()}.bin`;
  let cleanupPath = null;

  try {
    const pair = await pairNativeHost();
    if (!pair || pair.status !== 'ok' || !pair.token || !pair.port) {
      throw new Error('Invalid pair response');
    }
    const postRes = await fetch(`http://127.0.0.1:${pair.port}/api/v1/downloads`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-Tori-Token': pair.token },
      body: JSON.stringify({ url: `http://127.0.0.1:${srvPort}/${smokeFileName}` })
    });
    const postJson = await postRes.json();
    const jobId = postJson.job_id || postJson.id;
    if (!postRes.ok || postJson.status !== 'ok' || !jobId) {
      throw new Error(`POST /api/v1/downloads failed (${postRes.status}): ${JSON.stringify(postJson)}`);
    }

    const deadline = Date.now() + 25000;
    let finalJob = null;
    while (Date.now() < deadline) {
      const getRes = await fetch(`http://127.0.0.1:${pair.port}/api/v1/downloads/${jobId}`, {
        headers: { 'X-Tori-Token': pair.token }
      });
      if (!getRes.ok) {
        throw new Error(`GET /api/v1/downloads/${jobId} failed (${getRes.status})`);
      }
      const job = await getRes.json();
      if (job.state === 'completed') { finalJob = job; break; }
      if (job.state === 'failed' || job.state === 'cancelled') {
        throw new Error(`Download ended in state=${job.state}: ${job.error_message || ''}`);
      }
      await new Promise((r) => setTimeout(r, 250));
    }
    if (!finalJob) throw new Error('Download timed out before completion');

    const targetPath = path.resolve(finalJob.target_path || '');
    const underExpectedRoot = targetPath.toLowerCase().startsWith(expectedDownloadsRoot + path.sep);
    const existsOnDisk = fs.existsSync(targetPath);
    if (underExpectedRoot && existsOnDisk) cleanupPath = targetPath;
    const actualSha = existsOnDisk ? crypto.createHash('sha256').update(fs.readFileSync(targetPath)).digest('hex') : null;
    const bytes = existsOnDisk ? fs.statSync(targetPath).size : 0;
    const ok = underExpectedRoot && existsOnDisk && actualSha === expectedSha && bytes === payload.length;
    console.log(JSON.stringify({ ok, jobId, targetPath, underExpectedRoot, existsOnDisk, shaMatch: actualSha === expectedSha, bytes }));
    process.exit(ok ? 0 : 1);
  } finally {
    if (cleanupPath) { try { fs.unlinkSync(cleanupPath); } catch {} }
    srv.close();
  }
})().catch((e) => {
  console.error(String(e && e.message || e));
  process.exit(1);
});
'@
            $prevEapDefDl = $ErrorActionPreference; $ErrorActionPreference = "Continue"
            $defDlOut = ($defDlJs | & node - $hostPath $expectedWinDownloads 2>&1 | Out-String).Trim()
            $defDlCode = $LASTEXITCODE
            $ErrorActionPreference = $prevEapDefDl
            Record-Case -Suite "clean_install" -Id "CWQA-DEFDIR-02" -Name "Clean-install Desktop completes HTTP download into Windows Downloads without Settings edits" `
                -Status $(if ($defDlCode -eq 0) { "PASS" } else { "FAIL" }) -ExitCode $defDlCode -Detail ($defDlOut -replace '[\r\n]+', ' ')
        } else {
            Record-Case -Suite "clean_install" -Id "CWQA-DEFDIR-02" -Name "Clean-install Desktop completes HTTP download into Windows Downloads without Settings edits" `
                -Status "FAIL" -ExitCode 1 -Detail "preconditionFailed: cleanAlive=$cleanAlive, hostExists=$(Test-Path $hostPath)"
        }

        if (Test-Path $guardPath) {
            $prevEapStop2 = $ErrorActionPreference; $ErrorActionPreference = "Continue"
            & $guardPath --install-dir $installDir --mode preuninstall --guard-upstream-basename tori-download-manager.exe --allow-force-after-graceful *> $null
            $ErrorActionPreference = $prevEapStop2
        }
        if (-not $cleanProc.HasExited) {
            Stop-Process -Id $cleanProc.Id -Force -ErrorAction SilentlyContinue
            try { [void]$cleanProc.WaitForExit(5000) } catch {}
        }
        if ($null -eq $prevAllowLoop) { Remove-Item Env:TORI_ALLOW_LOOPBACK -ErrorAction SilentlyContinue } else { $env:TORI_ALLOW_LOOPBACK = $prevAllowLoop }
        if (Test-Path $defDirProbeFile) { Remove-Item -LiteralPath $defDirProbeFile -Force -ErrorAction SilentlyContinue }
        if (Test-Path $defDirOtherFile) { Remove-Item -LiteralPath $defDirOtherFile -Force -ErrorAction SilentlyContinue }
    }
} elseif ($DryRunValidation.IsPresent) {
    Record-Case -Suite "preflight" -Id "CWQA-DRYRUN" -Name "Dry-run parameter, test-root, environment & pre-execution checks only (0 machine mutations)" -Status "NOT_TESTED" -Detail "Actual clean-OS install skipped in -DryRunValidation mode"
}

# 5. Standardized Machine-Readable `qa-results.json` & Human-Readable `qa-summary.md`
$totals = [ordered]@{
    PASS       = @($cases | Where-Object { $_.status -eq "PASS" }).Count
    FAIL       = @($cases | Where-Object { $_.status -eq "FAIL" }).Count
    SKIP       = @($cases | Where-Object { $_.status -eq "SKIP" }).Count
    TIMEOUT    = @($cases | Where-Object { $_.status -eq "TIMEOUT" }).Count
    NOT_TESTED = @($cases | Where-Object { $_.status -eq "NOT_TESTED" }).Count
    BLOCKED    = @($cases | Where-Object { $_.status -eq "BLOCKED" }).Count
}
$overall = if ($totals.FAIL -gt 0 -or $totals.TIMEOUT -gt 0) { "FAIL" } elseif ($totals.BLOCKED -gt 0) { "BLOCKED" } elseif ($totals.PASS -gt 0) { "PASS" } else { "NOT_TESTED" }

$sourceCommit = ""
try {
    $gitOut = & git -C $RepoRoot rev-parse HEAD 2>$null
    if ($gitOut) { $sourceCommit = $gitOut.Trim() }
} catch {
    $sourceCommit = ""
}

$qaResults = [ordered]@{
    schema_version    = 2
    gate              = "Gate 37.2"
    run_id            = $runId
    timestamp_utc     = (Get-Date).ToUniversalTime().ToString("o")
    source_commit     = $sourceCommit
    installer_version = $ExpectedVersion
    installer_sha256  = $actualInstSha
    environment_type  = $envClass
    is_clean_client_vm = ($envClass -in @("WINDOWS_10_CLIENT_VM", "WINDOWS_11_CLIENT_VM"))
    os                = [ordered]@{
        name         = $osInfo.Caption
        edition      = $osInfo.Caption
        build        = $osInfo.BuildNumber
        architecture = $osInfo.OSArchitecture
    }
    runner_or_vm_id   = $RunnerOrVmId
    checkpoint_info   = if ($CheckpointName) { $CheckpointName } else { $null }
    isolation_evidence = [ordered]@{
        test_root             = $SafeTestRoot
        output_dir            = $SafeOutputDir
        dry_run_only          = [bool]$DryRunValidation.IsPresent
        authenticode_status   = $authInfo.Status.ToString()
    }
    totals            = $totals
    overall_status    = $overall
    cases             = $cases
}

$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
$jsonPath = Join-Path $SafeOutputDir "qa-results.json"
$legacyJsonPath = Join-Path $SafeOutputDir "clean_windows_qa_report.json"
$mdPath   = Join-Path $SafeOutputDir "qa-summary.md"

$jsonText = ($qaResults | ConvertTo-Json -Depth 7) + "`n"
[System.IO.File]::WriteAllText($jsonPath, $jsonText, $utf8NoBom)
[System.IO.File]::WriteAllText($legacyJsonPath, $jsonText, $utf8NoBom)

$mdLines = @(
    "# TORI Clean Windows QA Summary - $envClass",
    "",
    "- **Run ID:** ``$runId``",
    "- **Environment Classification:** ``$envClass`` (Clean Client VM: ``$($qaResults.is_clean_client_vm)``)",
    "- **OS:** $($osInfo.Caption) (Build ``$($osInfo.BuildNumber)``, ``$($osInfo.OSArchitecture)``)",
    "- **Runner / VM ID:** ``$RunnerOrVmId``",
    "- **Installer:** v$ExpectedVersion (``$actualInstSha``, Authenticode: ``$($authInfo.Status)``)",
    "- **Counts:** PASS=``$($totals.PASS)`` | FAIL=``$($totals.FAIL)`` | TIMEOUT=``$($totals.TIMEOUT)`` | SKIP=``$($totals.SKIP)`` | NOT_TESTED=``$($totals.NOT_TESTED)`` | BLOCKED=``$($totals.BLOCKED)``",
    "- **Overall Status:** **``$overall``**",
    "",
    "| Suite | Case ID | Status | Duration (ms) | Detail |",
    "| :--- | :--- | :---: | ---: | :--- |"
)
foreach ($c in $cases) {
    $d = ($c.detail -replace '\|', '/')
    $mdLines += "| $($c.suite) | ``$($c.id)`` | **$($c.status)** | $($c.duration_ms) | $d |"
}
[System.IO.File]::WriteAllText($mdPath, (($mdLines -join "`n") + "`n"), $utf8NoBom)

Write-Host "`n=== CLEAN WINDOWS QA SUMMARY ($envClass): PASS=$($totals.PASS) FAIL=$($totals.FAIL) TIMEOUT=$($totals.TIMEOUT) SKIP=$($totals.SKIP) NOT_TESTED=$($totals.NOT_TESTED) ($jsonPath) ==="
if ($totals.FAIL -gt 0 -or $totals.TIMEOUT -gt 0) { exit 1 }
exit 0
