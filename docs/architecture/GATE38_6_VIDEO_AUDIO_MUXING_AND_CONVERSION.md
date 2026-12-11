# TORI DOWNLOAD MANAGER — ARCHITECTURE SPECIFICATION
## Dual-Stream Muxing, Audio Extraction & Codec Compatibility

**DOCUMENT IDENTIFIER:** TORI-GATE-38-6-ARCH-002  
**MODULE:** `crates/tdm-core/src/v2/processing/mux.rs` & `audio.rs`  
**SUBSYSTEM:** Stream Copy Multiplexing, Audio Extraction & Container Rules  

---

### 1. Dual-Stream Remuxing Engine (`StreamMuxer`)

Modern streaming services (YouTube, DASH, HLS) typically serve high-definition video and high-quality audio as separate elementary streams. The `StreamMuxer` recombines these tracks into standard container formats without re-encoding video or audio data.

```
Video Track (e.g. H.264 / VP9 / AV1) ──┐
                                       ├──> [ StreamMuxer ] ──> Output Container
Audio Track (e.g. AAC / Opus)        ──┘    (-c:v copy -c:a copy) (MP4, MKV, WebM, TS)
```

#### 1.1 Command Generation & Argument Ordering
The argument structure is strictly shell-free and deterministic:

```
ffmpeg -y -nostdin -progress pipe:1
  -i <video_path>
  [-i <audio_path>]
  -map 0:v:0
  [-map 1:a:0]
  -c:v copy
  [-c:a copy]
  [-movflags +faststart] (MP4 only)
  <staging_output_path>
```

#### 1.2 Container-Specific Optimizations
- **MP4 (`-movflags +faststart`):** Relocates the `moov` atom (metadata index) from the end of the file to the beginning. This allows the finished MP4 file to play immediately in media players and web browsers before the full file has finished buffering.
- **MKV (Matroska):** Supports arbitrary combinations of video and audio codecs (e.g. H.264 + Opus, VP9 + AAC) without container incompatibilities.
- **WebM:** Strictly restricted to VP8, VP9, AV1 video and Opus, Vorbis audio.
- **MPEG-TS (`.ts`):** Used for live captures and broadcast-style stream concatenations.

#### 1.3 Video-Only Remuxing
When a user selects video-only mode (`video_only: true`), `StreamMuxer` passes `-an` and maps only the primary video stream (`-map 0:v:0`), cleanly discarding background music, commentary, or unwanted audio tracks.

---

### 2. Audio Extraction Engine (`AudioExtractor`)

The `AudioExtractor` handles standalone audio extraction from multi-stream or single-stream video and audio files according to user-selected profiles.

#### 2.1 Profile Matrix & FFmpeg Argument Mapping

| Profile | Target Container | Codec Rule | Encoding Arguments |
|---|:---:|---|---|
| `OriginalAudio` | Source Ext | Stream copy (`-c:a copy`) | `-vn -map 0:a:0 -c:a copy` |
| `M4a` (AAC source) | `.m4a` | Stream copy (`-c:a copy`) | `-vn -map 0:a:0 -c:a copy` |
| `M4a` (Transcode) | `.m4a` | AAC encoding (`-c:a aac`) | `-vn -map 0:a:0 -c:a aac -b:a <rate>k` |
| `Mp3` (VBR) | `.mp3` | LAME VBR (`-q:a 2`) | `-vn -map 0:a:0 -c:a libmp3lame -q:a 2` |
| `Mp3` (CBR) | `.mp3` | LAME CBR (`-b:a <rate>k`) | `-vn -map 0:a:0 -c:a libmp3lame -b:a <rate>k` |
| `Opus` | `.opus` | Opus encoding (`-c:a libopus`) | `-vn -map 0:a:0 -c:a libopus -b:a <rate>k` |
| `Flac` | `.flac` | Lossless FLAC (`-c:a flac`) | `-vn -map 0:a:0 -c:a flac -sample_fmt s16` |

#### 2.2 Transcoding Authorization Policy
To protect audio quality from unintended generational degradation, transcoding is guarded by `allow_transcode`:
- If `allow_transcode == false` and the input stream codec does not match the target container (e.g., extracting an Opus stream into `.m4a`), `AudioExtractor` immediately rejects the operation with `V2Error::QualityMismatch`:
  > *"Lossless stream copy requested but source codec does not match target container; set allow_transcode=true to permit re-encoding."*
- If `allow_transcode == true`, high-fidelity encoders (`aac`, `libmp3lame`, `libopus`, `flac`) are engaged with user-specified or profile-optimal bitrates.
