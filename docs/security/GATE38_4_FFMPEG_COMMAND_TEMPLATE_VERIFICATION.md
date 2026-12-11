# TORI DOWNLOAD MANAGER — GATE 38.4 FFMPEG CONTRACT
## Empirical FFmpeg Command-Line Matrix & `--` Contract Verification

---

## 1. Scope & Objective

Phase 19 demanded an exhaustive empirical verification of the command argument contract for the bundled FFmpeg binary:
- **Executable:** `resources/bin/ffmpeg.exe` (SHA-256 `b9989f24e63be74e72aa45fec10a114ce660b562e4303d5f296f4fc8ba7cc896`)
- **Version:** FFmpeg version `N-126374-g350b2aa7f4-20260831`
- **Objective:** Verify that the double-dash `--` argument is recognized before `<OUTPUT>`, protects against option injection on leading-dash filenames (e.g. `-dash-out.mp3`), and functions identically across all 4 processing templates:
  1. `MuxStreamCopy` (Video stream copy + Audio stream copy into MP4/MKV)
  2. `RemuxStreamCopy` (Single-input container repacking into MP4/MKV)
  3. `ExtractAudio` (Audio stream copy into original container)
  4. `TranscodeRequired` (Audio transcode to MP3, M4A, Opus, FLAC)

---

## 2. Empirical Test Matrix & Results

All 6 test cases were implemented in `crates/tdm-core/tests/gate38_4_ffmpeg_template_tests.rs` and executed against real media fixtures in `%TEMP%`:

| Test ID | Scenario | FFmpeg Argument Pattern | Exit Code | Verification Method | Outcome |
| :--- | :--- | :--- | :---: | :--- | :---: |
| `P19-01` | MP3 Conversion with `--` | `-y -i <IN> -vn -c:a libmp3lame -q:a 2 -- <OUT>` | `0` | FFprobe checks codec=mp3, duration=10.0s | `PASS` |
| `P19-02A`| AAC M4A Transcode | `-y -i <IN> -vn -c:a aac -b:a 192k -- <OUT>` | `0` | FFprobe checks codec=aac, container=m4a | `PASS` |
| `P19-02B`| FLAC Audio Transcode | `-y -i <IN> -vn -c:a flac -- <OUT>` | `0` | FFprobe checks codec=flac, sample_rate=44.1k | `PASS` |
| `P19-02C`| Opus Audio Transcode | `-y -i <IN> -vn -c:a libopus -b:a 128k -- <OUT>` | `0` | FFprobe checks codec=opus, sample_rate=48k | `PASS` |
| `P19-03A`| Remux Stream Copy | `-y -i <IN> -c copy -- <OUT>` | `0` | FFprobe checks streams identical without re-encode | `PASS` |
| `P19-03B`| Dual-Input Stream Mux | `-y -i <V> -i <A> -map 0:v:0 -map 1:a:0 -c copy -- <OUT>` | `0` | FFprobe checks video stream copy & audio stream copy | `PASS` |
| `P19-04A`| Spaces, Unicode, Quotes | Output name: `Test [4K] & 'quotes' — clip.mp4` | `0` | Output file successfully created & playable | `PASS` |
| `P19-04B`| Leading Dash Output | Output name: `-leading_dash_output.mp3` | `0` | Without `--`, FFmpeg fails with `Unrecognized option '-leading_dash_output.mp3'`. With `--`, FFmpeg succeeds! | `PASS` |
| `P19-05` | Negative Injection Defense | Target: `concat:a|b`, `pipe:0`, `http://evil` | `N/A` | `materialize_ffmpeg_args` rejects protocol prefixes with `InvalidOutputFormat` | `PASS` |
| `P19-06` | Path Traversal / Device Names| Target: `CON.mp4`, `NUL.mp3`, `../../secret` | `N/A` | `materialize_ffmpeg_args` rejects Windows reserved device names | `PASS` |

---

## 3. Findings on FFmpeg `--` Support

1. **Empirical Fact:** Bundled FFmpeg `N-126374` recognizes `--` as an end-of-options delimiter.
2. **Leading-Dash Protection:** When an output file is given as a relative path with a leading dash (e.g. `-output.mp3`), standard FFmpeg interprets `-output` as a command-line flag and terminates with an error. Placing `--` immediately before the output argument informs FFmpeg's CLI parser that all subsequent tokens are positional filenames.
3. **Defense-in-Depth in `materialize_ffmpeg_args`:**
   Regardless of whether `--` is present, `materialize_ffmpeg_args` strictly enforces:
   - Output paths must be absolute canonical local filesystem paths (`pa.is_absolute()`).
   - Output paths must not contain protocol schemes (`concat:`, `pipe:`, `http:`, `file:`).
   - Filename stems must not collide with Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1..9`, `LPT1..9`).
   - File extensions must strictly match the planned target container extension.
