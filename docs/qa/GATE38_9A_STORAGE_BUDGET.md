# GATE 38.9A — STORAGE BUDGET & CAPACITY AUDIT

**DOCUMENT IDENTIFIER:** `GATE38_9A_STORAGE_BUDGET`  
**EVALUATION SCOPE:** Phase B Corrective QA & Empirical Verification  
**HOST ENVIRONMENT:** Windows x64 · Volume F: NTFS  
**DATE:** 2026-12-01  
**BUDGET STATUS:** APPROVED (PROCEED TO PHASE B)

---

## 1. Storage Capacity Assessment

- **Drive F: Total Capacity:** 200.27 GiB
- **Drive F: Current Free Space:** **25.97 GiB** (Measured live via `Get-PSDrive F`)
- **Required Reserve Floor:** **10.00 GiB** (Hard fail-closed ceiling)
- **Available Working Budget:** 15.97 GiB ($25.97 - 10.00$)

---

## 2. Projected Workload Storage Consumption (Phase B)

| Workload Component | Description & Mitigation | Projected Peak Allocation |
|--------------------|--------------------------|:-------------------------:|
| **Target Directory Increments** | Compiling narrowly scoped QA tests with `CARGO_INCREMENTAL=0` against reused target | 0.15 GiB |
| **Real Browser QA Profiles** | Isolated user data dirs for Chrome, Edge, and Firefox in `qa/gate38_9a/browsers/` | 0.20 GiB |
| **Native WebView2 Profile** | Isolated user data directory in `qa/gate38_9a/webview2/` | 0.10 GiB |
| **Test Fixtures & Temporary Drill Files** | Bounded mock payloads (1MB–10MB), unlinked immediately after SHA-256 verification | 0.25 GiB |
| **SQLite Clones & Snapshots** | Pristine and working copies of 3.0 MB database in `qa/gate38_9a/sqlite/` | 0.05 GiB |
| **QA Reports, Traces & Screenshots** | Structured JSON traces and PNG screenshots in `reports/` | 0.05 GiB |
| **Buffer for Execution Retries** | Safety margin for process logs and runtime buffers | 0.50 GiB |
| **Total Projected Peak Allocation** | $\sum \text{Allocations}$ | **1.30 GiB** |

---

## 3. Fail-Closed Calculation

$$\text{CurrentFreeGiB} - \text{ProjectedPeakUsageGiB} \ge \text{RequiredReserveGiB}$$
$$25.97\text{ GiB} - 1.30\text{ GiB} = 24.67\text{ GiB} \ge 10.00\text{ GiB}$$

**Surplus Margin:** **+14.67 GiB** above the strict 10.00 GiB reserve ceiling.

---

## 4. Phase A Approval & Transition to Phase B

1. Storage preflight has verified baseline integrity and clean drive health.
2. `CARGO_INCREMENTAL=0` is enforced for all execution environments.
3. Build target reuse avoids duplicate 6+ GiB dependency bloat.
4. Drive F: free space (25.97 GiB) provides a +14.67 GiB safety margin.
5. Automatic cleanup is strictly prohibited.
6. Phase B conditional execution is **AUTHORIZED**.
