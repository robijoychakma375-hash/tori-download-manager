$env:CARGO_TARGET_DIR = "F:\TORI\targets\gate38_2"
Set-Location "F:\TORI\worktrees\gate38_7b-desktop-verification"
cargo test -p tdm-core --test speed_audit_tests test_audit_managed_media_vs_ytdlp_baseline -- --nocapture
