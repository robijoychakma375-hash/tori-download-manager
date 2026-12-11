# TORI DOWNLOAD MANAGER — ARCHITECTURE SPECIFICATION
## FFprobe Structural Verification Contract & Quality Gates

**DOCUMENT IDENTIFIER:** TORI-GATE-38-6-ARCH-003  
**MODULE:** `crates/tdm-core/src/v2/processing/probe.rs`  
**SUBSYSTEM:** Structural Container Verification, Codec Inspection & Integrity Assurance  

---

### 1. Purpose & Verification Mission

A media download or processing task must never be published to the user or marked `COMPLETED` merely because an external process exited with code 0. FFmpeg can occasionally write incomplete container headers, truncated files due to disk constraints, or corrupted metadata.

The `FFprobeVerifier` enforces an authoritative verification contract: before any processed file is published to the user's destination folder, its internal streams, codecs, format headers, and duration are inspected via shell-free FFprobe.

---

### 2. Execution Contract & JSON Schema

`FFprobeVerifier::probe` executes the bundled FFprobe binary without invoking a command shell:

```
ffprobe -v quiet -print_format json -show_format -show_streams <media_file_path>
```

#### 2.1 Deserialization Types
The raw output is parsed into strongly typed structures:

```rust
pub struct ProbeResult {
    pub format: ProbeFormat,
    pub streams: Vec<ProbeStream>,
}

pub struct ProbeFormat {
    pub format_name: String,
    pub duration: Option<String>,
    pub size: Option<String>,
    pub bit_rate: Option<String>,
}

pub struct ProbeStream {
    pub index: u32,
    pub codec_type: String,       // "video" | "audio" | "subtitle"
    pub codec_name: String,       // "h264", "vp9", "aac", "mp3", etc.
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub r_frame_rate: Option<String>,
    pub sample_rate: Option<String>,
    pub channels: Option<u32>,
    pub duration: Option<String>,
}
```

---

### 3. Verification Criteria & Rules

`FFprobeVerifier::verify_output` evaluates the `ProbeResult` against the expected specification:

#### 3.1 Container Format Verification
Verifies that `ProbeFormat.format_name` matches the expected container. FFprobe represents containers with comma-separated format names (e.g., MP4 is reported as `mov,mp4,m4a,3gp,3g2,mj2`, MKV is reported as `matroska,webm`).
- For MP4: format string must contain `mp4` or `mov`.
- For MKV: format string must contain `matroska`.
- For WebM: format string must contain `webm`.
- For TS: format string must contain `mpegts`.

#### 3.2 Stream Invariants
- Dual-Stream Video Muxing: Must contain at least one `codec_type == "video"` stream AND at least one `codec_type == "audio"` stream.
- Video-Only Extraction: Must contain at least one `codec_type == "video"` stream AND zero `codec_type == "audio"` streams.
- Audio Extraction: Must contain at least one `codec_type == "audio"` stream.

#### 3.3 Codec Verification
When expected codecs are specified in the `ProcessingJobSpec`:
- Video streams are matched against `VideoCodecFamily` (`H264`, `Vp9`, `Av1`, `Hevc`).
- Audio streams are matched against `AudioCodecFamily` (`Aac`, `Opus`, `Mp3`, `Flac`, `Vorbis`).
- If an unexpected codec is detected, verification fails immediately with `V2Error::VerificationError`.

#### 3.4 Duration Tolerance
Streaming segments and remuxed streams often have minute presentation timestamp (PTS) shifts. The verifier compares probed duration against expected duration:
- **Duration Tolerance Window:** `DURATION_TOLERANCE_SECS = 2.0 seconds`
- If `|probed_duration - expected_duration| > 2.0s`, verification fails with `V2Error::VerificationError`.
- If duration is missing from format headers (e.g. raw TS streams), stream-level duration or packet counts are evaluated.

---

### 4. Failure Handling & Staging Protection

If FFprobe fails (due to corrupted frames, missing headers, or process errors):
1. The error details are captured in the step audit database.
2. The staging file is quarantined/cleaned up.
3. The destination file is NEVER touched or overwritten.
4. The download state machine transitions to `Failed` with diagnostic logs.
