# GATE 38.3 — FORMAT & OUTPUT DECISION ENGINE IMPLEMENTATION REPORT

- **Transaction ID:** `GATE38_3-20261128-FORMAT-SELECTION-V2`
- **Execution Mode:** Controlled, isolated source implementation and verification
- **Authorization:** Gate 38.3 source implementation, new isolated Git worktree, incremental Cargo builds, synthetic/local fixture testing, deterministic format-selection QA, documentation, and local-only checkpoint
- **Source Baseline:** Gate 38.2 checkpoint `f73272edc311f516b4220a917e1caabc41f215d3` (`checkpoint-gate38_2-media-discovery-v2`)
- **Gate 38.1 Checkpoint:** `e305a1bc1b9d50d05f38a73dcaa08aaed3d4678d` (`checkpoint-gate38_1-download-system-v2-foundation`)
- **Original Protected Repo HEAD:** `7f7ff381105477fb3c94cc77c3524879ed01b2bd` (`ci/gate37_3-clean-windows-qa-pr`)
- **Isolated Worktree:** `F:\TORI\worktrees\gate38_3-format-selection-v2`
- **New Branch:** `feature/gate38_3-format-selection-v2`
- **Reused Cargo Target:** `F:\TORI\targets\gate38_2` (incremental reuse only; `0` `cargo clean`)
- **Installed Production Desktop:** `v1.0.9` — IMMUTABLE
- **Browser Companion Baseline:** `v1.0.11` — COMPATIBILITY PRESERVED
- **Dependencies Added:** `0` (`Cargo.toml` / `Cargo.lock` untouched)
- **SQLite Migration Required:** `NO` (Schema v3 preserved; validated JSON/`TaskPlan` contracts extended)
- **Public Release / Deployment:** NOT AUTHORIZED (NONE PERFORMED)

---

## 1. Executive Summary

Gate 38.3 delivers the **Download System V2 Format & Output Decision Engine**, cleanly separating **Discovery** (Gate 38.2), **Planning** (Gate 38.3), and **Execution** (deferred to Gates 38.5–38.6) without altering installed Desktop `v1.0.9`, production SQLite, or Browser Companion `v1.0.11` contracts.

Core implemented subsystems under `crates/tdm-core/src/v2/`:

1. **`NormalizedFormatCatalog` (`v2/catalog.rs`):** Bounded (`MAX_CATALOG_FORMATS = 2,048`), deduplicated, deterministically sorted format catalog preserving exact original source `format_id`s alongside source-scoped `composite_key`s and `resource_identity`, capability-aware `FormatAvailability` (`Available`, `RequiresTool`, `Unavailable`, `Unsupported`), honest `ResourceSize` (`Exact`, `Estimated`, `Unknown`), checked overflow-safe size arithmetic, and strict codec/container/metadata validation.
2. **`OutputContainerDecisionEngine`, `ToolCapabilitiesSnapshot` & `AudioExtractionProfile` (`v2/output.rs`):** Trust-gated FFmpeg/FFprobe capability probing via `ToolUsageCoordinator` (rejecting `SystemUntrusted` binaries), validated MP4/MKV/WebM/M4A/MP3/Opus/FLAC compatibility matrix audited against the real bundled FFmpeg build (`N-126374-g089a48eb36-20260831`), stream-copy-first decisioning (`DirectCopy`, `MuxStreamCopy`, `RemuxStreamCopy`, `ExtractAudio`, `TranscodeRequired`, `Unsupported`), shell-free validated FFmpeg argument templates (`Vec<String>` with `--`), real MP3 `libmp3lame` conversion planning, explicit lossy-to-FLAC fidelity honesty warnings, and Windows-confined filename/extension/collision generation.
3. **`VideoQualitySelectionEngine`, `AudioQualitySelectionEngine` & `StreamPairingEngine` (`v2/selection.rs`):** Deterministic, input-order-independent video quality ranking (`BestQuality`, `BestCompatible`, `PreferredResolution`, `PreferredCodec`, `PreferredFps`, `SmallestAvailable`, `ExactFormat`) with zero fabricated resolutions/FPS/HDR and strict `StrictPrompt` vs `ApprovedPreset` fallback semantics; codec-aware perceptual audio ranking with BCP-47 language preference, missing-language policy, descriptive commentary avoidance, and channel preferences; and same-resource stream pairing across progressive, adaptive, HLS rendition-group, and DASH AdaptationSet streams.
4. **`DownloadTaskPlanner` & Immutable `TaskPlan` Integration (`v2/planner.rs`):** Binds validated selections into Gate 38.1's immutable `TaskPlan` (with compile-time private fields and deserialization validation), captures `StreamSelectionFingerprint` for stale-metadata detection (`StillAvailable`, `CharacteristicsChanged`, `FormatRemoved`, `PairIncompatible`), supports non-mutating `revise_safely`, enforces Playlist per-item policy planning, DynamicMixRadio non-expansion, Live non-byte-exact-resume honesty, DRM rejection, and provides a non-breaking legacy `MediaMetadata` bridge.
5. **Additive Tauri V2 Commands (`src-tauri/src/{commands,lib}.rs`):** Added `probe_tool_capabilities_v2`, `build_format_catalog_v2`, and `plan_format_selection_v2` alongside all 61 legacy commands and 3 Gate 38.2 commands.

---

## 2. Phase 0 Audit Findings & Honest Legacy Defect Status

Source inspection of `v1.0.9` verified all five Gate 38.0 format-selection defects directly in code:

| Legacy `v1.0.9` Defect | Verified Source Location | Gate 38.3 Status (Honest Engineering Boundary) |
| :--- | :--- | :--- |
| **Missing MP3 extraction arguments for `audio_mp3`** | `resolver/downloader.rs:107-108, 416` (`-f bestaudio[ext=mp3]/bestaudio/best`, hardcoded `--merge-output-format mp4/mkv/webm`, no `-x`/`libmp3lame`) | **Resolved in V2 Planning (`v2/output.rs`, `v2/planner.rs`):** Produces explicit `TranscodeRequired` plan with `-vn -c:a libmp3lame -b:a <kbps>k -f mp3` and `.mp3` extension. Legacy `download_managed_media` runtime execution preserved for `v1.0.9` stability; runtime switch deferred to **Gate 38.6**. |
| **HLS/DASH format IDs overridden to `bestvideo+bestaudio/best`** | `resolver/downloader.rs:424-425` (`hls_*`/`dash_*` override, asserted by legacy unit test `L653-660`); `resolver/pipeline.rs:434, 545` | **Resolved in V2 Catalog/Pairing/TaskPlan (`v2/catalog.rs`, `v2/selection.rs`, `v2/planner.rs`):** Preserves exact `hls_*` and `dash_rep_*` IDs verbatim with HLS `audio_group_id` and DASH audio pairing. Legacy `build_format_selector` kept backward-compatible; native transfer wiring deferred to **Gate 38.5**. |
| **Misleading `.mp4` filename for audio-only output** | `src-tauri/src/commands.rs:1517-1523` (default `media_download.mp4` / appends `.mp4`) | **Resolved in V2 Output/Planner (`v2/output.rs::build_safe_output_filename`):** Strips mismatched media extensions and enforces exact container extension (`.mp3`, `.m4a`, `.opus`, `.flac`). Legacy `create_media_download` preserved for `v1.0.9` UI; UI switchover occurs in **Gate 38.4**. |
| **Missing explicit size-accuracy representation** | `resolver/pipeline.rs:747` (sums `v_sz + a_sz` as `FilesizeType::Exact`) | **Resolved in V2 (`v2/catalog.rs::checked_combine_sizes`, `v2/output.rs`):** Combined muxed size is always `ResourceSize::Estimated` (never `Exact`), converted audio output is `Estimated` or `Unknown`, and `Exact(0)` normalizes to `Unknown`. |
| **Lack of Video/Audio selection separation** | `resolver/pipeline.rs:716-813` (pre-collapses video+audio during discovery and drops duplicate `(w, h, container)` codecs) | **Resolved in V2 (`v2/catalog.rs`, `v2/selection.rs`, `v2/planner.rs`):** Distinct `VideoQualitySelectionEngine`, `AudioQualitySelectionEngine`, `StreamPairingEngine`, and `FormatSelectionMode::{Video, AudioExtract, DirectFile}` keep video, audio, and output container choices decoupled. |

---

## 3. Exact Source Files Added & Modified

### New Production Modules (`4`)
1. `crates/tdm-core/src/v2/catalog.rs` — `NormalizedFormatCatalog`, codec/container/size normalization, capability-aware `FormatAvailability`, deterministic sorting.
2. `crates/tdm-core/src/v2/output.rs` — `ToolCapabilitiesSnapshot`, `OutputContainerDecisionEngine`, `AudioExtractionProfile`, `AudioExtractionPlan`, `MediaProcessingPlan`, Windows filename/collision validation.
3. `crates/tdm-core/src/v2/selection.rs` — `VideoQualitySelectionEngine`, `AudioQualitySelectionEngine`, `StreamPairingEngine`, `FormatSelectionPolicy`, `BestVideoPolicy`, `BestAudioPolicy`, `StreamPair`, `SelectionExplanation`.
4. `crates/tdm-core/src/v2/planner.rs` — `DownloadTaskPlanner`, `FormatSelectionRequest`, `FormatSelectionResult`, `ValidatedSelectionPlan`, `MetadataStalenessReport`, `PlaylistSelectionPlan`, legacy `MediaMetadata` bridge.

### Modified Existing Source Files (`4`)
5. `crates/tdm-core/src/v2/format.rs` — Added `"av1"`, `"vp09"`, `"mp4v"`, `"mpeg4"` recognition in `OutputContainer::is_video_codec_compatible` (backward-compatible additive refinement).
6. `crates/tdm-core/src/v2/mod.rs` — Exported all Gate 38.3 modules and public types.
7. `src-tauri/src/commands.rs` — Added `probe_tool_capabilities_v2`, `build_format_catalog_v2`, and `plan_format_selection_v2`.
8. `src-tauri/src/lib.rs` — Registered the 3 additive Gate 38.3 Tauri commands.

### New Deterministic QA & Benchmark Suites (`4`)
9. `crates/tdm-core/tests/gate38_3_catalog_and_quality_tests.rs` (`14` test functions: `FMT-01..12`, `VID-01..12`, `AUD-01..10`)
10. `crates/tdm-core/tests/gate38_3_pairing_and_container_tests.rs` (`6` test functions: `PAIR-01..12`, `OUT-01..12`, `EXT-01..10`)
11. `crates/tdm-core/tests/gate38_3_taskplan_and_security_tests.rs` (`5` test functions: `PLAN-01..10`, `SEC3-01..10`, yt-dlp JSON / DirectFile / AudioExtract / TrustedCoordinator E2E)
12. `crates/tdm-core/tests/gate38_3_format_bench_tests.rs` (`1` comprehensive benchmark test measuring all 12 Phase 15 workloads)

---

## 4. Verification & Code Review Summary (Phases 16–18)

- **Gate 38.3 QA Tests:** `26/26` Rust test functions PASSED (`0` failed) covering all `88` named Phase 13 test IDs plus 4 additional E2E/trust checks and all `12` Phase 15 release benchmarks.
- **Gate 38.1 Regression Tests:** `45/45` PASSED (`0` failed; `2` manual/live ignored tests unchanged).
- **Gate 38.2 Regression Tests:** `49/49` automated PASSED (`0` failed; `1` manual Gate 37.13A clone drill ignored as designed).
- **Historical `v1.0.9` Regression Tests:** `314/314` PASSED (`292` unit + 29 non-fixture integration suites + `22` Phase 16 SHA-256-verified temporary-fixture tests across `external_tools_updater_tests` `11/11` and `updater_cryptography_tests` `11/11`, with temporary fixture copies cleanly removed in `finally`).
- **Code Quality:** `rustfmt --edition 2021 --check` PASS, `cargo clippy` **`0` warnings in Gate 38.3 files** (`tdm-core` & `src-tauri`), `cargo check -p tori-download-manager --tests` PASS.
- **Defect Caught & Fixed During Implementation:** End-to-end `DirectFile` testing caught a real double-extension bug (`ubuntu.iso` -> `ubuntu.iso.iso`) in `build_safe_output_filename`; resolved cleanly at the root via `strip_matching_or_known_media_extension`.
- **Remaining Work for Downstream Gates:**
  - **Gate 38.4:** Wire Add New Download V2 UI tabs/dropdowns to `build_format_catalog_v2` & `plan_format_selection_v2`, surfacing `SelectionExplanation`, `ExactSelectionUnavailable`, and FLAC lossy-source notices.
  - **Gate 38.5:** Route native HTTP/HLS/DASH transfers directly from immutable `TaskPlan` stream bindings.
  - **Gate 38.6:** Implement Windows Job-Object `ProcessSupervisor` and FFmpeg/FFprobe execution pipeline consuming `MediaProcessingPlan::ffmpeg_arg_template` with live progress parsing and atomic `MoveFileExW` publication.
