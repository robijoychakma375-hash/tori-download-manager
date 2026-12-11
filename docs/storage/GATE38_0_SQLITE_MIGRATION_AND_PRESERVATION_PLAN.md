# TORI Download Manager — Gate 38.0 SQLite Migration & Data Preservation Plan
## Additive Versioned Migrations · Explicit Governance of `13` Historical Orphans · Zero Production Mutation

- **Gate:** Gate 38.0 (`READ-ONLY AUDIT + DESIGN ONLY` — zero production DB writes!)
- **Live Production Database Baseline (Gate 37.13C Verified):**
  - Path: `%APPDATA%\tori-download-manager\tdm_storage.sqlite` (`journal_mode = wal`, `PRAGMA integrity_check = ok`, `PRAGMA user_version = 0`, `schema_migrations = 0` rows)
  - Protected Records: **`56` `downloads`** (`32` completed, `21` failed, `3` paused), **`531` `download_chunks`**, **`7` `engine_settings`**, **`3` `external_tools_registry`**, **`36` `format_metadata_cache`**, **`0` `external_tool_update_history`**
  - Protected Historical Orphans: **`13` pre-existing orphaned `download_chunks` rows** (`rowids: [104, 106, 108, 109, 111, 112, 114, 115, 117, 118, 202, 203, 204]`, privacy-safe SHA-256 fingerprint `587d73f4781454eeca7da30b9191c4fd4231a7f27bfde791eae266715c191c99`)
  - Protected Partial Payloads: **`21` `.tdm-part` files** (`11,975,202,428` B logical / `73,138,176` B NTFS allocated), backed up `100%` on `D:\TORI-PreUpgrade-Backup\Gate37_13A\20261127_175823Z\` (`d538c5bb...`).

---

## 1. Current `v1.0.9` Schema Audit (`crates/tdm-core/src/db/schema.rs` & `repo.rs`)

1. **Existing Tables (`7`):** `schema_migrations (version PK, applied_at)`, `downloads (22 columns)`, `download_chunks (8 columns, FK downloads(id) ON DELETE CASCADE)`, `engine_settings (key PK, value)`, `format_metadata_cache (8 columns)`, `external_tools_registry`, `external_tool_update_history`.
2. **Concrete `v1.0.9` Persistence Defects:**
   - `SCHEMA_VERSION = 1` is unused; `schema_migrations` has `0` rows; `PRAGMA user_version` is `0`; `schema.rs:115-122` runs 5 unchecked `let _ = conn.execute("ALTER TABLE ...")` statements.
   - `db/repo.rs:453-461` (`delete_job`) runs two un-transacted `DELETE` statements while ignoring chunk-delete errors and without awaiting active worker exit in `manager.rs:2259-2273`.
   - `Database` holds `Arc<Mutex<Connection>>` with `.lock().unwrap()` executed synchronously on Tokio async worker threads.

---

## 2. Explicit Governance Policy for the `13` Historical Orphaned `download_chunks` Rows

> [!IMPORTANT]
> **MANDATORY PRESERVATION POLICY (NON-NEGOTIABLE):**
> 1. **Root Cause Documented:** Historical deletions under `PRAGMA foreign_keys = 0` (prior to `v1.0.1` `75bb8d3` or external connections) removed `9` parent `downloads` rows without cascading to `13` child rows in `download_chunks`. None of the `13` rows are referenced by any live, paused, failed, or completed download.
> 2. **Exact Behavior During All V2 Migrations:** Migrations `v1 -> v2 -> v3` **MUST NEVER** delete, modify, rebuild (`CREATE TABLE ... AS SELECT` / `DROP TABLE download_chunks`), or auto-repair the `13` pre-existing orphaned rows!
> 3. **SQLite Safety Proof:** Strictly additive `ALTER TABLE ... ADD COLUMN` and `CREATE TABLE IF NOT EXISTS` statements with `PRAGMA foreign_keys = ON` do NOT validate or delete existing rows in `download_chunks`.
> 4. **Preventing NEW Orphans:** Fix `delete_job` in Gate 38.1 to await worker termination and wrap `DELETE FROM download_chunks` + `DELETE FROM downloads` in a single `IMMEDIATE` transaction (returning errors instead of `let _ = ...`), ensuring **0 new orphans** can ever be created while the `13` historical rows remain untouched (`fingerprint == 587d73f4...`).
> 5. **Future Optional Cleanup:** Only an explicitly owner-authorized separate maintenance utility (with fresh verified SQLite backup) may ever inspect or prune historical orphans — NEVER an automatic startup or migration hook.

---

## 3. Additive Versioned Migration Plan (`v1 -> v2 -> v3`)

All migrations run inside an explicit `BEGIN IMMEDIATE ... COMMIT` transaction guarded by `schema_migrations` AND synchronized `PRAGMA user_version`, with automatic pre-migration read-only backup snapshot (`tdm_storage.pre_v<N>.sqlite` inside data dir) before mutating schema!

### Migration `v1` — Baseline Stamp (Gate 38.1)
- **Idempotent check:** Inspects existing `downloads` columns via `PRAGMA table_info(downloads)` (replaces silent `let _ = ALTER TABLE ...`). Adds any genuinely missing `v1.0.9` columns only if absent.
- Records `INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (1, <utc>)` and sets `PRAGMA user_version = 1`.
- **Impact on existing `56` downloads & `13` orphans:** **`0` rows altered, `0` rows deleted.**

### Migration `v2` — Download System V2 Task Stage, Plan & Error Metadata (Gate 38.1 / 38.5)
- **Strictly Additive Columns on `downloads`** (every new column has `NULL` or safe default so existing `56` rows remain `100%` readable by both V2 and legacy `v1.0.9`!):
  ```sql
  ALTER TABLE downloads ADD COLUMN v2_stage TEXT;                 -- Maps NULL lazily from legacy `state`
  ALTER TABLE downloads ADD COLUMN task_plan_json TEXT;           -- Immutable TaskPlan JSON (NULL for v1.0.9 rows)
  ALTER TABLE downloads ADD COLUMN failure_info_json TEXT;        -- Structured FailureInfo JSON (NULL for v1.0.9 rows)
  ALTER TABLE downloads ADD COLUMN resume_policy TEXT;            -- 'byte_exact'|'segment_checkpoint'|'restart_only'
  ALTER TABLE downloads ADD COLUMN max_connections INTEGER;       -- Persisted per-task connection limit (1..=32)
  ALTER TABLE downloads ADD COLUMN collision_policy TEXT;         -- 'auto_rename'|'overwrite'|'fail'
  ALTER TABLE downloads ADD COLUMN temp_dir TEXT;                 -- Isolated per-task staging dir
  ALTER TABLE downloads ADD COLUMN progress_seq INTEGER NOT NULL DEFAULT 0;
  ```
- **Strictly Additive Table for Multi-Stage Processing & Audit Checkpoints:**
  ```sql
  CREATE TABLE IF NOT EXISTS task_processing_steps (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      download_id TEXT NOT NULL REFERENCES downloads(id) ON DELETE CASCADE,
      step_order INTEGER NOT NULL,
      step_kind TEXT NOT NULL,          -- 'mux'|'remux'|'audio_extract'|'subtitles'|'metadata'|'ffprobe_verify'|'atomic_publish'
      status TEXT NOT NULL,             -- 'pending'|'running'|'completed'|'failed'|'canceled'
      started_at TEXT,
      finished_at TEXT,
      error_message TEXT,
      UNIQUE(download_id, step_order)
  );
  CREATE INDEX IF NOT EXISTS idx_processing_steps_dl ON task_processing_steps(download_id);
  ```
- **Backward Readability & Historical Task Protection:**
  - Any legacy row with `v2_stage IS NULL` is lazily projected in Rust (`failed` -> `TaskStage::Failed`, `paused` -> `TaskStage::Paused`, `completed` -> `TaskStage::Completed`).
  - **Prohibition:** Historical failed tasks (`21` rows) are NEVER automatically re-interpreted as resumable V2 tasks or auto-retried on upgrade!
  - `schema_migrations` records `version = 2`, `PRAGMA user_version = 2`.

### Migration `v3` — Discovery Cache Versioning (Gate 38.2)
- **Additive Column on `format_metadata_cache`:**
  ```sql
  ALTER TABLE format_metadata_cache ADD COLUMN extractor_version TEXT;
  ALTER TABLE format_metadata_cache ADD COLUMN resource_kind TEXT;
  ```
- Invalidates only expired or mismatched `extractor_version` cache entries lazily on read; preserves all existing cache rows intact on migration.

---

## 4. Database Concurrency & Actor Offload (`PersistentTaskStore`)

- Replace direct `Arc<Mutex<Connection>>` `.lock().unwrap()` calls on Tokio async workers with a dedicated single-writer DB worker thread (or `tokio::task::spawn_blocking` helper with explicit `Result` lock-poison handling instead of `.unwrap()`), keeping WAL mode + `busy_timeout = 5000` + `synchronous = NORMAL`.
- Ensure all multi-statement mutations (`delete_job`, `reset_job_for_restart`, `save_chunks`, `split_chunk`, schema migrations) run inside explicit `BEGIN IMMEDIATE ... COMMIT` transactions.

---

## 5. Mandatory Migration Verification Matrix (Executed Strictly on Isolated Cloned DBs!)

Before ANY migration Gate (38.1, 38.2, 38.5, 38.9) can pass, run ALL 7 tests against a **cloned copy** of the verified Gate 37.13A standalone SQLite snapshot (`fc61c0c5...`) — **NEVER against live `%APPDATA%\tori-download-manager\tdm_storage.sqlite`!**

| # | Migration Test | Pass Criterion |
| :-: | :--- | :--- |
| **1** | **Integrity Check** | `PRAGMA integrity_check == "ok"` before and after migration |
| **2** | **Schema Compatibility** | All `7` existing tables + `1` new table + exact expected additive columns + `user_version == N` + `schema_migrations` rows present |
| **3** | **Existing-Row Preservation** | Exact `56` downloads (`32` comp / `21` fail / `3` paused), `531` chunks, `7` settings, `3` tools, `36` cache rows preserved byte-identical in all existing columns |
| **4** | **Historical `13`-Orphan Parity** | `PRAGMA foreign_key_check` returns exact `13` rows with SHA-256 fingerprint **`587d73f4781454eeca7da30b9191c4fd4231a7f27bfde791eae266715c191c99`** |
| **5** | **Migration Idempotency** | Re-running `initialize_database()` 3 consecutive times produces `0` errors, `0` duplicate `schema_migrations` entries, identical schema & counts |
| **6** | **Crash-During-Migration Simulation** | Inject mid-transaction error after partial `ALTER TABLE` -> verify SQLite rolls back cleanly to `user_version = N-1` with `PRAGMA integrity_check == "ok"` and zero half-migrated columns; subsequent retry succeeds cleanly |
| **7** | **Rollback / Downgrade Compatibility** | Re-open a `v2`-migrated cloned DB using the frozen `v1.0.9` binary (`af11fe2`) -> confirm `v1.0.9` reads all `56` downloads, `531` chunks, and `7` settings cleanly (SQLite ignores extra columns on `SELECT` of named columns; document exact `MANUAL_RECONCILIATION_REQUIRED` guard if new V2 tasks were created!) |
