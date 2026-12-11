$ErrorActionPreference = "Stop"
$wt = "F:\TORI\worktrees\gate38_7a-integration-closure"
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

Write-Output "Verifying ffmpeg/ffprobe:"
Write-Output ("ffmpeg exists: " + (Test-Path (Join-Path $resBin "ffmpeg.exe")))
Write-Output ("ffprobe exists: " + (Test-Path (Join-Path $resBin "ffprobe.exe")))
