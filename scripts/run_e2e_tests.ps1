$ErrorActionPreference = "Stop"
$env:CARGO_TARGET_DIR = "F:\TORI\targets\gate38_2"
Set-Location "F:\TORI\worktrees\gate38_7a-integration-closure\crates\tdm-core"
cargo test --test gate38_7a_e2e_runtime_tests -- --nocapture
