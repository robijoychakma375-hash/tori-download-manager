# GATE 38.3 — FORMAT SELECTION PERFORMANCE BENCHMARKS

- **Suite:** `crates/tdm-core/tests/gate38_3_format_bench_tests.rs` (`gate38_3_phase15_all_12_benchmarks`)
- **Command:** `cargo test -p tdm-core --release --test gate38_3_format_bench_tests -- --nocapture`
- **Build Profile:** `--release` (`opt-level = 3`, incremental reuse in `F:\TORI\targets\gate38_2`)
- **Environment:** Local Windows x86_64 host · Synthetic deterministic local fixtures only (zero public YouTube network traffic)

---

## 1. All 12 Required Phase 15 Benchmarks (Release Profile)

| # | Workload | Fixture Size | Runs | Median | p95 | Max |
| :-: | :--- | :--- | :-: | ---: | ---: | ---: |
| **1** | Normalization of 10 formats | `10` raw formats | `200` | **`14.80 µs`** | `17.60 µs` | `46.60 µs` |
| **2** | Normalization of 150 formats | `150` raw formats | `100` | **`395.30 µs`** | `634.80 µs` | `1,295.30 µs` |
| **3** | Normalization of 1,000 formats | `1,000` raw formats | `40` | **`3,051.40 µs`** (`3.05 ms`) | `4,441.00 µs` | `5,173.60 µs` |
| **4** | Best Quality selection latency | `150`-format catalog | `200` | **`6.00 µs`** | `7.10 µs` | `31.70 µs` |
| **5** | Audio-only selection latency | `150`-format catalog | `200` | **`5.00 µs`** | `5.10 µs` | `31.30 µs` |
| **6** | Stream pairing latency | `150`-format catalog | `100` | **`8.20 µs`** | `9.00 µs` | `67.00 µs` |
| **7** | Output container compatibility lookup | Video + Audio pair -> MKV | `500` | **`1.40 µs`** | `1.50 µs` | `24.90 µs` |
| **8** | `TaskPlan` creation latency | `150`-format catalog (incl. Windows path/reparse validation) | `100` | **`420.40 µs`** | `812.30 µs` | `1,657.80 µs` |
| **9** | Deterministic catalog sorting | `1,000` reversed entries | `50` | **`1,097.60 µs`** (`1.10 ms`) | `2,169.10 µs` | `2,653.60 µs` |
| **10** | Memory footprint for large catalogs | `1,000` entries & `3,000` capped at `2,048` | `1` | `entry_size = 584 B` · `1,000` JSON `640 KiB` · `1,000` est RAM **`1,211 KiB`** · `2,048` cap est RAM **`2,460 KiB`** (`2.40 MiB`) | — | — |
| **11** | Selection under multiple audio languages | `16` languages across `1,000` formats | `100` | **`144.00 µs`** | `256.70 µs` | `756.60 µs` |
| **12** | Invalid format rejection cost | `150` malicious/index IDs (`--inject-*`, `idx:*`) | `100` | **`20.40 µs`** | `21.00 µs` | `29.40 µs` |

---

## 2. Controlled Comparison Against Gate 38.2 Baseline & Verified Optimizations

- **Comparison vs Gate 38.2 150-Format Reference (`278.0 µs`):**
  - Gate 38.2 measured raw `normalize_ytdlp_single_json` mapping (`278.0 µs` median) without composite-key deduplication, codec-family parsing, tool-capability availability checks, or deterministic total-order catalog sorting.
  - Gate 38.3's full `NormalizedFormatCatalog::build` performs all of those additional validation, deduplication, availability, and deterministic sorting steps in **`395.30 µs` (`0.395 ms`)** median (`+117.3 µs` for the strictly richer workload — well under `1 ms` and completely imperceptible in desktop UI interaction budgets).
- **Measured Optimizations Applied During Gate 38.3:**
  1. **Fast-Path Benign Token Sanitization (`v2/catalog.rs`):** Avoided running full credential-URL redaction regex scans on benign short tokens (`"youtube"`, `"stereo"`), lowering 150-format normalization from `763.10 µs` -> `395.30 µs` (`-48.2%`).
  2. **Pre-Allocation Audio Partner Ranking (`v2/selection.rs`):** Ranked eligible audio partners by lightweight compatibility + `compare_audio_candidates` BEFORE building full `OutputDecision` / FFmpeg argument templates, lowering 150-format stream pairing from `204.50 µs` -> **`8.20 µs`** (**`24.9×` faster**).
  3. **Boxed Outcome Variant (`v2/selection.rs`):** Boxed `CatalogFormatEntry` inside `VideoSelectionOutcome::Selected` and `AudioSelectionOutcome::Selected`, reducing enum stack footprint from `688 B` to `80 B` and eliminating Clippy `large_enum_variant`.
- **Unmeasured Items (Honest Disclosure):** Live public network extraction latency and real FFmpeg subprocess runtime throughput are intentionally outside Gate 38.3's deterministic local planning benchmark scope (deferred to Gate 38.6).
