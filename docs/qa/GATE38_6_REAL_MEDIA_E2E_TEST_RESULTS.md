# TORI DOWNLOAD MANAGER — QA TEST MATRIX
## Real Media End-to-End Processing Test Results

**DOCUMENT IDENTIFIER:** TORI-GATE-38-6-QA-002  
**TEST SUITE:** `crates/tdm-core/tests/gate38_6_real_media_e2e_tests.rs`  
**SCOPE:** E2E-01..15  
**STATUS:** 15 PASSED, 0 FAILED (1.46s execution time)  

---

### 1. Test Suite Purpose

Executes real, shell-free FFmpeg and FFprobe binary pipelines on synthetic media fixtures (H.264, VP9, AAC, MP3, Opus, FLAC). Validates the complete lifecycle:
```
Processing (Mux / Audio Extract) -> Verifying (FFprobe Structural Probe) -> Finalizing (SafeFinalizer)
```

---

### 2. Comprehensive Test Results

| Test Identifier | Test Name | Source Tracks & Formats | Output Container & Codec | Result |
|---|---|---|---|:---:|
| `E2E-01` | `test_e2e_01_remux_h264_aac_to_mp4_pipeline` | H.264 video + AAC audio | MP4 (`-movflags +faststart`) | **PASS** |
| `E2E-02` | `test_e2e_02_remux_vp9_opus_to_webm_pipeline` | VP9 video + Opus audio | WebM (VP9 + Opus) | **PASS** |
| `E2E-03` | `test_e2e_03_audio_extract_mp3_pipeline` | Synthetic MP4 combo | MP3 (LAME VBR `-q:a 2`) | **PASS** |
| `E2E-04` | `test_e2e_04_audio_extract_flac_pipeline` | Synthetic MP4 combo | FLAC (Lossless 16-bit) | **PASS** |
| `E2E-05` | `test_e2e_05_audio_extract_opus_pipeline` | Synthetic MP4 combo | Opus (libopus 128 kbps) | **PASS** |
| `E2E-06` | `test_e2e_06_video_only_pipeline` | Synthetic MP4 combo | MP4 (Video only, no audio) | **PASS** |
| `E2E-07` | `test_e2e_07_autorename_collision_pipeline` | Synthetic MP4 combo | Target collision -> `out (1).mp4` | **PASS** |
| `E2E-08` | `test_e2e_08_fail_collision_pipeline` | Synthetic MP4 combo | Target collision -> `Fail` policy | **PASS** |
| `E2E-09` | `test_e2e_09_corrupted_file_verification_failure` | Garbage byte payload | Rejected by FFprobe verifier | **PASS** |
| `E2E-10` | `test_e2e_10_truncated_header_verification_failure`| Truncated 128-byte header | Rejected by FFprobe verifier | **PASS** |
| `E2E-11` | `test_e2e_11_cancellation_during_pipeline_cleans_up`| 60-second test stream | Staging deleted on cancellation | **PASS** |
| `E2E-12` | `test_e2e_12_remux_mkv_pipeline` | H.264 video + Opus audio | MKV (Matroska container) | **PASS** |
| `E2E-13` | `test_e2e_13_remux_ts_pipeline` | H.264 video + AAC audio | MPEG-TS (`.ts` container) | **PASS** |
| `E2E-14` | `test_e2e_14_m4a_aac_pipeline` | Synthetic MP4 combo | M4A (Stream copy AAC) | **PASS** |
| `E2E-15` | `test_e2e_15_progress_reporting_during_e2e_pipeline`| Dual-stream remux | Progress events received | **PASS** |

---

### 3. Verification Highlights

1. **Full Pipeline Integrity:** Every successful test verified that:
   - FFmpeg remuxed or extracted the streams cleanly.
   - FFprobe inspected the output file, verifying container type, codecs, and durations.
   - `SafeFinalizer` published the file to the final destination directory.
   - `task_processing_steps` in SQLite recorded all 3 steps as `completed`.
2. **Negative Testing:** Corrupted outputs (`E2E-09`, `E2E-10`) were caught immediately by FFprobe, preventing publication and leaving destination directories completely clean.
