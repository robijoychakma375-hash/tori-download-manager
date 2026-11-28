# GATE 38.2 — MEDIA DISCOVERY PERFORMANCE & RESOURCE BENCHMARK REPORT

Executed under `--release` optimization (`cargo test --release -p tdm-core --test gate38_2_discovery_bench_tests -- --nocapture`) in isolated target `F:\TORI\targets\gate38_2` using strictly deterministic local fixtures and loopback servers (no live internet benchmarking).

---

## 1. Phase 17 Measured Discovery Benchmarks (All 12 Required Metrics)

| # | Metric | Fixture / Workload | Measured Result (`--release`) | Assessment |
|---:|---|---|---|---|
| 1 | **Local URL classification latency** | 2,000 iterations across YouTube Watch/Short/Mix/Ambiguous, HLS, Direct HTTPS | **`4.30 µs` median / `8.00 µs` p95** | >200× faster than `< 1 ms` interactive budget |
| 2 | **Metadata extraction & normalization latency** | 150-format YouTube JSON fixture (`normalize_ytdlp_single_json`, 100 iters) | **`278.0 µs` median / `456.0 µs` p95** | Compares favorably to Gate 38.1 `321.4 µs` reference |
| 3 | **HLS manifest parse latency** | 500-segment VOD media playlist + per-URI SSRF checks on all 500 URIs (100 iters) | **`805.0 µs` median / `1,568.0 µs` p95** | Sub-millisecond median for 500 segments |
| 4 | **DASH MPD parse latency** | 16 representations (12 video `SegmentTemplate` + 4 audio `SegmentList`, 100 iters) | **`59.0 µs` median / `70.0 µs` p95** | Sub-0.1 ms XML + XXE + SSRF inspection |
| 5 | **Cache v3 hit latency** | On-disk TempDir SQLite WAL via `AsyncDatabase` `spawn_blocking` (50 iters) | **`347.0 µs` median** | Sub-millisecond async SQLite lookup |
| 6 | **Cache v3 miss latency** | On-disk TempDir SQLite WAL via `AsyncDatabase` (50 iters) | **`38.0 µs` median** | Near-zero miss overhead |
| 7 | **Concurrent duplicate discovery coalescing** | 16 concurrent callers against 40 ms mock extractor | **`53.89 ms` wall time · `1` backend call** | 16× extraction deduplication with zero duplicate subprocess spawns |
| 8 | **Cancellation latency** | Real spawned Windows `PING.EXE` cancelled mid-flight + OS reap | **`1.80 ms`** | Instantaneous subprocess termination & reaping |
| 9 | **Timeout cleanup overhead** | Real spawned Windows `PING.EXE` timed out at `120 ms` + kill/reap overhead | **`5.26 ms` overhead** | Deterministic bounded cleanup with 0 surviving child PIDs |
| 10 | **Peak memory on bounded response** | Exact `65,536 B` cap (`read_bounded_response`) + 16 MiB chunked abort (`BND-09`) | **`65,536 B` exact peak** (16 MiB aborted `< 4 MiB` on wire, buffer immediately freed) | Strictly bounded O(limit) memory |
| 11 | **Cache database storage growth** | 520 sequential inserts capped at `MAX_CACHE_ENTRIES = 500` | **`500` rows held · `262,144 B` DB (`256 KiB`) · `4,136,512 B` uncheckpointed WAL** | Strict LRU ceiling enforced (`~524 B/row` main DB) |
| 12 | **Source-classification accuracy** | 25-URL deterministic corpus (YouTube Watch/Short/Live/Playlist/Mix/Ambiguous, HLS, DASH, Direct, Vimeo/X/TikTok, SSRF/schemes/creds) | **`25 / 25` (`100.0%`)** | Zero misclassifications |

---

## 2. Reference Comparison Against Gate 38.1 Baseline

| Reference Measurement | Gate 38.1 Value | Gate 38.2 Value | Notes |
|---|---:|---:|---|
| 150-format metadata normalization median | `321.4 µs` (legacy parse+pair) | `278.0 µs` (V2 `normalize_ytdlp_single_json`) | Measured in `--release`; full format ranking deferred to Gate 38.3 |
| EventBus 1,000-event burst lag | `744` skipped events | Unchanged (deferred to Gate 38.7) | Out of Gate 38.2 scope |
| Core startup median | `3.05 ms` | Unchanged (`DownloadManager::new` untouched) | `MediaDiscoveryCoordinator::new` adds only lightweight `AtomicU64` + empty maps |

---

## 3. Unmeasured Items (Explicitly Disclosed)

- **Live internet YouTube / third-party site end-to-end extraction latency:** Intentionally excluded from deterministic pass/fail benchmarks because remote network jitter, platform throttling, and bot-checks are non-reproducible (Phase 17).
- **Descendant process-tree termination latency under Windows Job Objects:** Deferred to Gate 38.6 when the Win32 Job-Object supervisor is introduced.
