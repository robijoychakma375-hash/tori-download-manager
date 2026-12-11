# GATE 38.2 — MEDIA DISCOVERY & METADATA ENGINE IMPLEMENTATION REPORT

- **Transaction ID:** `GATE38_2-20261128-MEDIA-DISCOVERY-V2`
- **Execution Mode:** Controlled, isolated source implementation and verification
- **Authorization:** Gate 38.2 isolated development, tests, disposable SQLite migrations, local benchmarks, documentation, and local-only checkpoint
- **Source Baseline Commit:** `af11fe28dff52aa2028231975da4a4c28e49dd44` (`v1.0.9`)
- **Gate 38.1 Checkpoint:** `checkpoint-gate38_1-download-system-v2-foundation` (`e305a1bc1b9d50d05f38a73dcaa08aaed3d4678d`)
- **Gate 38.2 Worktree:** `F:\TORI\worktrees\gate38_2-media-discovery-v2`
- **Gate 38.2 Branch:** `feature/gate38_2-media-discovery-v2`
- **Isolated Cargo Target:** `F:\TORI\targets\gate38_2`
- **Installed Production Desktop:** `v1.0.9` — IMMUTABLE
- **Browser Companion Baseline:** `v1.0.11` — PRESERVED
- **Public Release / Deployment:** NOT AUTHORIZED (NONE PERFORMED)

---

## 1. Executive Summary

Gate 38.2 delivers the second implementation stage of **Download System V2**: a bounded, cancellable, SSRF-hardened, cache-v3-aware Media Discovery & Metadata Engine built cleanly on top of the verified Gate 38.1 foundation (`e305a1b`) without replacing the working `v1.0.9` download engine or breaking Companion `v1.0.11` compatibility.

All 28 Gate 38.2 acceptance criteria pass with verified execution evidence:

- **`DownloadInputController`** (`crates/tdm-core/src/v2/input.rs`) validates URL syntax, blocks dangerous schemes (`javascript:`, `file:`, `data:`, `vbscript:`, etc.), CLI flag injection, embedded credentials, and SSRF-restricted targets; normalizes Unicode/percent-encoded URLs non-destructively; performs `< 5 µs` deterministic YouTube Single Video / Standard Playlist / Dynamic Mix-Radio / Ambiguous Video+Playlist classification; and provides read-only duplicate detection that never conflates intents, containers, schedules, playlists, or live captures.
- **`MediaDiscoveryCoordinator`** (`crates/tdm-core/src/v2/discovery.rs`) orchestrates the full 8-stage read-only discovery lifecycle (`INPUT_VALIDATION -> SOURCE_CLASSIFICATION -> CACHE_LOOKUP -> EXTRACTOR_SELECTION -> METADATA_EXTRACTION -> RESULT_NORMALIZATION -> CACHE_STORE -> READY`), enforces monotonic generation IDs and per-session supersession, isolates per-request cancellation (`CAN-08`), coalesces concurrent duplicate lookups, normalizes all 19 Phase 5 metadata fields + stable format IDs, and maps failures into 20 secret-redacted `DiscoveryErrorCode` variants.
- **Bounded Streaming & Direct HTTP Probing** (`crates/tdm-core/src/v2/bounded_http.rs`) eliminates all 3 unbounded `resp.text()` reads identified by Gate 38.0 (`resolver/orchestrator.rs:1011`, `resolver/pipeline.rs:408`, `resolver/pipeline.rs:517`), enforces per-category byte limits (`2 MiB` HTML, `12 MiB` JSON, `4 MiB` HLS/DASH, `64 KiB` sniff), blocks compressed gzip/deflate expansion bombs incrementally, and performs SSRF-pinned `HEAD` + bounded `GET Range: bytes=0-1023` probing without ever downloading the full payload.
- **HLS/DASH/Live Classification** (`crates/tdm-core/src/v2/streaming.rs`, plus self-closing tag fix in `crates/tdm-core/src/dash/parser.rs`) distinguishes Master vs Media VOD/Event/Live HLS playlists (variants + audio + subtitle groups), Static vs Dynamic DASH MPDs (video + audio + subtitle AdaptationSets, XXE/DOCTYPE blocking, DRM rejection), enforces nested manifest depth & per-URI SSRF rules, and classifies `LiveStatus` (`LIVE_NOW`, `UPCOMING`, `ENDED`, `VOD`, `UNKNOWN`) strictly from extractor/manifest evidence with honest `ResumeCapability`.
- **Subprocess Cancellation & Cleanup** (`crates/tdm-core/src/resolver/extractor.rs`) adds `spawn_bounded_cancellable_command`, `execute_yt_dlp_dump_cancellable`, and `execute_yt_dlp_playlist_dump_cancellable` (hard-clamping `--playlist-end <= 200`), performing explicit `child.kill().await` + `child.wait().await` reaping on cancel, timeout, or output overflow while keeping legacy `execute_yt_dlp_*` entrypoints backward compatible.
- **SQLite Metadata Cache v3** (`crates/tdm-core/src/db/{migrations,repo,actor}.rs`) adds strictly additive schema `v2 -> v3` columns (`extractor_version`, `resource_kind`, `auth_scope`, `discovery_options_hash`) + index `idx_format_cache_kind_ver`, preserving all historical records and all 13 pre-existing orphaned `download_chunks` rows across `v0 -> v1 -> v2 -> v3` on an ephemeral clone of the Gate 37.13A snapshot.
- **Additive Tauri IPC Commands** (`src-tauri/src/{state,commands,lib}.rs`) add `classify_download_input_v2`, `start_discovery_v2`, and `cancel_discovery_v2` without modifying or removing any of the 61 existing Desktop commands.

---

## 2. Exact Source Files Changed & Added

### New Implementation Modules (`4`)
1. `crates/tdm-core/src/v2/input.rs` — `DownloadInputController`, YouTube classification, read-only duplicate detection.
2. `crates/tdm-core/src/v2/streaming.rs` — `LiveStatus`, `classify_ytdlp_live_status`, `inspect_hls_manifest`, `inspect_dash_manifest`, `NormalizedMediaFormat`, `SubtitleTrackInfo`.
3. `crates/tdm-core/src/v2/bounded_http.rs` — `read_bounded_response`, `read_bounded_response_text`, gzip/deflate decompression bomb defense, `probe_direct_http_bounded`.
4. `crates/tdm-core/src/v2/discovery.rs` — `MediaDiscoveryCoordinator`, `ExtractorBackend`, `YtDlpExtractorBackend`, 20-code `DiscoveryError`, Metadata Cache v3 integration, coalescing, supersession.

### New Automated QA & Benchmark Suites (`6`)
5. `crates/tdm-core/tests/gate38_2_input_and_youtube_tests.rs` (`18` tests: `INP-01..08`, `YT-01..10`)
6. `crates/tdm-core/tests/gate38_2_streaming_and_live_tests.rs` (`10` tests: `STR-01..10`, `LIVE-01..06`)
7. `crates/tdm-core/tests/gate38_2_bounded_and_probe_tests.rs` (`8` tests: `BND-01..09`, `PRB-01..08`)
8. `crates/tdm-core/tests/gate38_2_cancellation_and_coordinator_tests.rs` (`7` tests: `CAN-01..08`, `CMP-01..08`)
9. `crates/tdm-core/tests/gate38_2_cache_v3_migration_tests.rs` (`5` tests + `1` explicit clone drill: `DB3-01..12`)
10. `crates/tdm-core/tests/gate38_2_discovery_bench_tests.rs` (`1` comprehensive benchmark test covering all 12 Phase 17 items)

### Modified Existing Modules (`15`)
- `crates/tdm-core/Cargo.toml` & `Cargo.lock` — Exposed already-locked `flate2 1.1.10` (`rust_backend`, MIT/Apache-2.0) directly to `tdm-core` for streaming bounded decompression bomb defense (`+1` dependency line in `Cargo.lock`, `0` new external crates added or downloaded).
- `crates/tdm-core/src/v2/mod.rs` — Re-exported the 4 new V2 discovery modules.
- `crates/tdm-core/src/resolver/orchestrator.rs` — Replaced unbounded HTML `resp.text()` at line 1011 with `read_bounded_response_text` (`ResponseCategory::HtmlMetadata`).
- `crates/tdm-core/src/resolver/pipeline.rs` — Replaced unbounded HLS & DASH `resp.text()` at lines 408 and 517 with `read_bounded_response_text` (`ResponseCategory::HlsManifest` & `ResponseCategory::DashManifest`).
- `crates/tdm-core/src/resolver/extractor.rs` — Added `spawn_bounded_cancellable_command`, cancellable yt-dlp single/playlist dump helpers with explicit `kill+wait` reaping and `MAX_PLAYLIST_DISCOVERY_ITEMS = 200` clamp.
- `crates/tdm-core/src/dash/parser.rs` — Fixed real parser bug discovered by `STR-04`/`STR-06` where self-closing `<AdaptationSet .../>` and `<Representation .../>` (`Event::Empty`) were not pushed to their parent element.
- `crates/tdm-core/src/db/migrations.rs` — Bumped `LATEST_SCHEMA_VERSION = 3` with strictly additive transactional `apply_migration_v3` and compatibility checks.
- `crates/tdm-core/src/db/repo.rs`, `actor.rs`, `mod.rs` — Added `CacheV3Record`, `CacheV3LookupRequest`, `CacheV3LookupResult`, `get_format_cache_v3`, `set_format_cache_v3`, and async wrappers.
- `crates/tdm-core/tests/gate38_1_migrations_and_concurrency_tests.rs` — Updated expected `LATEST_SCHEMA_VERSION` / `applied_versions` assertions from `2` (`[1, 2]`) to `LATEST_SCHEMA_VERSION` (`3`, `[1, 2, 3]`) while preserving 100% of all data-preservation, 13-orphan, rollback, snapshot, and concurrency assertions.
- `src-tauri/src/{state.rs,commands.rs,lib.rs}` — Added `discovery: Arc<MediaDiscoveryCoordinator>` on `AppState` and 3 additive versioned commands (`classify_download_input_v2`, `start_discovery_v2`, `cancel_discovery_v2`).

---

## 3. Implementation Boundaries Preserved (Phase 19)

Deferred cleanly without premature implementation:
- **Gate 38.3:** Complete format ranking/scoring engine, preferred codec resolver, video+audio pair chooser, output-container decision engine, audio extraction profiles.
- **Gate 38.4:** Redesigned Add Download dialog UI, Video/Audio tabs, Mix/Radio UI buttons, visual quality selector.
- **Gate 38.5:** Transfer engine optimizations, adaptive chunking, write-contention fixes.
- **Gate 38.6:** Full FFmpeg processing pipeline redesign & Win32 Job-Object descendant process-tree supervision.
- **Gate 38.7:** Lag-safe `ProgressAggregator` snapshot-resync UI event pipeline.
- **Gate 38.8:** Browser Companion protocol evolution beyond `v1.0.11`.

---

## 4. Verification Summary

- **New Gate 38.2 tests:** `49/49` automated + `1/1` disposable `%TEMP%` Gate 37.13A clone `v0 -> v3` drill = **`50/50` PASSED**, `0` failed.
- **Gate 38.1 regression tests:** **`45/45` PASSED**, `0` failed.
- **Existing `v1.0.9` regression tests:** **`314/314` PASSED** (`93` lib/cli/native-host + `199` non-fixture integration + `22` Phase 16 fixture-verified tests across `external_tools_updater_tests` `11/11` and `updater_cryptography_tests` `11/11`), **`0` new regressions**.
- **Rust quality checks:** `rustfmt --edition 2021 --check` PASS, `cargo clippy` **`0` warnings introduced by Gate 38.2**, `cargo check -p tori-download-manager --tests` PASS.
- **Verdict:** **`MEDIA_DISCOVERY_FULL_GO`**.
