$exe = "F:\TORI\targets\gate38_2\debug\tori-download-manager.exe"
if (Test-Path $exe) {
    $item = Get-Item $exe
    Write-Output "Built EXE: $($item.FullName)"
    Write-Output "Size: $($item.Length) bytes"
    Write-Output "LastWriteTime: $($item.LastWriteTime)"
} else {
    Write-Error "Binary not found at $exe"
}
