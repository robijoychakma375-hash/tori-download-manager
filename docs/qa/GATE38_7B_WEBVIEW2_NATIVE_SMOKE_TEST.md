# GATE 38.7B — WEBVIEW2 NATIVE DESKTOP SMOKE TEST REPORT

**Document Identifier:** QA-38.7B-01  
**Category:** Desktop QA Smoke Verification  
**Target:** `tori-download-manager.exe` (v1.0.9-dev, Gate 38.7B)  
**Profile:** `TORI_QA_PROFILE=gate38_7b`  
**Execution Timestamp:** 2026-11-29 12:46 UTC  
**Status:** PASSED (All Checks Verified)  

---

## 1. Objectives

Verify that the compiled TORI desktop application initializes natively under Microsoft WebView2 without crashing, without intercepting production locks, and without polluting production user profiles.

---

## 2. Test Execution Parameters

- **Executable:** `F:\TORI\targets\gate38_2\debug\tori-download-manager.exe` (58,041,856 bytes)
- **Profile ID:** `gate38_7b`
- **Data Directory:** `F:\TORI\qa\gate38_7b\appdata`
- **WebView2 Profile Directory:** `F:\TORI\qa\gate38_7b\webview2`
- **Downloads Directory:** `F:\TORI\qa\gate38_7b\downloads`
- **HTTP Server Port:** `6810`
- **Named Pipe:** `\\.\pipe\tori-qa-gate38_7b-ipc`

---

## 3. Step-by-Step Smoke Results

### Step 1: Process Creation & Window Handle Initialization
- **Action:** Process launched via `ProcessStartInfo` with isolated environment variables.
- **Result:** Process started successfully with PID `23640`.
- **Window Handle:** `2230544` (Valid Win32 `HWND` rendered).
- **Log Verification:** `F:\TORI\qa\gate38_7b\appdata\logs\lifecycle.log` created with initialization event.

### Step 2: Named Pipe & Server Port Binding
- **Action:** Queried `\\.\pipe\` directory and TCP port 6810.
- **Result:**
  - `\\.\pipe\tori-qa-gate38_7b-ipc` created and bound by PID 23640.
  - Production pipe `\\.\pipe\tori-download-manager-ipc` remained active and bound by production PID.

### Step 3: WebView2 Profile Directory Initialization
- **Action:** Inspected `F:\TORI\qa\gate38_7b\webview2`.
- **Result:**
  - Directory populated with Microsoft WebView2 runtime structure: `EBWebView\Default` containing `Local Storage`, `IndexedDB`, `Network`, and `GPUCache`.
  - Zero files written to `%APPDATA%\tori-download-manager\EBWebView`.

### Step 4: Native Pipe IPC Ping/Pong
- **Action:** Sent 4-byte length-prefixed JSON message `{"action":"ping"}` over `\\.\pipe\tori-qa-gate38_7b-ipc`.
- **Response Received:**
  ```json
  {
    "status": "ok",
    "action": "pong",
    "version": "2.0.0",
    "message": "TORI Download Manager native host is active and responsive",
    "supported": ["http","https","hls","dash","torrent","magnet","rtsp","rtmp","rtmps","srt","rist","rtp","udp","mms","live"]
  }
  ```
- **Round-Trip Latency:** < 5 ms.

### Step 5: Clean Shutdown and Process Reaping
- **Action:** Sent graceful close signal and waited for process exit.
- **Result:**
  - Main process PID 23640 exited cleanly with code 0.
  - All spawned WebView2 utility and GPU sub-processes terminated.
  - Orphan process check returned 0 remaining processes.
  - SQLite WAL files checkpointed and closed cleanly.
