$ErrorActionPreference = "Stop"
$env:CARGO_TARGET_DIR = "F:\TORI\targets\gate38_2"

Write-Output "=== 1. TDM-CORE UNIT TESTS ==="
Set-Location "F:\TORI\worktrees\gate38_7a-integration-closure\crates\tdm-core"
cargo test --lib -- --nocapture

Write-Output "=== 2. TDM-NATIVE-HOST TESTS ==="
Set-Location "F:\TORI\worktrees\gate38_7a-integration-closure\crates\tdm-native-host"
cargo test -- --nocapture
