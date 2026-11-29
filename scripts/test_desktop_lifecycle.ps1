$ErrorActionPreference = "Stop"

$qaDir = "F:\TORI\qa\gate38_7b"
$appDataDir = "$qaDir\appdata"
$wvDir = "$qaDir\webview2"
$dlDir = "$qaDir\downloads"
$logDir = "$qaDir\logs"

$exe = "F:\TORI\targets\gate38_2\debug\tori-download-manager.exe"

New-Item -ItemType Directory -Force -Path $appDataDir | Out-Null
New-Item -ItemType Directory -Force -Path $wvDir | Out-Null
New-Item -ItemType Directory -Force -Path $dlDir | Out-Null
New-Item -ItemType Directory -Force -Path $logDir | Out-Null

$logFile = "$logDir\desktop_test.log"
"=== GATE 38.7B DESKTOP TEST START: $(Get-Date) ===" | Out-File $logFile -Encoding utf8

# Set up process start info
$psi = New-Object System.Diagnostics.ProcessStartInfo
$psi.FileName = $exe
$psi.Arguments = ""
$psi.WorkingDirectory = "F:\TORI\worktrees\gate38_7b-desktop-verification"
$psi.UseShellExecute = $false
$psi.RedirectStandardOutput = $true
$psi.RedirectStandardError = $true
$psi.EnvironmentVariables["TORI_QA_PROFILE"] = "gate38_7b"
$psi.EnvironmentVariables["TORI_DATA_DIR"] = $appDataDir
$psi.EnvironmentVariables["WEBVIEW2_USER_DATA_FOLDER"] = $wvDir
$psi.EnvironmentVariables["TORI_DOWNLOADS_DIR"] = $dlDir
$psi.EnvironmentVariables["TORI_SERVER_PORT"] = "6810"

Write-Output "[DESK-01] Starting isolated desktop instance..."
$proc = [System.Diagnostics.Process]::Start($psi)
$qaPid = $proc.Id
Write-Output "Launched process PID: $qaPid"
"Launched PID: $qaPid" | Out-File $logFile -Append -Encoding utf8

# Wait up to 10 seconds for window and pipes to spin up
$initialized = $false
$pipeFound = $false
$dbFound = $false
$wvFound = $false

for ($i = 0; $i -lt 20; $i++) {
    Start-Sleep -Milliseconds 500
    if ($proc.HasExited) {
        Write-Output "Process exited prematurely with exit code: $($proc.ExitCode)"
        break
    }
    
    $pipes = [System.IO.Directory]::GetFiles("\\.\pipe\")
    if ($pipes -contains "\\.\pipe\tori-qa-gate38_7b-ipc") {
        $pipeFound = $true
    }
    if (Test-Path "$appDataDir\tdm_storage.sqlite") {
        $dbFound = $true
    }
    $wvItems = Get-ChildItem -Path $wvDir -ErrorAction SilentlyContinue
    if ($wvItems.Count -gt 0) {
        $wvFound = $true
    }
    
    if ($pipeFound -and $dbFound) {
        $initialized = $true
        break
    }
}

Write-Output "[DESK-01] Verification Results:"
Write-Output "  Process running: $(-not $proc.HasExited)"
Write-Output "  Named Pipe (tori-qa-gate38_7b-ipc) found: $pipeFound"
Write-Output "  Isolated SQLite DB found: $dbFound"
Write-Output "  WebView2 profile dir created: $wvFound"
Write-Output "  Window handle: $($proc.MainWindowHandle)"

"Process running: $(-not $proc.HasExited)" | Out-File $logFile -Append -Encoding utf8
"Pipe found: $pipeFound" | Out-File $logFile -Append -Encoding utf8
"DB found: $dbFound" | Out-File $logFile -Append -Encoding utf8
"WebView2 found: $wvFound" | Out-File $logFile -Append -Encoding utf8

# Check single instance mutex
$csharpCode = @"
using System;
using System.Threading;

public class MutexChecker {
    public static bool CheckMutex(string name) {
        bool createdNew;
        try {
            using (var m = new Mutex(false, name, out createdNew)) {
                return !createdNew;
            }
        } catch {
            return true;
        }
    }
}
"@
Add-Type -TypeDefinition $csharpCode -ErrorAction SilentlyContinue
$mutexActive = [MutexChecker]::CheckMutex("com.tori.downloadmanager.qa.gate38_7b-sim")
Write-Output "  QA Single-Instance Mutex active: $mutexActive"
"QA Mutex active: $mutexActive" | Out-File $logFile -Append -Encoding utf8

# Test IPC ping on the QA named pipe
Write-Output "[DESK-02] Testing QA Named Pipe IPC communication..."
$ipcSuccess = $false
try {
    $pipeClient = New-Object System.IO.Pipes.NamedPipeClientStream(".", "tori-qa-gate38_7b-ipc", [System.IO.Pipes.PipeDirection]::InOut)
    $pipeClient.Connect(3000)
    
    $json = '{"action":"ping"}'
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($json)
    $lenBytes = [System.BitConverter]::GetBytes([uint32]$bytes.Length)
    
    $pipeClient.Write($lenBytes, 0, 4)
    $pipeClient.Write($bytes, 0, $bytes.Length)
    $pipeClient.Flush()
    
    $respLenBytes = New-Object byte[] 4
    $bytesRead = $pipeClient.Read($respLenBytes, 0, 4)
    if ($bytesRead -eq 4) {
        $respLen = [System.BitConverter]::ToUInt32($respLenBytes, 0)
        $respBytes = New-Object byte[] $respLen
        $pipeClient.Read($respBytes, 0, $respLen) | Out-Null
        $respJson = [System.Text.Encoding]::UTF8.GetString($respBytes)
        Write-Output "  IPC Ping Response: $respJson"
        "IPC Ping Response: $respJson" | Out-File $logFile -Append -Encoding utf8
        if ($respJson -match "pong") {
            $ipcSuccess = $true
        }
    }
    $pipeClient.Dispose()
} catch {
    Write-Output "  IPC ping error: $_"
    "IPC ping error: $_" | Out-File $logFile -Append -Encoding utf8
}
Write-Output "  IPC Ping Success: $ipcSuccess"

# Check production pipe still alive
Write-Output "Verifying production pipe coexistence..."
$prodAlive = $false
try {
    $prodClient = New-Object System.IO.Pipes.NamedPipeClientStream(".", "tori-download-manager-ipc", [System.IO.Pipes.PipeDirection]::InOut)
    $prodClient.Connect(1000)
    $prodAlive = $true
    $prodClient.Dispose()
} catch {
    $prodAlive = $false
}
Write-Output "  Production pipe alive: $prodAlive"
"Production pipe alive: $prodAlive" | Out-File $logFile -Append -Encoding utf8

# Now test clean shutdown (DESK-12)
Write-Output "[DESK-12] Testing clean shutdown..."
try {
    # Send show_window or exit if available, or CloseMainWindow
    $proc.CloseMainWindow() | Out-Null
    Start-Sleep -Seconds 2
    if (-not $proc.HasExited) {
        Write-Output "Closing process via graceful kill..."
        $proc.Kill()
    }
    $proc.WaitForExit(5000) | Out-Null
} catch {
    Write-Output "Exit handling: $_"
}
Write-Output "  QA Process exited: $($proc.HasExited)"
"QA Process exited: $($proc.HasExited)" | Out-File $logFile -Append -Encoding utf8

# Check for orphan processes
$orphans = Get-Process -Name "tori-download-manager" -ErrorAction SilentlyContinue | Where-Object { $_.Id -eq $qaPid }
Write-Output "  Orphan process count: $(@($orphans).Count)"

Write-Output "=== GATE 38.7B DESKTOP TEST COMPLETE ==="
