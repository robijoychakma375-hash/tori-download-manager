$procs = Get-Process | Where-Object { $_.ProcessName -match "tori" }
foreach ($p in $procs) {
    Write-Output "PID: $($p.Id), Name: $($p.ProcessName), Path: $($p.Path)"
}

# Also search for tori.exe in Program Files / AppData
$paths = @(
    "C:\Program Files\tori-download-manager\tori.exe",
    "C:\Program Files\TORI\tori.exe",
    "$env:LOCALAPPDATA\Programs\tori-download-manager\tori.exe",
    "$env:LOCALAPPDATA\tori-download-manager\tori.exe",
    "F:\TORI\final tori download manager\tori.exe",
    "F:\TORI\release\tori.exe"
)
foreach ($pt in $paths) {
    if (Test-Path $pt) {
        Write-Output "Found: $pt"
    }
}
