# TORI DOWNLOAD MANAGER — GATE 38.9
## Phase G: Record Parity, Orphan Preservation & Snapshot Recovery Report

**Document ID:** `GATE38_9_RECORD_PARITY_AND_RECOVERY`  
**Execution Class:** Database Forensic Audit & Data Retention Verification  
**Database Clone:** `F:\TORI\qa\gate38_9\sqlite\working\tdm_storage.sqlite`  
**Snapshot File:** `F:\TORI\qa\gate38_9\sqlite\working\tdm_storage.pre_v3.sqlite`  
**Auditor:** TORI Principal Systems & Database Architect  
**Date:** 2026-11-30  

---

### 1. Forensic Entity Parity Matrix

The following table documents the forensic entity count and SHA-256 integrity verification across the migration boundary:

| Entity / Table | Pre-Migration v1.0.9 | Post-Migration v2 (Schema v3) | Parity Status | Delta |
| :--- | :--- | :--- | :--- | :--- |
| **Downloads (Total)** | 56 | 56 | **100% Match** | 0 |
| — Completed | 32 | 32 | **100% Match** | 0 |
| — Failed | 21 | 21 | **100% Match** | 0 |
| — Paused | 3 | 3 | **100% Match** | 0 |
| **Download Chunks** | 531 | 531 | **100% Match** | 0 |
| **FK Violation Count** | 13 | 13 | **100% Match** | 0 |
| **Engine Settings** | 7 | 7 | **100% Match** | 0 |
| **External Tools Registry** | 3 | 3 | **100% Match** | 0 |
| **Format Cache Entries** | 36 | 36 | **100% Match** | 0 |
| **PRAGMA integrity_check** | `ok` | `ok` | **100% Match** | None |

---

### 2. Historical 13-Orphan Preservation Verification

In earlier v1.0.x versions, download job `587d73f4...` was cancelled and deleted from the `downloads` table while foreign key enforcement was disabled, leaving 13 orphaned chunk records in `download_chunks`.

#### 2.1 Orphan RowIDs
The exact rowids in `download_chunks` are:
```text
[104, 106, 108, 109, 111, 112, 114, 115, 117, 118, 202, 203, 204]
```

#### 2.2 Canonical Hash Verification
- Expected FK check canonical SHA-256:
  `7c67dab7731f830b2e6199418bd563714fa0eae58bf4661884869eaf11fceddf`
- Actual verified FK check SHA-256:
  `7c67dab7731f830b2e6199418bd563714fa0eae58bf4661884869eaf11fceddf`
- Logical rows SHA-256:
  `fee4d1d5d9792c70503d46569ad7b1e20e9c9543a8120ed9d32195d405e1b76a`

**Conclusion:** Neither the schema migration nor the V2 engine purge routines deleted, modified, or altered these historical records. Parity is byte-identical.

---

### 3. Snapshot Creation & Rollback Safety

Before running migrations, TORI performs a live SQLite VACUUM/backup to create `tdm_storage.pre_v3.sqlite`.
- Snapshot location: `F:\TORI\qa\gate38_9\sqlite\working\tdm_storage.pre_v3.sqlite`
- File size: `3,002,368` bytes.
- Integrity: `PRAGMA integrity_check` verified `ok`.

If any migration step fails, `MigrationOptions` triggers an automatic rollback restoring the pre-migration snapshot, guaranteeing zero data corruption or unrecoverable partial schema states.
