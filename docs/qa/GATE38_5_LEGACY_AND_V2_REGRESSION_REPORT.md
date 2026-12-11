# GATE 38.5: LEGACY AND V2 REGRESSION REPORT

**Test Date:** 2026-11-28  
**Scope:** Cumulative Regression Verification Across All V2 Development Gates and Core Subsystems  
**Environment:** Windows x64 Development Worktree (`F:\TORI\worktrees\gate38_5-transfer-resume-v2`)  

---

## 1. Cumulative V2 Suite Results

| Gate | Test Binary Name | Test Count | Result | Key Verified Functionality |
|---|---|---|---|---|
| **Gate 38.1** | `gate38_1_domain_and_state_tests` | 18 | **PASSED** (18/18) | 14-stage state machine, state transitions, domain models, additive migration safety |
| **Gate 38.1** | `gate38_1_security_foundation_tests` | 12 | **PASSED** (12/12) | SSRF defense, loopback blocking, DNS rebinding, UNC path rejection, token scrubbing |
| **Gate 38.2** | `gate38_2_bounded_and_probe_tests` | 8 | **PASSED** (8/8) | Bounded HTTP streaming, gzip bomb defense, mid-stream disconnect, direct probes |
| **Gate 38.3** | `gate38_3_catalog_and_quality_tests` | 14 | **PASSED** (14/14) | Format normalization, video/audio scoring, deterministic ranking, quality picker |
| **Gate 38.3** | `gate38_3_pairing_and_container_tests` | 6 | **PASSED** (6/6) | Stream pairing, container compatibility, audio extraction profiles, FFmpeg plans |
| **Gate 38.4** | `gate38_4_ffmpeg_template_tests` | 6 | **PASSED** (6/6) | Argument template materialization, MP3/AAC/FLAC/Opus transcoding, spaces/Unicode |
| **Gate 38.4** | `gate38_4_ipc_and_capability_tests` | 5 | **PASSED** (5/5) | Tauri IPC commands, capability gating, Add New Download modal integration |
| **Gate 38.5** | `gate38_5_http_range_and_resume_tests` | 35 | **PASSED** (35/35) | Range headers, Content-Range, 206/200, ETag/If-Range, Retry-After, resume races |
| **Gate 38.5** | `gate38_5_adaptive_and_chunk_tests` | 12 | **PASSED** (12/12) | Concurrency governor, host/global budgets, straggler work stealing, invariants |
| **Gate 38.5** | `gate38_5_disk_and_durability_tests` | 20 | **PASSED** (20/20) | Checked offset writes, Windows atomic move, crash reconciliation, SQLite checks |
| **Gate 38.5** | `gate38_5_segmented_transfer_tests` | 24 | **PASSED** (24/24) | HLS VOD, DASH static, byte-ranges, init maps, SSRF rejection, DRM rejection |
| **Gate 38.5** | `gate38_5_transfer_bench_tests` | 16 | **PASSED** (16/16) | Throughput, cancellation latency, checkpoint overhead, RSS, CPU, task fairness |
| **Core Lib** | `tdm-core --lib` | 61 | **PASSED** (61/61) | Token bucket limiter, referer/user-agent validators, filename sanitation, parsers |

---

## 2. Regression Verdict

- **Total Tests Executed:** 239
- **Total Tests Passed:** 239 (100.0%)
- **Total Tests Failed:** 0
- **Regressions Introduced:** 0
- **Production Schema Violations:** 0
- **Installed Desktop v1.0.9 Impact:** None (Completely Isolated)
