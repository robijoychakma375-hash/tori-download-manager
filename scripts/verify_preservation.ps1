$ErrorActionPreference = "Stop"

$toriExe = "C:\Users\ritud\AppData\Local\TORI Download Manager\tori-download-manager.exe"
$nhExe = "C:\Users\ritud\AppData\Local\TORI Download Manager\bin\tdm-native-host.exe"
$dbPath = "C:\Users\ritud\AppData\Roaming\tori-download-manager\tdm_storage.sqlite"
$usbManifest = "D:\TORI-PreUpgrade-Backup\Gate37_13A\20261127_175823Z\manifests\backup-manifest.json"

$toriHash = (Get-FileHash -Algorithm SHA256 $toriExe).Hash
$nhHash = (Get-FileHash -Algorithm SHA256 $nhExe).Hash

$fs = [System.IO.File]::Open($dbPath, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
$hasher = [System.Security.Cryptography.SHA256]::Create()
$hashBytes = $hasher.ComputeHash($fs)
$fs.Close()
$dbHash = [System.BitConverter]::ToString($hashBytes).Replace("-", "")

$usbHash = if (Test-Path $usbManifest) { (Get-FileHash -Algorithm SHA256 $usbManifest).Hash } else { "NOT_ACCESSIBLE" }

$partFiles = Get-ChildItem -Path "C:\Users\ritud\Downloads" -Recurse -Filter "*.tdm-part" -File
$partCount = $partFiles.Count

$ledgerExe = "C:\Users\ritud\Downloads\Programs\ledger-live-desktop-4.23.0-win-x64 (19).exe"
$ledgerExists = Test-Path $ledgerExe
$ledgerSize = if ($ledgerExists) { (Get-Item $ledgerExe).Length } else { 0 }

[PSCustomObject]@{
    ToriExe = $toriHash
    NhExe = $nhHash
    Db = $dbHash
    UsbManifest = $usbHash
    PartCount = $partCount
    LedgerExists = $ledgerExists
    LedgerSize = $ledgerSize
} | Format-List
