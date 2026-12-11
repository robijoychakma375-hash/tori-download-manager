$ErrorActionPreference = "Stop"
$env:CARGO_TARGET_DIR = "F:\TORI\targets\gate38_2"
Set-Location "F:\TORI\worktrees\gate38_7b-desktop-verification\src-tauri"
cargo check
