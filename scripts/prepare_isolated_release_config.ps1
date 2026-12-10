<#
.SYNOPSIS
  Generates an isolated Tauri v2 resource-override JSON for V2 release/RC builds
  without writing through or reading stale v1.0.9 binaries in shared junctions.
  Enforces conservative C: (25 GiB) and F: (10 GiB) storage headroom, target
  uniqueness, reparse safety, and custom NSIS process-guard template checks.
#>
param(
    [string]$WorktreeRoot = (Split-Path -Parent $PSScriptRoot),
    [Parameter(Mandatory = $true)]
    [string]$TargetDir,
    [ValidateSet("release", "debug")]
    [string]$Profile = "release",
    [Parameter(Mandatory = $true)]
    [string]$ToolsBinDir,
    [Parameter(Mandatory = $true)]
    [string]$OutConfigPath,
    [string]$EvidenceDir = "",
    [string]$ArtifactsDir = "",
    [ValidateRange(10.0, 100000.0)]
    [double]$MinimumFReserveGiB = 10.000,
    [ValidateRange(25.0, 100000.0)]
    [double]$MinimumCReserveGiB = 25.000,
    [ValidateRange(0.5, 100000.0)]
    [double]$ConservativeReleasePeakGiB = 9.000,
    [ValidateRange(0.5, 100000.0)]
    [double]$ConservativeCTempPeakGiB = 2.000,
    [switch]$SkipBeforeBuildCommand,
    [switch]$CheckStorageOnly,
    [switch]$RequireUniqueTarget
)

$ErrorActionPreference = "Stop"

$ExpectedThirdPartyHashes = @{
    "ffmpeg.exe"              = "b9989f24e63be74e72aa45fec10a114ce660b562e4303d5f296f4fc8ba7cc896"
    "ffprobe.exe"             = "73842bee6f270e85b2ab6fc3cfa715f614f16ad16700f5de6a9c1a2865cacf00"
    "yt-dlp.exe"              = "66674953fe251b89f4d08c5f0e35e0728679bd67ab3d7d05c0562af101dd3e7a"
    "LICENSE-THIRD-PARTY.txt" = "62fbe976b43e23822a854bf182c95dd9d632660c351b7d4a083e75131a6a3a12"
}

$StaleV109Hashes = @{
    "tori-download-manager.exe" = "65ee31ccd6b0a1a88f823844966bd64fb9832ac9ef589087823c65417c91e999"
    "tdm-native-host.exe"       = "90cbb76fe03c42b03736df78262b3486068f410d604c664d5e22fd4c7247479f"
    "tdm-cli.exe"               = "f25c29376e27d3a1025bbc39d09bae273c21d1fa6da4b62f44e0eea93a6ac368"
}

# Gate 38.9B debug QA binaries must never be mislabeled as release-profile NSIS binaries.
$KnownDebugQaHashes = @{
    "tori-download-manager.exe" = "5521b84b00e42eb63c719cf4b8ee6cbd282e24857e03dfbc1bdb31e8f3d306b0"
    "tdm-native-host.exe"       = "02080b2103ec8cb9bcc606ad786889ea450095181fb5b6b231239f0189656f6f"
}

$ForbiddenProtectedPrefixes = @(
    "F:\TORI\final tori download manager",
    "F:\TORI\worktrees\gate38_9a-final-closure",
    "F:\TORI\targets\gate38_9b-v2-desktop",
    "F:\TORI\targets\gate38_2",
    "F:\TORI\rc\v2-rc1-85518a55",
    "D:\TORI-PreUpgrade-Backup"
)

function Normalize-PathString([string]$PathValue) {
    if ([string]::IsNullOrWhiteSpace($PathValue)) { return "" }
    return [System.IO.Path]::GetFullPath($PathValue).TrimEnd('\')
}

function Assert-NotProtectedPath([string]$CandidatePath, [string]$Label) {
    $norm = Normalize-PathString $CandidatePath
    if (-not $norm) { return }
    foreach ($prot in $ForbiddenProtectedPrefixes) {
        if ($norm.Equals($prot, [System.StringComparison]::OrdinalIgnoreCase) -or
            $norm.StartsWith("$prot\", [System.StringComparison]::OrdinalIgnoreCase)) {
            throw "SAFETY_BLOCK: $Label ($norm) intersects protected historical/production path $prot."
        }
    }
    $root = [System.IO.Path]::GetPathRoot($norm).TrimEnd('\').TrimEnd(':')
    $vol = Get-Volume -DriveLetter $root -ErrorAction SilentlyContinue
    if ($vol -and $vol.DriveType -eq "Removable") {
        throw "SAFETY_BLOCK: $Label ($norm) targets removable drive ${root}: (protected backup media prohibited)."
    }
}

function Assert-UniqueEmptyDestination([string]$DirPath, [string]$Label) {
    if ([string]::IsNullOrWhiteSpace($DirPath)) { return }
    $norm = Normalize-PathString $DirPath
    Assert-NotProtectedPath $norm $Label
    if (Test-Path -LiteralPath $norm) {
        $existing = Get-ChildItem -LiteralPath $norm -Force -ErrorAction SilentlyContinue
        if ($existing) {
            throw "UNIQUE_TARGET_BLOCK: $Label already exists and is non-empty ($norm). Specify a fresh unique destination."
        }
    }
}

$resolvedWorktree = (Resolve-Path $WorktreeRoot).Path
$normWorktree = $resolvedWorktree.TrimEnd('\')
foreach ($protectedSrc in @("F:\TORI\final tori download manager", "F:\TORI\worktrees\gate38_9a-final-closure")) {
    if ($normWorktree.Equals($protectedSrc, [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "SAFETY_BLOCK: Refusing to generate release configuration inside protected repository/worktree ($normWorktree)."
    }
}

$normTarget = Normalize-PathString $TargetDir
Assert-NotProtectedPath $normTarget "TargetDir"
if ($EvidenceDir) { Assert-NotProtectedPath $EvidenceDir "EvidenceDir" }
if ($ArtifactsDir) { Assert-NotProtectedPath $ArtifactsDir "ArtifactsDir" }

if ($RequireUniqueTarget.IsPresent) {
    Assert-UniqueEmptyDestination $normTarget "TargetDir"
    if ($EvidenceDir) { Assert-UniqueEmptyDestination $EvidenceDir "EvidenceDir" }
    if ($ArtifactsDir) { Assert-UniqueEmptyDestination $ArtifactsDir "ArtifactsDir" }
}

$targetDrive = [System.IO.Path]::GetPathRoot($normTarget).TrimEnd('\').TrimEnd(':')
$sourceDrive = [System.IO.Path]::GetPathRoot($normWorktree).TrimEnd('\').TrimEnd(':')

$fFreeGiB = (Get-Volume -DriveLetter F).SizeRemaining / 1GB
$cFreeGiB = (Get-Volume -DriveLetter C).SizeRemaining / 1GB

if ($Profile -eq "release" -and $targetDrive -ieq "F") {
    throw ("STORAGE_RESERVE_BLOCK: Release build target on F: is prohibited (F: free=" + [math]::Round($fFreeGiB, 3) + " GiB, conservative release peak=" + $ConservativeReleasePeakGiB + " GiB, mandatory reserve=" + $MinimumFReserveGiB + " GiB). Use approved C: or external SSD.")
}

$projectedFFree = $fFreeGiB - $(if ($sourceDrive -ieq "F") { 0.250 } else { 0.000 })
if ($projectedFFree -lt $MinimumFReserveGiB) {
    throw ("F_STORAGE_RESERVE_BLOCK: Projected F: free=" + [math]::Round($projectedFFree, 3) + " GiB is below mandatory reserve " + $MinimumFReserveGiB + " GiB.")
}

$expectedCUse = if ($targetDrive -ieq "C") { $ConservativeReleasePeakGiB } else { $ConservativeCTempPeakGiB }
$projectedCFree = $cFreeGiB - $expectedCUse
if ($Profile -eq "release" -and $projectedCFree -lt $MinimumCReserveGiB) {
    throw ("C_STORAGE_RESERVE_BLOCK: C: free=" + [math]::Round($cFreeGiB, 3) + " GiB minus peak=" + $expectedCUse + " GiB yields " + [math]::Round($projectedCFree, 3) + " GiB (< mandatory C: reserve " + $MinimumCReserveGiB + " GiB).")
}

# Reparse/junction guards across source/UI paths (always checked)
foreach ($rel in @("resources", "resources\bin", "release", "ui", "ui\node_modules", "ui\dist", "src-tauri\nsis")) {
    $cand = Join-Path $resolvedWorktree $rel
    if (Test-Path -LiteralPath $cand) {
        $item = Get-Item -LiteralPath $cand -Force
        if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
            throw "JUNCTION_BLOCK: Refusing unsafe reparse point at $cand -> $($item.Target -join ',')"
        }
    }
}

# Static NSIS template & process-guard gate
$tauriConfPath = Join-Path $resolvedWorktree "src-tauri\tauri.conf.json"
$tauriConf = Get-Content -LiteralPath $tauriConfPath -Raw | ConvertFrom-Json
$nsisTemplateRel = $tauriConf.bundle.windows.nsis.template
if (-not $nsisTemplateRel) {
    throw "NSIS_SAFETY_BLOCK: tauri.conf.json must configure bundle.windows.nsis.template."
}
$nsisTemplatePath = Join-Path (Join-Path $resolvedWorktree "src-tauri") ($nsisTemplateRel -replace '/', '\')
$nsisHooksPath = Join-Path $resolvedWorktree "src-tauri\nsis\hooks.nsh"
foreach ($nsFile in @($nsisTemplatePath, $nsisHooksPath)) {
    if (-not (Test-Path -LiteralPath $nsFile)) {
        throw "NSIS_SAFETY_BLOCK: Missing required NSIS script $nsFile"
    }
    $nsContent = Get-Content -LiteralPath $nsFile -Raw
    foreach ($forbiddenToken in @("CheckIfAppIsRunning", "KillProcessCurrentUser", "FindProcessCurrentUser", "KillProcess", "FindProcess", "taskkill")) {
        if ($nsContent -match [regex]::Escape($forbiddenToken)) {
            throw "NSIS_SAFETY_BLOCK: Forbidden unsafe termination token '$forbiddenToken' found in $nsFile"
        }
    }
}

if ($CheckStorageOnly.IsPresent) {
    [ordered]@{
        storage_check        = "PASS"
        target_drive         = $targetDrive
        source_drive         = $sourceDrive
        c_free_gib           = [math]::Round($cFreeGiB, 3)
        projected_c_free_gib = [math]::Round($projectedCFree, 3)
        c_reserve_gib        = $MinimumCReserveGiB
        f_free_gib           = [math]::Round($fFreeGiB, 3)
        projected_f_free_gib = [math]::Round($projectedFFree, 3)
        f_reserve_gib        = $MinimumFReserveGiB
        nsis_safety_gate     = "PASS"
    } | ConvertTo-Json -Depth 4
    exit 0
}

$profileDir = Join-Path (Resolve-Path $normTarget).Path $Profile
$toolsDir = (Resolve-Path $ToolsBinDir).Path
if ($toolsDir.TrimEnd('\').StartsWith("F:\TORI\final tori download manager", [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "SAFETY_BLOCK: -ToolsBinDir must not point into protected original repository."
}
$toolsRoot = [System.IO.Path]::GetPathRoot($toolsDir).TrimEnd('\').TrimEnd(':')
$toolsVol = Get-Volume -DriveLetter $toolsRoot -ErrorAction SilentlyContinue
if ($toolsVol -and $toolsVol.DriveType -eq "Removable") {
    throw "SAFETY_BLOCK: -ToolsBinDir ($toolsDir) must not read from removable backup drive ${toolsRoot}:."
}

$hostExe  = Join-Path $profileDir "tdm-native-host.exe"
$cliExe   = Join-Path $profileDir "tdm-cli.exe"
$guardExe = Join-Path $profileDir "tdm-process-guard.exe"
foreach ($binPath in @($hostExe, $cliExe, $guardExe)) {
    if (-not (Test-Path -LiteralPath $binPath)) {
        throw "MISSING_V2_BINARY: Expected built binary at $binPath"
    }
    $name = Split-Path -Leaf $binPath
    $sha = (Get-FileHash $binPath -Algorithm SHA256).Hash.ToLower()
    if ($StaleV109Hashes.ContainsKey($name) -and $sha -eq $StaleV109Hashes[$name]) {
        throw "STALE_V109_BLOCK: $binPath matches stale v1.0.9 hash ($sha)"
    }
    if ($Profile -eq "release" -and $KnownDebugQaHashes.ContainsKey($name) -and $sha -eq $KnownDebugQaHashes[$name]) {
        throw "DEBUG_BINARY_BLOCK: Refusing Gate 38.9B debug $name inside release bundle ($sha)"
    }
}

$licensePath = Join-Path $resolvedWorktree "resources\LICENSE-THIRD-PARTY.txt"
if (-not (Test-Path -LiteralPath $licensePath)) {
    throw "MISSING_LICENSE: $licensePath not found"
}
$licSha = (Get-FileHash $licensePath -Algorithm SHA256).Hash.ToLower()
if ($licSha -ne $ExpectedThirdPartyHashes["LICENSE-THIRD-PARTY.txt"]) {
    throw "HASH_MISMATCH: LICENSE-THIRD-PARTY.txt expected $($ExpectedThirdPartyHashes['LICENSE-THIRD-PARTY.txt']), got $licSha"
}

foreach ($tool in @("ffmpeg.exe", "ffprobe.exe", "yt-dlp.exe")) {
    $toolPath = Join-Path $toolsDir $tool
    if (-not (Test-Path -LiteralPath $toolPath)) {
        throw "MISSING_TOOL: Expected $toolPath"
    }
    $sha = (Get-FileHash $toolPath -Algorithm SHA256).Hash.ToLower()
    if ($sha -ne $ExpectedThirdPartyHashes[$tool]) {
        throw "HASH_MISMATCH: $toolPath expected $($ExpectedThirdPartyHashes[$tool]), got $sha"
    }
}

$resourcesMap = [ordered]@{
    "../resources/bin/ffmpeg.exe"            = $null
    "../resources/bin/ffprobe.exe"           = $null
    "../resources/bin/yt-dlp.exe"            = $null
    "../resources/bin/tdm-native-host.exe"   = $null
    "../resources/bin/tdm-cli.exe"           = $null
    "../resources/bin/tdm-process-guard.exe" = $null
    "../resources/LICENSE-THIRD-PARTY.txt"   = $null
    (Join-Path $toolsDir "ffmpeg.exe")       = "bin/ffmpeg.exe"
    (Join-Path $toolsDir "ffprobe.exe")      = "bin/ffprobe.exe"
    (Join-Path $toolsDir "yt-dlp.exe")       = "bin/yt-dlp.exe"
    $hostExe                                 = "bin/tdm-native-host.exe"
    $cliExe                                  = "bin/tdm-cli.exe"
    $guardExe                                = "bin/tdm-process-guard.exe"
    $licensePath                             = "LICENSE-THIRD-PARTY.txt"
}

$overrideObj = [ordered]@{
    bundle = [ordered]@{
        resources = $resourcesMap
    }
}
if ($SkipBeforeBuildCommand.IsPresent) {
    $overrideObj["build"] = [ordered]@{
        beforeBuildCommand = ""
    }
}

$outParent = Split-Path -Parent $OutConfigPath
if ($outParent -and -not (Test-Path -LiteralPath $outParent)) {
    New-Item -ItemType Directory -Force -Path $outParent | Out-Null
}
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText($OutConfigPath, ($overrideObj | ConvertTo-Json -Depth 6), $utf8NoBom)

[ordered]@{
    worktree_root        = $resolvedWorktree
    profile              = $Profile
    target_profile_dir   = $profileDir
    tools_bin_dir        = $toolsDir
    override_config_path = $OutConfigPath
    native_host_sha256   = (Get-FileHash $hostExe -Algorithm SHA256).Hash.ToLower()
    cli_sha256           = (Get-FileHash $cliExe -Algorithm SHA256).Hash.ToLower()
    process_guard_sha256 = (Get-FileHash $guardExe -Algorithm SHA256).Hash.ToLower()
    stale_v109_excluded  = $true
    nsis_safety_gate     = "PASS"
} | ConvertTo-Json -Depth 4
