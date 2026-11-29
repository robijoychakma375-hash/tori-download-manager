$pipes = [System.IO.Directory]::GetFiles("\\.\pipe\")
$toriPipes = $pipes | Where-Object { $_ -match "tori" }
Write-Output "Matching pipes:"
$toriPipes | ForEach-Object { Write-Output "  $_" }

# Try opening client to tori-download-manager-ipc
try {
    $pipeClient = New-Object System.IO.Pipes.NamedPipeClientStream(".", "tori-download-manager-ipc", [System.IO.Pipes.PipeDirection]::InOut)
    $pipeClient.Connect(1000)
    Write-Output "Successfully connected to tori-download-manager-ipc!"
    $pipeClient.Dispose()
} catch {
    Write-Output "Failed to connect to tori-download-manager-ipc: $_"
}
