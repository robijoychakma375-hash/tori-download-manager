# GATE 38.9A — CLONED SQLITE PARITY & MIGRATION VERIFICATION

**AUDIT DATE:** 2026-11-30 / 2026-12-01  
**SOURCE BACKUP:** `D:\TORI-PreUpgrade-Backup\Gate37_13A\20261127_175823Z\sqlite\tdm_storage.sqlite`  
**PRISTINE CLONE:** `F:\TORI\qa\gate38_9a\sqlite\pristine\tdm_storage.sqlite`  
**WORKING CLONE:** `F:\TORI\qa\gate38_9a\sqlite\working\tdm_storage.sqlite`  
**MIGRATION TEST:** `crates/tdm-core/tests/gate38_1_migrations_and_concurrency_tests.rs::db_external_clone_migration_verification`  
**STATUS:** 100% BYTE-EXACT PARITY & SUCCESSFUL MIGRATION

---

## 1. Hash Verification of Cloned Copies

| Location | Path | SHA-256 Hash | Integrity |
|----------|------|--------------|-----------|
| **D: Backup Source** | `D:\TORI-PreUpgrade-Backup\Gate37_13A\20261127_175823Z\sqlite\tdm_storage.sqlite` | `FC61C0C5E305DB696413FF71D5D8B87FC9733F78952EFBD2D3A14D1B3C351FE3` | MATCH |
| **Pristine QA Copy** | `F:\TORI\qa\gate38_9a\sqlite\pristine\tdm_storage.sqlite` | `FC61C0C5E305DB696413FF71D5D8B87FC9733F78952EFBD2D3A14D1B3C351FE3` | BYTE-EXACT |
| **Working QA Copy** | `F:\TORI\qa\gate38_9a\sqlite\working\tdm_storage.sqlite` | `FC61C0C5E305DB696413FF71D5D8B87FC9733F78952EFBD2D3A14D1B3C351FE3` | BYTE-EXACT |

---

## 2. Real Migration Execution & Results

Executed Command:
```powershell
$env:TORI_G38_1_CLONE_DB_PATH = "F:\TORI\qa\gate38_9a\sqlite\working\tdm_storage.sqlite"
cargo test -p tdm-core --test gate38_1_migrations_and_concurrency_tests -- db_external_clone_migration_verification --ignored --nocapture
```

### Runtime Output:
```
CLONE_MIGRATION_OK: prev_v=0 -> curr_v=3, snapshot_created=true, downloads=56 (comp=32, fail=21, paused=3), chunks=531, settings=7, tools=3, cache=36, orphans=13, fk_sha256=7c67dab7731f830b2e6199418bd563714fa0eae58bf4661884869eaf11fceddf, logical_orphan_sha256=fee4d1d5d9792c70503d46569ad7b1e20e9c9543a8120ed9d32195d405e1b76a
test db_external_clone_migration_verification ... ok
```

---

## 3. Detailed Data Accounting

| Entity / Property | Historical Expected Value | Measured in Gate 38.9A | Result |
|-------------------|---------------------------|------------------------|--------|
| **Schema Transition** | v0 (v1.0.9) -> v3 (v2.0) | `prev_v=0 -> curr_v=3` | EXACT |
| **Pre-Migration Snapshot** | Created before schema write | `tdm_storage.pre_v3.sqlite` | VERIFIED |
| **Total Downloads** | 56 records | 56 records | EXACT |
| **- Completed Downloads** | 32 records | 32 records | EXACT |
| **- Failed Downloads** | 21 records | 21 records | EXACT |
| **- Paused Downloads** | 3 records | 3 records | EXACT |
| **Total Download Chunks** | 531 records | 531 records | EXACT |
| **Settings Records** | 7 records | 7 records | EXACT |
| **Tools Records** | 3 records | 3 records | EXACT |
| **Cache Records** | 36 records | 36 records | EXACT |
| **Orphan Chunks Detected** | Exactly 13 orphans | Exactly 13 orphans | EXACT |
| **FK Orphan Hash** | `7c67dab7731f830b2e6199418bd563714fa0eae58bf4661884869eaf11fceddf` | `7c67dab7...` | EXACT MATCH |
| **Logical Orphan Hash** | `fee4d1d5d9792c70503d46569ad7b1e20e9c9543a8120ed9d32195d405e1b76a` | `fee4d1d5...` | EXACT MATCH |

---

## 4. Conclusion
The V2 database migration pipeline preserves 100% of historical v1.0.9 data without dropping records, handles foreign key and logical orphan chunks deterministically, and automatically creates a verifiable pre-v3 rollback snapshot prior to applying schema modifications.
