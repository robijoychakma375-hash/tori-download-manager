# GATE 38.2 — SQLITE METADATA CACHE V3 MIGRATION REPORT

## 1. Schema Evolution (`v2 -> v3`)

Implemented in `crates/tdm-core/src/db/migrations.rs` (`LATEST_SCHEMA_VERSION = 3`) using Gate 38.1's atomic `BEGIN IMMEDIATE` migration engine, consistent `VACUUM INTO` pre-migration snapshotting, and fail-closed schema validation.

### Strictly Additive `format_metadata_cache` Columns & Index

| Column / Object | DDL Definition | Compatibility with Historical Rows |
|---|---|---|
| `extractor_version` | `TEXT` (nullable) | Existing rows default to `NULL` without rewriting rows |
| `resource_kind` | `TEXT` (nullable) | Existing rows default to `NULL` without rewriting rows |
| `auth_scope` | `TEXT NOT NULL DEFAULT 'public'` | Existing rows cleanly assume `'public'` |
| `discovery_options_hash` | `TEXT` (nullable) | Existing rows default to `NULL` |
| `idx_format_cache_kind_ver` | `INDEX ON format_metadata_cache(resource_kind, extractor_version, auth_scope)` | Accelerates v3 invalidation & scope lookups |

- Zero table rebuilds (`ALTER TABLE ADD COLUMN` only).
- Zero historical cache rows deleted during upgrade (`36/36` preserved in `DB3-06` and disposable clone drill).
- Zero mutations to `downloads`, `download_chunks`, `engine_settings`, or `external_tools_registry`.
- Zero deletion or modification of the 13 historical orphaned `download_chunks` rows.

---

## 2. Canonical Cache Key, TTL Policy & Invalidation (`crates/tdm-core/src/db/repo.rs` & `v2/discovery.rs`)

### Canonical Cache Key (`compute_cache_key_v3`)
`v3:{resource_kind}:{platform}:{external_id_or_url_sha24}:{options_hash_16}:{auth_scope}`

- Never stores raw cookies, tokens, or signed query strings (`AuthScope::ScopedHash` hashes any scope identifier to a 16-hex tag AND returns `TTL = 0`).
- Resource-kind scoping prevents a cached playlist from masquerading as a single video (`DB3-10`).

### TTL Policy by Resource Category (`cache_ttl_secs`)

| Resource Kind / State | Auth Scope | TTL (seconds) | Persisted to SQLite? |
|---|---|---:|---|
| `SingleVideo` / `AudioResource` (VOD / Ended-with-recording) | `Public` | `900` (15 min) | Yes |
| `DirectFile` | `Public` | `300` (5 min) | Yes |
| `Playlist` (bounded finite preview) | `Public` | `300` (5 min) | Yes |
| `HlsStream` / `DashStream` (VOD / Static only) | `Public` | `180` (3 min) | Yes |
| `LiveStream` (`LiveNow` or `Upcoming`) | Any | `0` | **Never** (`DB3-10`) |
| `DynamicMixRadio` | Any | `0` | **Never** (`DB3-10`) |
| Any resource | `ScopedHash(_)` | `0` | **Never cached globally** (`DB3-10`) |

### Invalidation & Integrity Controls
- **Expiration (`DB3-08`):** `now >= expires_at` lazily evicts the entry and returns `CacheV3LookupResult::ExpiredEvicted`.
- **Extractor-Version Invalidation (`DB3-09`):** If caller passes `expected_extractor_version` and stored `extractor_version` differs, entry is evicted and returns `CacheV3LookupResult::VersionInvalidated`, triggering fresh extraction.
- **Corrupt JSON Recovery (`DB3-11`):** Invalid JSON stored in `metadata_json` is safely evicted without crashing (`CacheV3LookupResult::CorruptEvicted`).
- **Bounded Capacity (`Phase 17 #11`):** Atomic LRU pruning enforces `<= MAX_CACHE_ENTRIES (500)` ordered by `last_accessed_at ASC`.
- **SQL Injection Safety (`DB3-12`):** Strictly parameterized SQL across all reads and writes.

---

## 3. Disposable Cloned-Database Verification (`v0 -> v1 -> v2 -> v3`)

Executed `db3_external_clone_v0_to_v3_migration_verification` against an ephemeral `%TEMP%` copy of the verified Gate 37.13A backup (`D:\TORI-PreUpgrade-Backup\Gate37_13A\20261127_175823Z\sqlite\tdm_storage.sqlite`, read-only source, deleted immediately after test):

| Metric | Pre-Migration (`v0`) | Post-Migration (`v3`) | Parity |
|---|---:|---:|---|
| `PRAGMA user_version` | `0` | `3` | Expected (`[1, 2, 3]`) |
| `PRAGMA integrity_check` | `ok` | `ok` | PASS |
| Verified `VACUUM INTO` snapshot created | — | `true` | PASS |
| 2nd & 3rd startup `applied_versions` | — | `[]`, `[]` | 3× Idempotent PASS |
| `downloads` total (comp / fail / paused) | `56` (`32` / `21` / `3`) | `56` (`32` / `21` / `3`) | 100% Preserved |
| `download_chunks` total | `531` | `531` | 100% Preserved |
| `engine_settings` | `7` | `7` | 100% Preserved |
| `external_tools_registry` | `3` | `3` | 100% Preserved |
| `format_metadata_cache` | `36` | `36` | 100% Preserved |
| Historical orphaned `download_chunks` | `13` (`[104, 106, 108, 109, 111, 112, 114, 115, 117, 118, 202, 203, 204]`) | `13` (`[104, 106, 108, 109, 111, 112, 114, 115, 117, 118, 202, 203, 204]`) | 100% Preserved |
| `fk_check_sha256` | `7c67dab7731f830b2e6199418bd563714fa0eae58bf4661884869eaf11fceddf` | `7c67dab7731f830b2e6199418bd563714fa0eae58bf4661884869eaf11fceddf` | Byte-Identical |
| `logical_orphan_sha256` (all 7 columns) | `fee4d1d5d9792c70503d46569ad7b1e20e9c9543a8120ed9d32195d405e1b76a` | `fee4d1d5d9792c70503d46569ad7b1e20e9c9543a8120ed9d32195d405e1b76a` | Byte-Identical |

### Rollback & Failure Injection (`DB3-05`)
- `MigrationOptions { fail_after_version_ddl_for_test: Some(3), .. }` rolled back cleanly to `user_version = 2` with zero half-added v3 columns (`extractor_version` & `resource_kind` absent), followed by clean recovery to `user_version = 3` using a non-overwriting timestamped snapshot.

### Production Database Protection
- Production `%APPDATA%\tori-download-manager\tdm_storage.sqlite` was NEVER opened for writing (`forbid_production_appdata: true` default guard). Independent read-only audit confirms live `PRAGMA user_version = 0`.
