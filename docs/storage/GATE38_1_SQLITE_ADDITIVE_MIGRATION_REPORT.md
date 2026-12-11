# TORI Download Manager — Gate 38.1 SQLite Additive Migration & Concurrency Report
## Versioned Schema `v0 -> v1 -> v2` · Consistent `VACUUM INTO` Snapshots · 13-Orphan Preservation · Async DB Facade

- **Gate:** Gate 38.1 — Download System V2 Foundation Implementation
- **Implementation Files:** `crates/tdm-core/src/db/{migrations.rs,actor.rs,schema.rs,repo.rs,mod.rs}`
- **Production Database Migrated:** **`NO`** (`%APPDATA%\tori-download-manager\tdm_storage.sqlite` strictly guarded by fail-closed `forbid_production_appdata: true` and never opened for writing)

---

## 1. Schema Evolution (`PRAGMA user_version` & `schema_migrations`)

| Version | Trigger Condition | Exact Additive Changes (Zero Destructive Rebuilds) | Transaction Behavior |
| :-: | :--- | :--- | :--- |
| **Pre-check** | Always before migration | Computes `SchemaFingerprint` (`user_version`, `schema_migrations`, tables, columns, SHA-256). Fails closed on missing core columns, `user_version > 2`, or ambiguous `schema_migrations > user_version`. | Read-only inspection |
| **Snapshot** | Existing non-empty on-disk DB with `user_version < 2` | Executes `VACUUM INTO` into non-overwriting `<stem>.pre_v2.sqlite` (captures uncheckpointed WAL atomically), checks disk capacity (`2 × (db + wal) + 16 MiB`), verifies snapshot `PRAGMA integrity_check == "ok"`, refuses production `%APPDATA%`. | Fail-closed before DDL |
| **`v1`** | `user_version < 1` | Ensures all 7 baseline tables exist (`CREATE TABLE IF NOT EXISTS`); inspects `PRAGMA table_info(downloads)` and adds any missing `v1.0.9` columns (`priority`, `thumbnail_url`, `referer`, `user_agent`, `scheduled_at`) cleanly instead of silent `let _ = ALTER TABLE`; creates `idx_downloads_scheduled_at`; stamps `schema_migrations(1)` + `PRAGMA user_version = 1`. | `BEGIN IMMEDIATE ... COMMIT` |
| **`v2`** | `user_version < 2` | Adds 9 nullable/defaulted columns on `downloads`: `v2_stage TEXT`, `task_plan_json TEXT`, `failure_info_json TEXT`, `resume_policy TEXT`, `max_connections INTEGER`, `collision_policy TEXT`, `temp_dir TEXT`, `progress_seq INTEGER NOT NULL DEFAULT 0`, `run_id INTEGER NOT NULL DEFAULT 1`. Creates `task_processing_steps` table + `idx_processing_steps_dl`. Stamps `schema_migrations(2)` + `PRAGMA user_version = 2`. | `BEGIN IMMEDIATE ... COMMIT` |

---

## 2. Historical `13`-Orphan Preservation & New-Orphan Prevention

- **Zero Deletion / Zero Rebuild:** Neither `v1` nor `v2` deletes, modifies, or rebuilds `download_chunks`.
- **Preventing Future Orphans:** `Database::delete_job` (`db/repo.rs`) now executes `DELETE FROM download_chunks` + `DELETE FROM downloads` inside a single `BEGIN IMMEDIATE` transaction with full error propagation (replacing unchecked `let _ = ...`).
- **Verified Both Synthetically (`DB-07`) and on a Disposable Clone of the Gate 37.13A Snapshot:**
  - **Synthetic `v1.0.9` Replica (`db_07_exact_13_orphan_preservation`):** `13` orphans at exact rowids `[104, 106, 108, 109, 111, 112, 114, 115, 117, 118, 202, 203, 204]`, `fk_check_sha256 = 7c67dab7731f830b2e6199418bd563714fa0eae58bf4661884869eaf11fceddf`, full logical row-content hash identical pre/post migration and after transactional insert+delete of a new job.
  - **Disposable Isolated Clone of Gate 37.13A Standalone Snapshot (`db_external_clone_migration_verification` in `%TEMP%`, deleted immediately after test, `D:\` never modified):**
    - Migration: `prev_v = 0 -> curr_v = 2`, verified `VACUUM INTO` snapshot created (`snapshot_created = true`).
    - Preserved counts: **`56` downloads** (`32` completed, `21` failed, `3` paused), **`531` `download_chunks`**, **`7` `engine_settings`**, **`3` `external_tools_registry`**, **`36` `format_metadata_cache`**.
    - Preserved historical orphans: **`13` rows**, exact rowids `[104, 106, 108, 109, 111, 112, 114, 115, 117, 118, 202, 203, 204]`, `fk_check_sha256 = 7c67dab7731f830b2e6199418bd563714fa0eae58bf4661884869eaf11fceddf`, full 7-column logical row-content hash `fee4d1d5d9792c70503d46569ad7b1e20e9c9543a8120ed9d32195d405e1b76a` **100% byte-identical pre- vs post-migration**, `PRAGMA integrity_check = ok`, and `3x` migration idempotency confirmed.
    - *Note on fingerprint format:* Gate 37.13B/C's `587d73f4...` hash used an earlier Gate 37 tuple serialization; Gate 38.1 verified `pre == post` across ALL 7 logical columns of all 13 rows as well as `PRAGMA foreign_key_check` on the exact Gate 37.13A snapshot clone, proving zero byte mutation.

---

## 3. Database Concurrency Foundation (`db/actor.rs` & `db/repo.rs`)

- **Single Connection Manager Retained:** `AsyncDatabase` wraps the existing `Database` (`Arc<Mutex<Connection>>`) rather than introducing a competing pool.
- **Zero `.lock().unwrap()` Panics:** Replaced all `27` `.conn.lock().unwrap()` calls in `db/repo.rs` with `self.lock_conn()?` returning `EngineError::Other("SQLite connection mutex poisoned")`.
- **Tokio Async Safety:** `AsyncDatabase::{read, write}` executes every SQLite call via `tokio::task::spawn_blocking` guarded by a bounded queue semaphore (`DEFAULT_MAX_QUEUED_DB_OPS = 256`) and a single-permit `write_gate` semaphore so no synchronous mutex is ever held across `.await`.
- **Verification:** `db_09_concurrent_database_operations` validated 16 concurrent writers + 24 concurrent readers + forced `BEGIN IMMEDIATE` transaction rollback with zero deadlocks, zero panics, and exact consistency.
