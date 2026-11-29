$env:CARGO_TARGET_DIR = "F:\TORI\targets\gate38_2"
Set-Location "F:\TORI\worktrees\gate38_7b-desktop-verification"
cargo test -p tdm-core --test gate38_6_processing_bench_tests -- --nocapture
