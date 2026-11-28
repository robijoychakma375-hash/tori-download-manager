# GATE 38.3 — OUTPUT CONTAINER COMPATIBILITY MATRIX & FFMPEG CAPABILITY VALIDATION

- **Module:** `crates/tdm-core/src/v2/output.rs` (`OutputContainerDecisionEngine`, `ToolCapabilitiesSnapshot`, `ProcessingDecisionKind`)
- **Verified Reference Binary:** Bundled `resources/bin/ffmpeg.exe` (`N-126374-g089a48eb36-20260831`, SHA-256 `b9989f24e63be74e72aa45fec10a114ce660b562e4303d5f296f4fc8ba7cc896`) & `ffprobe.exe` (SHA-256 `73842bee6f270e85b2ab6fc3cfa715f614f16ad16700f5de6a9c1a2865cacf00`).

---

## 1. Audited Bundled FFmpeg Capabilities (Read-Only Probe)

Direct read-only inspection (`ffmpeg.exe -hide_banner -muxers` and `-encoders`) confirmed all required muxers and encoders exist in the shipped TORI binary:

- **Verified Muxers:** `mp4`, `matroska`, `webm`, `ipod`, `mp3`, `opus`, `ogg`, `flac`, `mpegts` (all `True`).
- **Verified Encoders:** `libmp3lame`, `aac`, `libopus`, `flac`, `libx264`, `libvpx-vp9`, `libaom-av1` (all `True`).

`ToolCapabilitiesSnapshot::probe_from_trusted_coordinator` probes FFmpeg capabilities exclusively through `ToolUsageCoordinator` verified origins (`ManagedVerified`, `BundledVerified`, `RollbackVerified`) using bounded non-shell subprocess execution (`spawn_bounded_cancellable_command`). Untrusted system binaries (`ToolTrustOrigin::SystemUntrusted`) are strictly rejected (`SEC3-09`) and no binary is ever auto-downloaded.

---

## 2. Validated Stream-Copy Compatibility Matrix

| Output Container | Ext | Required FFmpeg Muxer | Stream-Copy Compatible Video Codecs | Stream-Copy Compatible Audio Codecs | Transcode Fallback Encoders (Only When Authorized) |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **`Mp4`** | `.mp4` | `mp4` | `H264`, `Hevc`, `Av1`, `Vp9`, `Mpeg4` | `Aac`, `Mp3`, `Ac3`, `Eac3` | Video: `libx264` · Audio: `aac` |
| **`Mkv`** | `.mkv` | `matroska` | All known standard (`H264`, `Hevc`, `Av1`, `Vp9`, `Vp8`, `Mpeg4`, `Theora`) | All known standard (`Aac`, `Opus`, `Vorbis`, `Mp3`, `Flac`, `Ac3`, `Eac3`, `Alac`, `Pcm`) | Video: `libx264` · Audio: `aac` |
| **`Webm`** | `.webm` | `webm` | `Vp8`, `Vp9`, `Av1` ONLY | `Opus`, `Vorbis` ONLY | Video: `libvpx-vp9` · Audio: `libopus` |
| **`M4a`** | `.m4a` | `ipod` / `mp4` | None (audio-only) | `Aac`, `Alac` ONLY *(Opus/Vorbis stream copy strictly rejected!)* | Audio: `aac` |
| **`Mp3`** | `.mp3` | `mp3` | None (audio-only) | `Mp3` ONLY | Audio: `libmp3lame` |
| **`Opus`** | `.opus` | `opus` / `ogg` | None (audio-only) | `Opus` ONLY | Audio: `libopus` |
| **`Flac`** | `.flac` | `flac` | None (audio-only) | `Flac` ONLY | Audio: `flac` *(lossy-source warning mandatory)* |
| **`Ts`** | `.ts` | `mpegts` | `H264`, `Hevc`, `Mpeg4` | `Aac`, `Mp3`, `Ac3`, `Eac3` | Video: `libx264` · Audio: `aac` |

---

## 3. Typed Processing Decisions (`ProcessingDecisionKind`)

1. **`DIRECT_COPY`:** Single compatible stream already in the exact requested container — zero FFmpeg dependency, preserves original byte size.
2. **`MUX_STREAM_COPY`:** Separate video-only + audio-only streams whose codecs match the target container — emits `-c copy` (plus `-movflags +faststart` for MP4), avoids unnecessary transcoding (`OUT-01..03`, `OUT-07`), reports `ResourceSize::Estimated`.
3. **`REMUX_STREAM_COPY`:** Single stream whose codecs are compatible with the target container but source container differs (e.g., `.ts` -> `.mp4`, `.webm` Opus -> `.opus`) — emits `-c copy` (`OUT-05`).
4. **`EXTRACT_AUDIO`:** Extracts a compatible audio stream from a progressive video+audio file using `-vn -c:a copy` (`EXT-01`).
5. **`TRANSCODE_REQUIRED`:** Emitted ONLY when `allow_transcode == true` AND the required FFmpeg encoder + muxer are verified available (`OUT-06`); output size is never claimed exact (`ResourceSize::Unknown` or bitrate-estimated).
6. **`UNSUPPORTED`:** Emitted whenever codecs are unknown/incompatible without transcode (`OUT-04`), requested container cannot hold video, DRM is active, FFmpeg is missing (`OUT-11`), FFmpeg provenance is untrusted (`SEC3-09`), or required muxer/encoder is absent (`OUT-12`, `EXT-10`). Never silently switches the requested container.

---

## 4. Filename Extension & Collision Enforcement (`OUT-08..10`, `SEC3-04`)

- `build_safe_output_filename` validates explicit filenames strictly via Gate 38.1 `validate_safe_output_filename` (rejecting path traversal, drive prefixes, ADS colons, BiDi spoofing, and Windows reserved device names `CON`/`NUL`/`PRN`/`AUX`/`COM*`/`LPT*`), strips matching or mismatched known media extensions (avoiding double extensions like `.iso.iso` or `.mp4.mp3`), and binds the exact final container extension.
- `resolve_output_path_with_collision` enforces `validate_confined_output_path` plus explicit `CollisionPolicy::{AutoRename, Overwrite, Fail}` deterministically.
