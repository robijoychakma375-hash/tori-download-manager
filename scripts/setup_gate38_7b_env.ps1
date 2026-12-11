$ErrorActionPreference = "Stop"

$wt = "F:\TORI\worktrees\gate38_7b-desktop-verification"
$resBin = Join-Path $wt "resources\bin"
$targetBin = "F:\TORI\final tori download manager\resources\bin"
if (-not (Test-Path $resBin)) {
    New-Item -ItemType Junction -Path $resBin -Target $targetBin | Out-Null
    Write-Output "Created junction: $resBin -> $targetBin"
} else {
    Write-Output "Junction already exists: $resBin"
}

$relDir = Join-Path $wt "release"
$targetRel = "F:\TORI\final tori download manager\release"
if (-not (Test-Path $relDir)) {
    New-Item -ItemType Junction -Path $relDir -Target $targetRel | Out-Null
    Write-Output "Created junction: $relDir -> $targetRel"
} else {
    Write-Output "Junction already exists: $relDir"
}

$uiModules = Join-Path $wt "ui\node_modules"
$srcModules = "F:\TORI\worktrees\gate38_7-progress-sync-v2\ui\node_modules"
if (-not (Test-Path $uiModules)) {
    New-Item -ItemType Junction -Path $uiModules -Target $srcModules | Out-Null
    Write-Output "Created junction: $uiModules -> $srcModules"
} else {
    Write-Output "Junction already exists: $uiModules"
}

$qaDirs = @(
    "F:\TORI\qa\gate38_7b\appdata",
    "F:\TORI\qa\gate38_7b\webview2",
    "F:\TORI\qa\gate38_7b\database",
    "F:\TORI\qa\gate38_7b\downloads",
    "F:\TORI\qa\gate38_7b\logs"
)

foreach ($dir in $qaDirs) {
    if (-not (Test-Path $dir)) {
        New-Item -ItemType Directory -Path $dir -Force | Out-Null
        Write-Output "Created QA directory: $dir"
    } else {
        Write-Output "QA directory already exists: $dir"
    }
}

Write-Output "Verifying binaries in resources\bin:"
Write-Output ("ffmpeg exists: " + (Test-Path (Join-Path $resBin "ffmpeg.exe")))
Write-Output ("ffprobe exists: " + (Test-Path (Join-Path $resBin "ffprobe.exe")))
Write-Output ("vitest exists: " + (Test-Path (Join-Path $uiModules ".bin\vitest.cmd")))
