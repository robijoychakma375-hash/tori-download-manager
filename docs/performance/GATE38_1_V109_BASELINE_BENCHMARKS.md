# TORI Download Manager — Gate 38.1 `v1.0.9` Reproducible Performance Baseline
## Empirical Release-Profile Measurements (`PERF-01` .. `PERF-09`) · Honest `PERF-10` Boundary

- **Gate:** Gate 38.1 — Phase 11 Reproducible Performance Baseline
- **Baseline Commit:** `af11fe28dff52aa2028231975da4a4c28e49dd44` (`v1.0.9` engine + Gate 38.1 foundation types)
- **Hardware:** `AMD Ryzen 5 5500` (12 logical CPUs), `15.9 GB` RAM
- **OS / Windows Build:** `Microsoft Windows 11 Pro 10.0.26300 Build 26300`
- **Rust Toolchain:** `rustc 1.98.0 (88d9e12ae 2026-08-18)` · `cargo 1.98.0 (797e8a9bc 2026-08-05)`
- **Build Profile:** `--release` (`optimized`, isolated `CARGO_TARGET_DIR=F:\TORI\targets\gate38_1`)
- **Harness Command:** `cargo test --release -p tdm-core --test gate38_1_perf_baseline_tests -- --ignored --nocapture`
- **Isolation:** 100% ephemeral `TempDir` + local loopback `127.0.0.1:0` HTTP Range server — zero external websites, zero production DB/files, zero `D:\` usage.

---

## 1. Measured `v1.0.9` Baseline Results

| ID | Benchmark | Fixture / Workload | Runs | Median | Range / Variability | Throughput / Rate | Memory / Disk Behavior |
| :--- | :--- | :--- | :---: | :---: | :---: | :---: | :--- |
| **PERF-01** | Single-connection HTTP download | `100 MiB` (`104,857,600 B`) local HTTP | 3 | **`448.6 ms`** | `[241.0 .. 511.6] ms` | **`222.9 MiB/s`** | `io_write = 105,026,520 B` (`1.0016×`), `RSS = 113.7 MiB`, `Peak WS = 115.0 MiB` |
| **PERF-02** | Four-chunk HTTP download | `100 MiB` local HTTP `206` Range (4 conns) | 3 | **`671.2 ms`** | `[353.2 .. 681.5] ms` | **`149.0 MiB/s`** | `io_write = 105,063,600 B` (`1.0020×`), `RSS = 115.1 MiB`, `Peak WS = 120.6 MiB` |
| **PERF-03** | Eight-chunk HTTP download | `100 MiB` local HTTP `206` Range (8 conns) | 3 | **`694.1 ms`** | `[566.6 .. 739.3] ms` | **`144.1 MiB/s`** | `io_write = 105,055,360 B` (`1.0019×`), `RSS = 116.3 MiB`, `Peak WS = 121.7 MiB` |
| **PERF-04** | Metadata parsing & pairing | `150` synthetic video/audio formats | 50 | **`321.4 µs`** | `[287.1 .. 602.4] µs` | `~3,111 parses/s` | Pure in-memory CPU (`0` disk/network I/O) |
| **PERF-05** | V2 14-stage state transition validation | `10,000 × 9` (`90,000` validated edges) | 1 batch | **`5.74 ms`** | — | **`63.74 ns/transition`** | Zero heap bottleneck; negligible runtime overhead |
| **PERF-06** | SQLite WAL persistence (isolated DB) | `100` inserts + `100` byte updates + `list_jobs(100)` | 1 batch | **`8.25 ms` / `4.09 ms` / `0.33 ms`** | — | `0.08 ms/insert`, `0.04 ms/update`, `0.33 ms` list | WAL mode + `synchronous=NORMAL` |
| **PERF-07** | Concurrent downloads workload | `4 × 25 MiB` (`100 MiB` aggregate, 4 conns each) | 1 batch | **`766.6 ms`** | — | **`130.4 MiB/s` agg** | `io_write = 105,331,400 B` (`1.0045×`), `RSS = 142.3 MiB`, `Peak WS = 149.3 MiB` |
| **PERF-08** | Core engine cold initialization | DB open + `reconcile_on_startup(100)` + `DownloadManager::new` | 5 | **`3.05 ms`** | `[2.90 .. 4.25] ms` | — | Core Rust layer only *(full WebView2 GUI cold launch: `NOT_TESTED` in Gate 38.1)* |
| **PERF-09** | Progress EventBus burst & V2 guard | `1,000` events into `cap=256` `EventBus`; `10,000` `ProgressStreamGuard` checks | 1 batch | **`83.2 µs`** emit / **`1.39 ms`** guard | — | **`139 ns/event`** (`ProgressStreamGuard`) | **Reproduced `lagged_skipped = 744`** on `v1.0.9` `EventBus` (exact trigger of `lib.rs:253,363` UI lag-death!) |
| **PERF-10** | UI responsiveness (WebView2 INP / Add Download V2) | — | — | **`NOT_TESTED`** | — | — | Intentionally deferred to Gate 38.4 / 38.9 (requires owner-approved Vitest / Playwright UI tooling; zero numbers invented!) |

---

## 2. Key Empirical Bottlenecks Identified for Later Gates

1. **Multi-Chunk Localhost Contention (`PERF-01` `222.9 MiB/s` > `PERF-02` `149.0 MiB/s` > `PERF-03` `144.1 MiB/s`):** Confirms Gate 38.0's root-cause analysis — synchronous per-chunk `writer.write_at` and SQLite checkpoint lock contention on Tokio worker threads reduce multi-chunk localhost efficiency. **Target fix: Gate 38.5 (`spawn_blocking` I/O offload + batched chunk checkpoints).**
2. **Low Disk Write Amplification Already Healthy (`1.0016× – 1.0045×`):** Existing `v1.0.9` NTFS sparse `PartFileWriter` exhibits near-optimal `1.00×` disk write ratio and should be preserved verbatim.
3. **Confirmed `v1.0.9` EventBus Lag Vulnerability (`PERF-09`: `744` skipped events in a 1,000-event burst):** Proves empirically why Gate 38.7's lag-safe `RecvError::Lagged` resync loop and `ProgressAggregator` throttling are critical.
4. **Future `PERF-10` Benchmark Design (Gate 38.4 / 38.9):** Launch an isolated sandbox build with Playwright/WebView2 instrumentation against a 500-row synthetic cloned DB, measuring median & p95 INP on URL paste, Video/Audio tab switch, discovery cancellation, and 4-concurrent-job table scrolling (30 interactions per metric).
