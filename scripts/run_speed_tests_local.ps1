$env:CARGO_TARGET_DIR = "F:\TORI\targets\gate38_2"
Set-Location "F:\TORI\worktrees\gate38_7b-desktop-verification"
cargo test -p tdm-core --test speed_audit_tests test_audit_http_multi_connection_benchmarks -- --nocapture
cargo test -p tdm-core --test speed_audit_tests test_audit_speed_calculation_resumed_bytes_excluded -- --nocapture
