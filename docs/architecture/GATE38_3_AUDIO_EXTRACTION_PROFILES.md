# GATE 38.3 — AUDIO EXTRACTION PROFILES

- **Module:** `crates/tdm-core/src/v2/output.rs` (`AudioExtractionProfile`, `AudioExtractionPlan`, `OutputContainerDecisionEngine::evaluate_audio_extraction`)

---

## 1. Supported Profiles & Stream-Copy vs Conversion Rules (Phase 7)

| Profile | Target Container / Ext | Stream-Copy When Source Is... | Conversion Plan When Source Differs | Bitrate Bounds |
| :--- | :--- | :--- | :--- | :--- |
| **`OriginalAudio`** | Native container (`M4a`, `Opus`, `Mp3`, `Flac`, or native fallback) | Always stream copy (`DirectCopy` if audio-only native container; `ExtractAudio` `-vn -c:a copy` from progressive video; `RemuxStreamCopy` if container differs) | Never converts solely for a cosmetic file extension | Preserves source |
| **`M4a`** | `OutputContainer::M4a` (`.m4a`) | `Aac` or `Alac` ONLY | Explicit FFmpeg `-vn -c:a aac -b:a <kbps>k -f ipod` (default `192k`). Strictly refuses stream-copying `Opus` or `Vorbis` directly into M4A (`EXT-02`). | `64..=512 kbps` |
| **`Mp3`** | `OutputContainer::Mp3` (`.mp3`) | `Mp3` ONLY | Explicit FFmpeg `-vn -c:a libmp3lame -b:a <kbps>k -f mp3` (default `192k`). Directly addresses Gate 38.0's `audio_mp3` planning defect (`EXT-03`). | `64..=320 kbps` |
| **`Opus`** | `OutputContainer::Opus` (`.opus`) | `Opus` ONLY (`DirectCopy` from `.opus`; `RemuxStreamCopy` from `.webm` Opus) | Explicit FFmpeg `-vn -c:a libopus -b:a <kbps>k -f opus` (default `160k`) (`EXT-04`). | `32..=510 kbps` |
| **`Flac`** | `OutputContainer::Flac` (`.flac`) | `Flac` ONLY (`DirectCopy`) | Explicit FFmpeg `-vn -c:a flac -f flac` (`EXT-05`). | Lossless VBR |

---

## 2. Lossy-to-FLAC Fidelity Honesty Contract (`EXT-06`)

Converting a lossy source stream (`AAC`, `Opus`, `MP3`, `Vorbis`, `AC-3`, `E-AC-3`) into `FLAC` produces a lossless output container/codec **without** restoring information already discarded during lossy source encoding. `AudioExtractionPlan` enforces this structurally:

- `source_was_lossy: bool` — `true` whenever `source_codec.is_lossy()` or unknown.
- `claims_lossless_source_quality: bool` — strictly `!source_was_lossy` (`false` for every lossy-to-FLAC conversion; `true` only when source itself was lossless `Flac`/`Alac`/`Pcm`).
- `lossy_to_lossless_warning: Option<String>` — populated automatically on every lossy-to-FLAC conversion with an explicit warning message ready for Gate 38.4 UI rendering.

---

## 3. Honest Bitrate & Output Size Accounting (`EXT-08`, `EXT-09`, `EXT-10`)

- **Bitrate Separation:** Distinguishes `source_bitrate_kbps`, `requested_output_bitrate_kbps`, `estimated_output_size`, and unavailable bitrate (`None`). Higher output bitrate never fabricates a higher source-quality claim.
- **Converted Output Size (`EXT-09`):**
  - `DirectCopy` preserves the source `ResourceSize`.
  - `RemuxStreamCopy` downgrades `Exact` -> `Estimated` (or `Unknown` for progressive video extraction).
  - `TranscodeRequired` NEVER reuses the source file's byte count as an exact converted size: FLAC always reports `ResourceSize::Unknown` (variable lossless compression), while CBR/ABR targets (`MP3`, `Opus`, `M4A`) compute `ResourceSize::Estimated` via `checked_estimate_bitrate_size(duration_secs, target_bitrate_kbps)` ONLY when duration is known, and `ResourceSize::Unknown` otherwise.
- **Correct Audio Extension (`EXT-08`):** `DownloadTaskPlanner::plan` always sets `OutputPlan.final_filename` extension to match `extract_plan.output_container` (`.mp3`, `.m4a`, `.opus`, `.flac`) — audio-only output is never mislabeled `.mp4`.
- **Encoder Verification (`EXT-10`):** Missing `libmp3lame`, `libopus`, `aac`, or `flac` in `ToolCapabilitiesSnapshot` transitions the plan to `ProcessingDecisionKind::Unsupported` with `executable_with_current_tools = false`.
