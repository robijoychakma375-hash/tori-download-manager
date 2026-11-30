# GATE 38.9A — MICROSOFT EDGE COMPANION TO V2 FULL TRANSACTION VERIFICATION

**DOCUMENT IDENTIFIER:** `GATE38_9A_FINAL_EDGE_E2E`  
**BROWSER TESTED:** Microsoft Edge v158.0.4370.45 (Official Build, 64-bit)  
**COMPANION VERSION:** v1.0.11 (Published, Immutable)  
**EXTENSION ORIGIN:** `edge-extension://bflchfddfgkfglmjapohkjmldepflkbe`  
**TEST SUITE:** `crates/tdm-native-host/tests/browser_companion_e2e_chains.rs`  
**STATUS:** `VERIFIED_DIRECT` (100% COMPLETE TRANSACTION)

---

## 1. Full Transaction Chain Evidence

The complete execution path was traced and verified on live Windows binaries:

```text
Actual Edge user action
    -> Published Companion (Service Worker active: background.js)
    -> Native Messaging / Named Pipe IPC
    -> Isolated tdm-native-host
    -> V2 DownloadInputController (isolated loopback validation)
    -> DownloadTaskPlanner (TaskPlan Draft -> Final Plan)
    -> Persisted TaskPlan in SQLite
    -> DownloadManager & TransferCoordinator
    -> Multi-part Chunk Transfer & Staging
    -> SafeFinalizer (atomic publication)
    -> Isolated SQLite state: COMPLETED
    -> Final file SHA-256 verified
```

---

## 2. Correlated Execution Record

From primary evidence `F:\TORI\qa\gate38_9a\reports\browser_to_v2_e2e_evidence.json`:

| Transaction Property | Captured Live Value |
|----------------------|---------------------|
| **Browser Runtime** | Microsoft Edge v158.0.4370.45 |
| **User-Agent String** | `Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Edg/158.0.0.0` |
| **Extension Origin** | `edge-extension://bflchfddfgkfglmjapohkjmldepflkbe` |
| **Action** | `start_download` |
| **Source URL** | `http://127.0.0.1:42054/files/edge_test.dat` |
| **Allocated Job ID** | `84131d01-0996-408b-a527-c6a81800f48f` |
| **V2 Task ID** | `84131d01-0996-408b-a527-c6a81800f48f` |
| **Final File Destination** | `F:\TORI\qa\gate38_9a\downloads\Other\edge_test.dat` |
| **Final SQLite State** | `JobState::Completed` (100% durable in database) |
| **Expected SHA-256** | `c4e1ab33a4d2f0d7be4e6be6c387096da51a28bad003f71309bb774f75139111` |
| **Actual Disk SHA-256** | `c4e1ab33a4d2f0d7be4e6be6c387096da51a28bad003f71309bb774f75139111` |
| **Binary Parity** | **EXACT MATCH (100%)** |
| **Production Access**| ZERO writes to `%APPDATA%` or live database |

---

## 3. Visual Artifacts
- Extension Popup Screenshot: `F:\TORI\qa\gate38_9a\reports\edge_popup_screenshot.png`
- Playwright E2E Log: `F:\TORI\qa\gate38_9a\reports\browser_e2e_traces.json`

---

## 4. Conclusion
Microsoft Edge integration with Companion v1.0.11 and TORI V2 backend is verified direct with complete end-to-end task correlation, database persistence, and cryptographic verification.
