<#
.SYNOPSIS
  Supervised V2.0.0-rc.1 release compiler, offline frontend builder,
  fail-closed PE32+/NSIS validator, and isolated artifact stager.
  Supports immutable C: source snapshots (Method B) and worktrees without
  touching protected production/historical directories, auto-signing, or
  modifying public updater feeds.
#>
param(
    [Parameter(Mandatory = $true)]
    [string]$TargetDir,
    [Parameter(Mandatory = $true)]
    [string]$ToolsBinDir,
    [string]$WorktreeRoot = (Split-Path -Parent $PSScriptRoot),
    [string]$EvidenceDir = "",
    [string]$ArtifactsDir = "",
    [string]$ExpectedSourceSnapshotDigest = "",
    [string]$SourceProvenanceMethod = "",
    [string]$BaselineCommit = "85518a55d2960029e483879db2f06b4fabc0b3c7",
    [ValidateRange(10.0, 100000.0)]
    [double]$MinimumFReserveGiB = 10.000,
    [ValidateRange(25.0, 100000.0)]
    [double]$MinimumCReserveGiB = 25.000,
    [ValidateRange(0.5, 100000.0)]
    [double]$ConservativeReleasePeakGiB = 9.000,
    [switch]$AuthorizeReleaseBuild,
    [switch]$SignUpdater,
    [switch]$SignAuthenticode,
    [switch]$RequireAuthenticode,
    [string]$SignToolPath = "",
    [string]$CertThumbprint = $env:TORI_AUTHENTICODE_THUMBPRINT,
    [string]$CertPfxPath = $env:TORI_AUTHENTICODE_PFX_PATH,
    [string]$CertPfxPasswordEnv = "TORI_AUTHENTICODE_PFX_PASSWORD",
    [string]$TimestampUrl = "http://timestamp.digicert.com",
    [switch]$VerifyOnly
)

$ErrorActionPreference = "Stop"
$WorktreeRoot = (Resolve-Path $WorktreeRoot).Path
if ($WorktreeRoot.TrimEnd('\') -ieq "F:\TORI\final tori download manager" -or
    $WorktreeRoot.TrimEnd('\') -ieq "F:\TORI\worktrees\gate38_9a-final-closure") {
    throw "SAFETY_BLOCK: Refusing to run release build inside protected original repository or baseline worktree."
}
if (-not $VerifyOnly.IsPresent -and -not $AuthorizeReleaseBuild.IsPresent) {
    throw "AUTHORIZATION_BLOCK: Pass -AuthorizeReleaseBuild explicitly to permit release compilation and NSIS packaging."
}

Set-Location $WorktreeRoot
$env:CARGO_INCREMENTAL = "0"
$env:CARGO_TARGET_DIR = $TargetDir

$StaleOrDebugBinaryHashes = @{
    "65ee31ccd6b0a1a88f823844966bd64fb9832ac9ef589087823c65417c91e999" = "stale v1.0.9 Desktop"
    "90cbb76fe03c42b03736df78262b3486068f410d604c664d5e22fd4c7247479f" = "stale v1.0.9 Native Host"
    "f25c29376e27d3a1025bbc39d09bae273c21d1fa6da4b62f44e0eea93a6ac368" = "stale v1.0.9 CLI"
    "5521b84b00e42eb63c719cf4b8ee6cbd282e24857e03dfbc1bdb31e8f3d306b0" = "Gate 38.9B debug Desktop"
    "02080b2103ec8cb9bcc606ad786889ea450095181fb5b6b231239f0189656f6f" = "Gate 38.9B debug Native Host"
}

function Get-CanonicalTreeDigest {
    param(
        [Parameter(Mandatory = $true)][string]$RootDir,
        [string[]]$SkipNames = @(".git", "target", "node_modules", "dist")
    )
    $rootFull = [System.IO.Path]::GetFullPath($RootDir).TrimEnd('\')
    $stack = New-Object System.Collections.Generic.Stack[string]
    $stack.Push($rootFull)
    $relList = New-Object System.Collections.Generic.List[string]

    while ($stack.Count -gt 0) {
        $cur = $stack.Pop()
        $dirInfo = [System.IO.DirectoryInfo]::new($cur)
        foreach ($sub in $dirInfo.GetDirectories()) {
            if ($sub.Name -in $SkipNames -or $sub.Name.StartsWith(".tmp-")) { continue }
            if ($sub.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
                throw "JUNCTION_BLOCK: Refusing reparse directory inside source root: $($sub.FullName)"
            }
            $stack.Push($sub.FullName)
        }
        foreach ($f in $dirInfo.GetFiles()) {
            if ($f.Name -in $SkipNames -or $f.Name.StartsWith(".tmp-")) { continue }
            if ($f.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
                throw "JUNCTION_BLOCK: Refusing reparse file inside source root: $($f.FullName)"
            }
            $rel = $f.FullName.Substring($rootFull.Length + 1).Replace('\', '/')
            $relList.Add($rel)
        }
    }

    $sorted = [System.Linq.Enumerable]::OrderBy($relList, [Func[string, string]]{ param($s) $s }, [System.StringComparer]::Ordinal)
    $sha = [System.Security.Cryptography.SHA256]::Create()
    $sb = New-Object System.Text.StringBuilder
    $count = 0
    foreach ($rel in $sorted) {
        $full = Join-Path $rootFull ($rel.Replace('/', '\'))
        $bytes = [System.IO.File]::ReadAllBytes($full)
        $h = ([BitConverter]::ToString($sha.ComputeHash($bytes)) -replace '-', '').ToLowerInvariant()
        [void]$sb.Append("$h  $rel`n")
        $count++
    }
    $digest = ([BitConverter]::ToString($sha.ComputeHash([System.Text.Encoding]::UTF8.GetBytes($sb.ToString()))) -replace '-', '').ToLowerInvariant()
    return [ordered]@{
        digest      = $digest
        file_count  = $count
    }
}

function Get-PeImportDllNames {
    param([Parameter(Mandatory = $true)][string]$FilePath)
    $bytes = [System.IO.File]::ReadAllBytes($FilePath)
    if ($bytes.Length -lt 256) { throw "INVALID_PE: $FilePath too small ($($bytes.Length) B)" }
    if ([BitConverter]::ToUInt16($bytes, 0) -ne 0x5A4D) { throw "INVALID_PE: Missing MZ header in $FilePath" }
    $peOff = [BitConverter]::ToInt32($bytes, 0x3C)
    if ($peOff -lt 0 -or ($peOff + 26) -gt $bytes.Length) { throw "INVALID_PE: Invalid e_lfanew in $FilePath" }
    if ([System.Text.Encoding]::ASCII.GetString($bytes, $peOff, 4) -ne "PE`0`0") {
        throw "INVALID_PE: Missing PE signature in $FilePath"
    }
    $numSections = [BitConverter]::ToUInt16($bytes, $peOff + 6)
    $optSize = [BitConverter]::ToUInt16($bytes, $peOff + 20)
    $optStart = $peOff + 24
    if (($optStart + $optSize) -gt $bytes.Length) { throw "INVALID_PE: Truncated optional header in $FilePath" }
    $magic = [BitConverter]::ToUInt16($bytes, $optStart)
    $importEntryOff = if ($magic -eq 0x020B) { $optStart + 120 } elseif ($magic -eq 0x010B) { $optStart + 104 } else {
        throw ("ARCH_BLOCK: Unsupported PE optional magic 0x{0:X4} in $FilePath" -f $magic)
    }
    $numRvaOff = if ($magic -eq 0x020B) { $optStart + 108 } else { $optStart + 92 }
    $numDataDirs = [BitConverter]::ToUInt32($bytes, $numRvaOff)
    if ($numDataDirs -lt 2) { return @() }
    $importRva = [BitConverter]::ToUInt32($bytes, $importEntryOff)
    $importSize = [BitConverter]::ToUInt32($bytes, $importEntryOff + 4)
    if ($importRva -eq 0 -or $importSize -eq 0) { return @() }

    $secStart = $optStart + $optSize
    $sections = @()
    for ($i = 0; $i -lt $numSections; $i++) {
        $sOff = $secStart + ($i * 40)
        if (($sOff + 40) -gt $bytes.Length) { break }
        $sections += [pscustomobject]@{
            VirtualSize      = [BitConverter]::ToUInt32($bytes, $sOff + 8)
            VirtualAddress   = [BitConverter]::ToUInt32($bytes, $sOff + 12)
            SizeOfRawData    = [BitConverter]::ToUInt32($bytes, $sOff + 16)
            PointerToRawData = [BitConverter]::ToUInt32($bytes, $sOff + 20)
        }
    }

    function Convert-RvaToRaw([uint32]$rva, $secs) {
        foreach ($s in $secs) {
            $span = [Math]::Max($s.VirtualSize, $s.SizeOfRawData)
            if ($rva -ge $s.VirtualAddress -and $rva -lt ($s.VirtualAddress + $span)) {
                return [int]($s.PointerToRawData + ($rva - $s.VirtualAddress))
            }
        }
        return -1
    }

    $descOff = Convert-RvaToRaw $importRva $sections
    if ($descOff -lt 0) { throw "INVALID_PE: Cannot map Import Directory RVA in $FilePath" }
    $dlls = New-Object System.Collections.Generic.List[string]
    while (($descOff + 20) -le $bytes.Length) {
        $origFirst = [BitConverter]::ToUInt32($bytes, $descOff)
        $timeDate = [BitConverter]::ToUInt32($bytes, $descOff + 4)
        $fwdChain = [BitConverter]::ToUInt32($bytes, $descOff + 8)
        $nameRva = [BitConverter]::ToUInt32($bytes, $descOff + 12)
        $firstThunk = [BitConverter]::ToUInt32($bytes, $descOff + 16)
        if ($origFirst -eq 0 -and $timeDate -eq 0 -and $fwdChain -eq 0 -and $nameRva -eq 0 -and $firstThunk -eq 0) {
            break
        }
        if ($nameRva -gt 0) {
            $nameOff = Convert-RvaToRaw $nameRva $sections
            if ($nameOff -ge 0 -and $nameOff -lt $bytes.Length) {
                $endOff = $nameOff
                while ($endOff -lt $bytes.Length -and $bytes[$endOff] -ne 0) { $endOff++ }
                $dllName = [System.Text.Encoding]::ASCII.GetString($bytes, $nameOff, $endOff - $nameOff)
                if ($dllName) { $dlls.Add($dllName) }
            }
        }
        $descOff += 20
    }
    return @($dlls)
}

function Assert-Pe64ValidBinary {
    param(
        [string]$FilePath,
        [switch]$AllowNsisX86Stub
    )
    if (-not (Test-Path -LiteralPath $FilePath -PathType Leaf)) {
        throw "MISSING_BINARY: $FilePath not found"
    }
    $fs = [System.IO.File]::OpenRead($FilePath)
    try {
        if ($fs.Length -lt 256) { throw "INVALID_PE: $FilePath too small ($($fs.Length) B)" }
        $buf = New-Object byte[] ([Math]::Min([int]$fs.Length, 4096))
        [void]$fs.Read($buf, 0, $buf.Length)
        if ([BitConverter]::ToUInt16($buf, 0) -ne 0x5A4D) { throw "INVALID_PE: Missing MZ header in $FilePath" }
        $peOff = [BitConverter]::ToUInt32($buf, 0x3C)
        if ($peOff + 26 -gt $buf.Length) { throw "INVALID_PE: Invalid e_lfanew in $FilePath" }
        if ([System.Text.Encoding]::ASCII.GetString($buf, $peOff, 4) -ne "PE`0`0") {
            throw "INVALID_PE: Missing PE signature in $FilePath"
        }
        $machine = [BitConverter]::ToUInt16($buf, $peOff + 4)
        $magic = [BitConverter]::ToUInt16($buf, $peOff + 24)
        $isPe64 = ($machine -eq 0x8664 -and $magic -eq 0x020B)
        $isNsisPe32 = ($machine -eq 0x014C -and $magic -eq 0x010B)
        if (-not ($isPe64 -or ($AllowNsisX86Stub.IsPresent -and $isNsisPe32))) {
            throw ("ARCH_BLOCK: Unexpected PE machine/magic (0x{0:X4}/0x{1:X4}) in $FilePath" -f $machine, $magic)
        }
    } finally {
        $fs.Dispose()
    }
    $importDlls = @(Get-PeImportDllNames -FilePath $FilePath)
    $forbiddenRuntimeDlls = @($importDlls | Where-Object { $_ -imatch '^(vcruntime|msvcp|concrt|vccorlib|mfc|ucrtbased).*\.dll$' })
    if ($forbiddenRuntimeDlls.Count -gt 0) {
        throw ("DYNAMIC_MSVC_CRT_BLOCK: $FilePath imports non-system MSVC runtime DLL(s): " + ($forbiddenRuntimeDlls -join ', '))
    }
    $sha = (Get-FileHash -LiteralPath $FilePath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($StaleOrDebugBinaryHashes.ContainsKey($sha)) {
        throw "STALE_OR_DEBUG_BINARY_BLOCK: $FilePath matches $($StaleOrDebugBinaryHashes[$sha]) ($sha)"
    }
    return [ordered]@{
        path        = $FilePath
        size        = (Get-Item -LiteralPath $FilePath).Length
        sha256      = $sha
        import_dlls = $importDlls
    }
}

function Assert-LiveDiskHeadroom {
    param([string]$PhaseLabel, [double]$MinC, [double]$MinF)
    $cFree = (Get-Volume -DriveLetter C).SizeRemaining / 1GB
    $fFree = (Get-Volume -DriveLetter F).SizeRemaining / 1GB
    if ($cFree -lt $MinC) {
        throw ("C_RESERVE_GUARD_TRIGGERED [$PhaseLabel]: C: free=" + [math]::Round($cFree, 3) + " GiB < reserve " + $MinC + " GiB")
    }
    if ($fFree -lt $MinF) {
        throw ("F_RESERVE_GUARD_TRIGGERED [$PhaseLabel]: F: free=" + [math]::Round($fFree, 3) + " GiB < reserve " + $MinF + " GiB")
    }
}

function Resolve-SignTool {
    param([string]$ExplicitPath)
    if ($ExplicitPath -and (Test-Path -LiteralPath $ExplicitPath)) { return $ExplicitPath }
    $cmd = Get-Command signtool.exe -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $kits = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin" -Recurse -Filter "signtool.exe" -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match "\\x64\\signtool\.exe$" } |
        Sort-Object FullName -Descending |
        Select-Object -First 1
    if ($kits) { return $kits.FullName }
    return $null
}

function Invoke-AuthenticodeSign {
    param([string]$ToolPath, [string]$TargetFile, [string]$Thumbprint, [string]$PfxPath, [string]$PfxPassword, [string]$TsaUrl)
    if (-not (Test-Path -LiteralPath $TargetFile)) { throw "Authenticode target file not found: $TargetFile" }
    $argsList = @("sign", "/fd", "SHA256", "/tr", $TsaUrl, "/td", "SHA256", "/d", "TORI Download Manager")
    if ($Thumbprint) { $argsList += @("/sha1", $Thumbprint) }
    elseif ($PfxPath) {
        $argsList += @("/f", $PfxPath)
        if ($PfxPassword) { $argsList += @("/p", $PfxPassword) }
    } else { throw "No Authenticode certificate configured." }
    $argsList += $TargetFile
    & $ToolPath @argsList | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "signtool sign failed for $TargetFile (exit code $LASTEXITCODE)" }
    & $ToolPath verify /pa /v $TargetFile | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "signtool verify /pa failed for $TargetFile (exit code $LASTEXITCODE)" }
}

$shouldSign = $SignAuthenticode.IsPresent -or $RequireAuthenticode.IsPresent
$resolvedSignTool = Resolve-SignTool -ExplicitPath $SignToolPath
$pfxPassword = if ($CertPfxPasswordEnv) { [Environment]::GetEnvironmentVariable($CertPfxPasswordEnv) } else { $null }
$hasCertCreds = [bool]($CertThumbprint -or ($CertPfxPath -and (Test-Path -LiteralPath $CertPfxPath)))

if ($RequireAuthenticode.IsPresent) {
    if (-not $resolvedSignTool) { throw "AUTHENTICODE_REQUIRED_ERROR: signtool.exe not found on host." }
    if (-not $hasCertCreds) { throw "AUTHENTICODE_REQUIRED_ERROR: No Authenticode cert configured." }
}

function Test-OfflineNpmLockCoverage {
    param([string]$PackageLockPath, [string]$NpmCacheRoot)
    if (-not (Test-Path -LiteralPath $PackageLockPath -PathType Leaf)) {
        return [ordered]@{ ok = $false; missing_count = -1; checked_win = 0; reason = "missing package-lock.json" }
    }
    $cacache = Join-Path $NpmCacheRoot "_cacache"
    if (-not $NpmCacheRoot -or -not (Test-Path -LiteralPath $cacache)) {
        return [ordered]@{ ok = $false; missing_count = -1; checked_win = 0; reason = "missing _cacache" }
    }
    $raw = Get-Content -LiteralPath $PackageLockPath -Raw
    Add-Type -AssemblyName System.Web.Extensions
    $jss = New-Object System.Web.Script.Serialization.JavaScriptSerializer
    $jss.MaxJsonLength = 67108864
    $lockObj = $jss.DeserializeObject($raw)
    $pkgs = $lockObj["packages"]
    $missing = New-Object System.Collections.Generic.List[string]
    $checked = 0
    foreach ($pkgName in $pkgs.Keys) {
        if ($pkgName -eq "") { continue }
        $pkg = $pkgs[$pkgName]
        $osArr = if ($pkg.ContainsKey("os")) { @($pkg["os"]) | Where-Object { $_ } } else { @() }
        $cpuArr = if ($pkg.ContainsKey("cpu")) { @($pkg["cpu"]) | Where-Object { $_ } } else { @() }
        if ($osArr.Count -gt 0 -and ($osArr -notcontains "win32")) { continue }
        if ($cpuArr.Count -gt 0 -and ($cpuArr -notcontains "x64")) { continue }
        $checked++
        $integ = if ($pkg.ContainsKey("integrity")) { [string]$pkg["integrity"] } else { "" }
        if (-not $integ.StartsWith("sha512-")) {
            $missing.Add("$pkgName (no sha512)")
            continue
        }
        $hex = ([BitConverter]::ToString([Convert]::FromBase64String($integ.Substring(7))) -replace '-', '').ToLowerInvariant()
        $contentFile = Join-Path (Join-Path (Join-Path (Join-Path $cacache "content-v2\sha512") $hex.Substring(0,2)) $hex.Substring(2,2)) $hex.Substring(4)
        if (-not (Test-Path -LiteralPath $contentFile -PathType Leaf)) {
            $missing.Add($pkgName)
        }
    }
    return [ordered]@{
        ok            = ($missing.Count -eq 0)
        checked_win   = $checked
        missing_count = $missing.Count
        missing       = @($missing)
    }
}

$pkgLockPath = Join-Path $WorktreeRoot "ui\package-lock.json"
$cargoLockPath = Join-Path $WorktreeRoot "Cargo.lock"
$uiNodeModules = Join-Path $WorktreeRoot "ui\node_modules"
$uiDistDir = Join-Path $WorktreeRoot "ui\dist"
$npmCacheDir = (& npm.cmd config get cache 2>$null | Out-String).Trim()
$npmLockCoverage = Test-OfflineNpmLockCoverage -PackageLockPath $pkgLockPath -NpmCacheRoot $npmCacheDir
$npmCacacheAvailable = [bool]$npmLockCoverage.ok
$uiNodeModulesJunction = [bool]((Test-Path -LiteralPath $uiNodeModules) -and ((Get-Item -LiteralPath $uiNodeModules -Force).Attributes -band [System.IO.FileAttributes]::ReparsePoint))
if ($uiNodeModulesJunction) {
    throw "JUNCTION_BLOCK: Refusing reparse point at $uiNodeModules"
}
if ((Test-Path -LiteralPath $uiDistDir) -and ((Get-Item -LiteralPath $uiDistDir -Force).Attributes -band [System.IO.FileAttributes]::ReparsePoint)) {
    throw "JUNCTION_BLOCK: Refusing reparse point at $uiDistDir"
}

$snapBefore = Get-CanonicalTreeDigest -RootDir $WorktreeRoot
if ($ExpectedSourceSnapshotDigest -and ($snapBefore.digest -ne $ExpectedSourceSnapshotDigest.ToLowerInvariant())) {
    throw "PROVENANCE_MISMATCH: Expected source snapshot $($ExpectedSourceSnapshotDigest), got $($snapBefore.digest)"
}

if ($VerifyOnly.IsPresent) {
    $storageCheckJson = & "$PSScriptRoot\prepare_isolated_release_config.ps1" `
        -WorktreeRoot $WorktreeRoot `
        -TargetDir $TargetDir `
        -Profile release `
        -ToolsBinDir $ToolsBinDir `
        -OutConfigPath (Join-Path $TargetDir "release\_storage_preflight.tmp.json") `
        -EvidenceDir $EvidenceDir `
        -ArtifactsDir $ArtifactsDir `
        -MinimumFReserveGiB $MinimumFReserveGiB `
        -MinimumCReserveGiB $MinimumCReserveGiB `
        -ConservativeReleasePeakGiB $ConservativeReleasePeakGiB `
        -CheckStorageOnly | Out-String
    $storageInfo = $storageCheckJson | ConvertFrom-Json
    [ordered]@{
        worktreeRoot           = $WorktreeRoot
        targetDir              = $TargetDir
        evidenceDir            = $EvidenceDir
        artifactsDir           = $ArtifactsDir
        sourceFilesCount       = $snapBefore.file_count
        sourceSnapshotDigest   = $snapBefore.digest
        packageLockExists      = (Test-Path -LiteralPath $pkgLockPath)
        npmCachePath           = $npmCacheDir
        npmCacheAvailable      = $npmCacacheAvailable
        npmWinPackagesChecked  = $npmLockCoverage.checked_win
        npmMissingWinPackages  = $npmLockCoverage.missing_count
        uiNodeModulesJunction  = $uiNodeModulesJunction
        fFreeGiB               = $storageInfo.f_free_gib
        cFreeGiB               = $storageInfo.c_free_gib
        projectedFFreeGiB      = $storageInfo.projected_f_free_gib
        projectedCFreeGiB      = $storageInfo.projected_c_free_gib
        fSafeForReleaseBuild   = ($storageInfo.projected_f_free_gib -ge $MinimumFReserveGiB)
        cSafeForReleaseBuild   = ($storageInfo.projected_c_free_gib -ge $MinimumCReserveGiB)
        nsisSafetyGate         = $storageInfo.nsis_safety_gate
        cargoIncremental       = $env:CARGO_INCREMENTAL
        windowsX64ReleaseCrtLinkage = "static (+crt-static)"
        signToolAvailable      = [bool]$resolvedSignTool
        credentialsConfigured  = $hasCertCreds
        authenticodeReady      = [bool]($resolvedSignTool -and $hasCertCreds)
    } | ConvertTo-Json -Depth 4
    exit 0
}

# Pre-build gate: enforce F:/C: reserves, unique non-existing destinations, reparse safety, and custom NSIS gate BEFORE creating directories
& "$PSScriptRoot\prepare_isolated_release_config.ps1" `
    -WorktreeRoot $WorktreeRoot `
    -TargetDir $TargetDir `
    -Profile release `
    -ToolsBinDir $ToolsBinDir `
    -OutConfigPath (Join-Path $TargetDir "release\_storage_preflight.tmp.json") `
    -EvidenceDir $EvidenceDir `
    -ArtifactsDir $ArtifactsDir `
    -MinimumFReserveGiB $MinimumFReserveGiB `
    -MinimumCReserveGiB $MinimumCReserveGiB `
    -ConservativeReleasePeakGiB $ConservativeReleasePeakGiB `
    -RequireUniqueTarget `
    -CheckStorageOnly | Out-Host

if (-not (Test-Path -LiteralPath $pkgLockPath)) {
    throw "MISSING_LOCKFILE: Expected $pkgLockPath for offline npm ci."
}
if (-not $npmCacacheAvailable) {
    throw "OFFLINE_NPM_CACHE_MISSING: Offline npm cache (_cacache) not found at '$npmCacheDir'."
}

New-Item -ItemType Directory -Force -Path $TargetDir | Out-Null
if ($EvidenceDir) { New-Item -ItemType Directory -Force -Path $EvidenceDir | Out-Null }
if ($ArtifactsDir) { New-Item -ItemType Directory -Force -Path $ArtifactsDir | Out-Null }

Assert-LiveDiskHeadroom -PhaseLabel "PreFrontend" -MinC $MinimumCReserveGiB -MinF $MinimumFReserveGiB
Write-Host "Installing locked offline frontend dependencies via npm ci --offline..."
& npm.cmd --prefix ui ci --offline --no-audit --no-fund
if ($LASTEXITCODE -ne 0) { throw "Offline npm ci failed with exit code $LASTEXITCODE" }
if ((Get-Item -LiteralPath $uiNodeModules -Force).Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
    throw "JUNCTION_BLOCK: Refusing reparse point created at $uiNodeModules"
}

Write-Host "Building fresh UI bundle inside $WorktreeRoot..."
& npm.cmd --prefix ui run build
if ($LASTEXITCODE -ne 0) { throw "UI build failed with exit code $LASTEXITCODE" }
$uiDistDigest = (Get-CanonicalTreeDigest -RootDir $uiDistDir -SkipNames @()).digest

# Scoped Windows x64 MSVC static CRT linkage strictly for release packaging binaries
# (keeps cargo test, debug builds, and unrelated targets unaffected).
$prevX64MsvcRustflags = [Environment]::GetEnvironmentVariable("CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS", "Process")
$crtStaticFlag = "-C target-feature=+crt-static"
$scopedX64MsvcRustflags = if ([string]::IsNullOrWhiteSpace($prevX64MsvcRustflags)) {
    $crtStaticFlag
} elseif ($prevX64MsvcRustflags -match '(^|\s)(-C\s*target-feature=[^\s]*\+crt-static|-Ctarget-feature=[^\s]*\+crt-static)') {
    $prevX64MsvcRustflags
} else {
    "$prevX64MsvcRustflags $crtStaticFlag"
}

try {
    [Environment]::SetEnvironmentVariable("CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS", $scopedX64MsvcRustflags, "Process")

    Assert-LiveDiskHeadroom -PhaseLabel "PreCompanionBuild" -MinC $MinimumCReserveGiB -MinF $MinimumFReserveGiB
    Write-Host "Building release companion binaries with static MSVC CRT (tdm-native-host, tdm-cli, tdm-process-guard)..."
    cargo build --release --locked --offline -p tdm-native-host -p tdm-cli -p tdm-process-guard
    if ($LASTEXITCODE -ne 0) { throw "Companion release build failed with exit code $LASTEXITCODE" }

    $releaseBinDir = Join-Path $TargetDir "release"
    $hostMeta  = Assert-Pe64ValidBinary -FilePath (Join-Path $releaseBinDir "tdm-native-host.exe")
    $cliMeta   = Assert-Pe64ValidBinary -FilePath (Join-Path $releaseBinDir "tdm-cli.exe")
    $guardMeta = Assert-Pe64ValidBinary -FilePath (Join-Path $releaseBinDir "tdm-process-guard.exe")

    $env:TDM_PROCESS_GUARD_BIN = (Join-Path $releaseBinDir "tdm-process-guard.exe")
    $overridePath = Join-Path $releaseBinDir "tori-release-override.tauri.conf.json"
    & "$PSScriptRoot\prepare_isolated_release_config.ps1" `
        -WorktreeRoot $WorktreeRoot `
        -TargetDir $TargetDir `
        -Profile release `
        -ToolsBinDir $ToolsBinDir `
        -OutConfigPath $overridePath `
        -MinimumFReserveGiB $MinimumFReserveGiB `
        -MinimumCReserveGiB $MinimumCReserveGiB `
        -ConservativeReleasePeakGiB $ConservativeReleasePeakGiB `
        -SkipBeforeBuildCommand | Out-Host

    if ($shouldSign -and $hasCertCreds) {
        foreach ($bin in @($hostMeta.path, $cliMeta.path, $guardMeta.path)) {
            Invoke-AuthenticodeSign -ToolPath $resolvedSignTool -TargetFile $bin -Thumbprint $CertThumbprint -PfxPath $CertPfxPath -PfxPassword $pfxPassword -TsaUrl $TimestampUrl
        }
    }

    $signArgs = @()
    if ($SignUpdater.IsPresent) {
        $keyPath = Join-Path $env:USERPROFILE ".tori-keys\tori-updater.key"
        $pwdPath = Join-Path $env:USERPROFILE ".tori-keys\tori-updater.key.pwd"
        if (-not ((Test-Path -LiteralPath $keyPath) -and (Test-Path -LiteralPath $pwdPath))) {
            throw "SIGNING_KEY_MISSING: -SignUpdater requested, but ~/.tori-keys/tori-updater.key(.pwd) not found."
        }
        $env:TAURI_SIGNING_PRIVATE_KEY = (Get-Content -Raw $keyPath).Trim()
        $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = (Get-Content -Raw $pwdPath).Trim()
    } else {
        $signArgs += "--no-sign"
    }

    Assert-LiveDiskHeadroom -PhaseLabel "PreTauriBuild" -MinC $MinimumCReserveGiB -MinF $MinimumFReserveGiB
    Write-Host "Running cargo tauri build --bundles nsis with static MSVC CRT and isolated resource override..."
    cargo tauri build --bundles nsis @signArgs --config $overridePath -- --locked --offline
    if ($LASTEXITCODE -ne 0) { throw "cargo tauri build failed with exit code $LASTEXITCODE" }
    Assert-LiveDiskHeadroom -PhaseLabel "PostTauriBuild" -MinC $MinimumCReserveGiB -MinF $MinimumFReserveGiB

    $desktopMeta = Assert-Pe64ValidBinary -FilePath (Join-Path $releaseBinDir "tori-download-manager.exe")
} finally {
    [Environment]::SetEnvironmentVariable("CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS", $prevX64MsvcRustflags, "Process")
}
$nsisSetup = Get-ChildItem (Join-Path $releaseBinDir "bundle\nsis") -Filter "*-setup.exe" |
    Sort-Object LastWriteTime -Descending |
    Select-Object -First 1
if (-not $nsisSetup) { throw "Could not locate generated NSIS setup executable" }

if ($shouldSign -and $hasCertCreds) {
    Invoke-AuthenticodeSign -ToolPath $resolvedSignTool -TargetFile $nsisSetup.FullName -Thumbprint $CertThumbprint -PfxPath $CertPfxPath -PfxPassword $pfxPassword -TsaUrl $TimestampUrl
    if ($SignUpdater.IsPresent) {
        $keyPath = Join-Path $env:USERPROFILE ".tori-keys\tori-updater.key"
        $sigFile = "$($nsisSetup.FullName).sig"
        if (Test-Path -LiteralPath $sigFile) { Remove-Item $sigFile -Force }
        & cargo tauri signer sign -f $keyPath -p $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD $nsisSetup.FullName
        if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $sigFile)) {
            throw "Failed regenerating Tauri Ed25519 .sig after Authenticode signing!"
        }
    }
}

$installerMeta = Assert-Pe64ValidBinary -FilePath $nsisSetup.FullName -AllowNsisX86Stub

# Inspect actual generated installer.nsi produced by Tauri bundler
$generatedNsiFiles = Get-ChildItem -Path (Join-Path $releaseBinDir "nsis") -Recurse -Filter "*.nsi" -ErrorAction SilentlyContinue
if (-not $generatedNsiFiles) {
    throw "NSIS_EVIDENCE_MISSING: Expected generated .nsi script under $releaseBinDir\nsis"
}
foreach ($gn in $generatedNsiFiles) {
    $rawNsi = Get-Content -LiteralPath $gn.FullName -Raw
    foreach ($forbiddenToken in @("CheckIfAppIsRunning", "KillProcessCurrentUser", "FindProcessCurrentUser", "KillProcess", "FindProcess", "taskkill")) {
        if ($rawNsi -match [regex]::Escape($forbiddenToken)) {
            throw "QUARANTINED_UNSAFE_NSIS_CANDIDATE: Generated script $($gn.FullName) contains unsafe token '$forbiddenToken'."
        }
    }
    if ($EvidenceDir) {
        Copy-Item -LiteralPath $gn.FullName -Destination (Join-Path $EvidenceDir "generated-$($gn.Name)") -Force
    }
}

$snapAfter = Get-CanonicalTreeDigest -RootDir $WorktreeRoot
if ($snapAfter.digest -ne $snapBefore.digest) {
    throw "SOURCE_MUTATION_BLOCK: Source snapshot mutated during build (before=$($snapBefore.digest), after=$($snapAfter.digest))."
}

$resolvedCommit = if (Test-Path -LiteralPath (Join-Path $WorktreeRoot ".git")) {
    ((git -C $WorktreeRoot rev-parse HEAD) | Out-String).Trim()
} else {
    $BaselineCommit
}
$tauriConf = Get-Content -LiteralPath (Join-Path $WorktreeRoot "src-tauri\tauri.conf.json") -Raw | ConvertFrom-Json
$provenance = [ordered]@{
    generated_utc               = (Get-Date).ToUniversalTime().ToString("o")
    profile                     = "release"
    version                     = $tauriConf.version
    source_root                 = $WorktreeRoot
    source_provenance_method    = $(if ($SourceProvenanceMethod) { $SourceProvenanceMethod } else { "canonical-snapshot" })
    baseline_commit             = $resolvedCommit
    source_snapshot_digest_before = $snapBefore.digest
    source_snapshot_digest_after  = $snapAfter.digest
    source_files_count          = $snapBefore.file_count
    cargo_lock_sha256           = (Get-FileHash -LiteralPath $cargoLockPath -Algorithm SHA256).Hash.ToLowerInvariant()
    ui_package_lock_sha256      = (Get-FileHash -LiteralPath $pkgLockPath -Algorithm SHA256).Hash.ToLowerInvariant()
    ui_dist_sha256              = $uiDistDigest
    cargo_incremental           = $env:CARGO_INCREMENTAL
    windows_x64_crt_linkage     = "static (+crt-static)"
    signing_performed           = ($SignUpdater.IsPresent -or ($shouldSign -and $hasCertCreds))
    updater_metadata_generated  = $false
    desktop_sha256              = $desktopMeta.sha256
    desktop_size                = $desktopMeta.size
    desktop_import_dlls         = $desktopMeta.import_dlls
    native_host_sha256          = $hostMeta.sha256
    native_host_size            = $hostMeta.size
    native_host_import_dlls     = $hostMeta.import_dlls
    cli_sha256                  = $cliMeta.sha256
    cli_size                    = $cliMeta.size
    cli_import_dlls             = $cliMeta.import_dlls
    guard_sha256                = $guardMeta.sha256
    guard_size                  = $guardMeta.size
    guard_import_dlls           = $guardMeta.import_dlls
    nsis_installer_name         = $nsisSetup.Name
    nsis_installer_sha256       = $installerMeta.sha256
    nsis_installer_size         = $installerMeta.size
}
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
$provJson = $provenance | ConvertTo-Json -Depth 5
[System.IO.File]::WriteAllText((Join-Path $releaseBinDir "build-provenance.json"), $provJson, $utf8NoBom)

if ($EvidenceDir) {
    Copy-Item -LiteralPath $overridePath -Destination (Join-Path $EvidenceDir "tori-release-override.tauri.conf.json") -Force
    [System.IO.File]::WriteAllText((Join-Path $EvidenceDir "build-provenance.json"), $provJson, $utf8NoBom)
}
if ($ArtifactsDir) {
    $artBin = Join-Path $ArtifactsDir "bin"
    $artNsis = Join-Path $ArtifactsDir "bundle\nsis"
    New-Item -ItemType Directory -Force -Path $artBin, $artNsis | Out-Null
    Copy-Item -LiteralPath $desktopMeta.path -Destination (Join-Path $ArtifactsDir "tori-download-manager.exe") -Force
    Copy-Item -LiteralPath $hostMeta.path -Destination (Join-Path $artBin "tdm-native-host.exe") -Force
    Copy-Item -LiteralPath $cliMeta.path -Destination (Join-Path $artBin "tdm-cli.exe") -Force
    Copy-Item -LiteralPath $guardMeta.path -Destination (Join-Path $artBin "tdm-process-guard.exe") -Force
    Copy-Item -LiteralPath (Join-Path $ToolsBinDir "ffmpeg.exe") -Destination (Join-Path $artBin "ffmpeg.exe") -Force
    Copy-Item -LiteralPath (Join-Path $ToolsBinDir "ffprobe.exe") -Destination (Join-Path $artBin "ffprobe.exe") -Force
    Copy-Item -LiteralPath (Join-Path $ToolsBinDir "yt-dlp.exe") -Destination (Join-Path $artBin "yt-dlp.exe") -Force
    Copy-Item -LiteralPath (Join-Path $WorktreeRoot "resources\LICENSE-THIRD-PARTY.txt") -Destination (Join-Path $ArtifactsDir "LICENSE-THIRD-PARTY.txt") -Force
    Copy-Item -LiteralPath $nsisSetup.FullName -Destination (Join-Path $artNsis $nsisSetup.Name) -Force
    [System.IO.File]::WriteAllText((Join-Path $ArtifactsDir "build-provenance.json"), $provJson, $utf8NoBom)
}
