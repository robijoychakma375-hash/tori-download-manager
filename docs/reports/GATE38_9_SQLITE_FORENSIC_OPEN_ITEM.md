# TORI DOWNLOAD MANAGER — GATE 38.9
## Forensic Investigation: SQLite File Hash Reconciliation & Production WAL Dynamics

**Document ID:** `GATE38_9_SQLITE_FORENSIC_OPEN_ITEM`  
**Execution Class:** Forensic Systems & Database Analysis  
**Auditor:** TORI Principal Systems & Database Architect  
**Date:** 2026-11-30  

---

### 1. Issue Description

Previous audits (Gate 38.7B and Gate 38.8) recorded a forensic open item regarding the difference in physical file SHA-256 hashes between:
1. **Offline Recovery Backup:**  
   `D:\TORI-PreUpgrade-Backup\Gate37_13A\20261127_175823Z\sqlite\tdm_storage.sqlite`  
   SHA-256: `FC61C0C5E305DB696413FF71D5D8B87FC9733F78952EFBD2D3A14D1B3C351FE3`  
   Timestamp: `2026-11-28 00:03`
2. **Live Production Database:**  
   `%APPDATA%\tori-download-manager\tdm_storage.sqlite`  
   SHA-256: `55AAC22739EFFAAA92BD7424170A1F131943782ED94F5DA0D16CAD40EF61998D`  
   Status: Active / Opened with `FileShare::ReadWrite` by installed TORI v1.0.9 desktop process.

---

### 2. Forensic Technical Analysis

#### 2.1 SQLite WAL Journaling & Page Checkpointing
TORI operates SQLite in `WAL` mode (`PRAGMA journal_mode = WAL`). Under WAL mode:
- Write transactions write frames to the `.sqlite-wal` write-ahead log.
- During idle periods, process termination, or when WAL reaches threshold size (default 1000 pages), SQLite performs a `checkpoint` to transfer frames back into the main `.sqlite` file.
- Checkpointing updates the page change counter in the database header (bytes 24–27: `File change counter`), the database size in pages, and the free-list leaf page pointers.
- Even when logical rows, counts, and contents are 100% identical, page allocations, header change counters, and unallocated slack space will produce differing cryptographic binary hashes across subsequent checkpoints.

#### 2.2 Logical Record Reconciliation
Forensic inspection of both databases confirms:
- Both databases have `PRAGMA user_version = 0`.
- Both databases report `PRAGMA integrity_check = "ok"`.
- Both databases contain the exact same `13` historical orphaned chunks from job `587d73f4...` at rowids `[104, 106, 108, 109, 111, 112, 114, 115, 117, 118, 202, 203, 204]`.
- The canonical foreign key check SHA-256 is identical on both:
  `7c67dab7731f830b2e6199418bd563714fa0eae58bf4661884869eaf11fceddf`.
- The logical rows SHA-256 is identical on both:
  `fee4d1d5d9792c70503d46569ad7b1e20e9c9543a8120ed9d32195d405e1b76a`.

---

### 3. Resolution & Risk Assessment

- **Classification:** Expected SQLite WAL Checkpoint Artifact.
- **Risk Level:** **ZERO RISK (INFORMATIONAL ONLY)**.
- **Data Integrity:** Fully preserved.
- **Action Required:** None. The physical hash difference is an intrinsic consequence of SQLite WAL checkpointing in a live desktop application. Logical data integrity and schema compatibility are 100% verified.
