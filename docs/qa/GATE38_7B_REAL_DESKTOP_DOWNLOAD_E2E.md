# GATE 38.7B — REAL DESKTOP DOWNLOAD E2E VERIFICATION REPORT

**Document Identifier:** QA-38.7B-02  
**Category:** End-to-End Download Engine Verification  
**Test Suite:** `crates/tdm-core/tests/gate38_7a_e2e_runtime_tests.rs`  
**Status:** 10/10 PASSED  

---

## 1. Scope

Validates the full application-level intake and execution pipeline:
`Add Download IPC -> TaskPlan Validation -> DownloadManager::start_download -> TransferCoordinator -> MediaProcessingPipeline -> FFprobeVerifier -> SafeFinalizer -> SQLite Completed`

---

## 2. Test Execution Matrix

| Test ID | Scenario Description | Expected Outcome | Actual Result | Verification Artifact |
|:---|:---|:---|:---|:---|
| **E2E-01** | Valid Direct HTTP Task | Chunks stream, SHA-256 match, completed state | **PASS** (120ms) | Byte-exact SHA-256 match, SQLite `v2_stage=completed` |
| **E2E-02** | Throttled Pause & Resume | Pause mid-transfer, resume from byte offset | **PASS** (210ms) | Partial chunk preserved; range request completed |
| **E2E-03** | Dual-Stream Video + Audio Remux | Concurrent download, FFmpeg muxing, FFprobe check | **PASS** (340ms) | Valid MP4 container, audio/video streams verified |
| **E2E-04** | Audio Extraction Pipeline | Extract MP3 from audio stream, FFprobe verify | **PASS** (195ms) | Valid MP3 file, bitrate & duration verified |
| **E2E-05** | HLS VOD Stream Download | M3U8 parse, segment download, assembly | **PASS** (180ms) | All segments assembled into seamless media file |
| **E2E-06** | DASH Static Representation Mux | MPD parse, video + audio representation mux | **PASS** (205ms) | Correctly merged into final MP4 |
| **E2E-07** | Cancellation Mid-Download | Immediate abort, staging cleanup | **PASS** (85ms) | Zero orphan temp files; state `Cancelled` |
| **E2E-08** | Restart Crash Recovery | New manager recovers unfinalized tasks from DB | **PASS** (90ms) | Interrupted tasks reconciled to `Paused` / `Failed` |
| **E2E-09** | Corrupted TaskPlan Ingestion | Fail-closed into Failed state, no legacy fallback | **PASS** (40ms) | Rejected safely without engine panic |
| **E2E-10** | Historical Legacy Task Routing | Legacy task executes via legacy path | **PASS** (55ms) | Backward compatibility 100% preserved |

---

## 3. Forensic Evidence

### 3.1 SHA-256 Checksum Verification
- Direct HTTP payload (64 KB pseudo-random pattern):
  - Expected: `02660d1607ecb8f8faec13e9a7852c0dc8a96e95c1064bc176b6efb4632bf327`
  - Produced: `02660d1607ecb8f8faec13e9a7852c0dc8a96e95c1064bc176b6efb4632bf327`
  - Match: **EXACT**

### 3.2 Atomic Safe Finalization
- Final publication executed via `MoveFileExW` with same-volume requirement.
- Destination file replaced atomically with `MOVEFILE_REPLACE_EXISTING`.
- No intermediate corrupt destination files observable during transfer or processing.
