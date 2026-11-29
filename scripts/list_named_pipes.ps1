$ErrorActionPreference = "Continue"

$pipes = [System.IO.Directory]::GetFiles("\\.\pipe\")
$matching = @()

foreach ($p in $pipes) {
    if ($p -match "tori" -or $p -match "download" -or $p -match "single") {
        $matching += $p
    }
}

Write-Output "Matching Named Pipes:"
$matching | ForEach-Object { Write-Output "  $_" }
