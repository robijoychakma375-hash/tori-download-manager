# TORI DOWNLOAD MANAGER — ARCHITECTURE SPECIFICATION
## Processing Checkpoint, Step Auditing & Crash Recovery

**DOCUMENT IDENTIFIER:** TORI-GATE-38-6-ARCH-004  
**MODULE:** `crates/tdm-core/src/v2/processing/checkpoint.rs`  
**SUBSYSTEM:** Multi-Step Pipeline Lifecycle, SQLite Persistence & Idempotency  

---

### 1. Architectural Mission

A multi-stage post-download pipeline (Processing -> Verifying -> Finalizing) must maintain continuous observability and crash resiliency:
- If a machine loses power or TORI is restarted midway through video remuxing, the system must know exactly which step was running.
- Incomplete staging files must be cleaned up without corrupting the production database.
- Retrying a failed processing step must be fully idempotent without creating duplicate database rows or conflicting file names.

---

### 2. Database Schema: `task_processing_steps`

Gate 38.1 introduced the additive SQLite migration for processing steps:

```sql
CREATE TABLE IF NOT EXISTS task_processing_steps (
    download_id TEXT NOT NULL REFERENCES downloads(id) ON DELETE CASCADE,
    step_order INTEGER NOT NULL,
    step_kind TEXT NOT NULL,
    status TEXT NOT NULL,
    started_at TEXT,
    finished_at TEXT,
    error_message TEXT,
    PRIMARY KEY (download_id, step_order)
);
```

#### 2.1 Standard Step Ordering

| Step Order | Step Kind | Description | Failure Rollback Action |
|:---:|---|---|---|
| 1 | `processing` | FFmpeg stream muxing or audio extraction | Delete staging output file |
| 2 | `verifying` | FFprobe structural & codec inspection | Delete unverified staging output |
| 3 | `finalizing` | SafeFinalizer atomic publication to target | Clean destination staging temporary |

---

### 3. Step Audit Recorder (`ProcessingAuditRecorder`)

The `ProcessingAuditRecorder` wraps database transactions with idempotent update semantics:

#### 3.1 Step Inception (`start_step`)
When a step begins, `start_step` inserts a `running` record. If a previous run failed on this step, the row is updated idempotently:

```sql
INSERT INTO task_processing_steps (download_id, step_order, step_kind, status, started_at, finished_at, error_message)
VALUES (?1, ?2, ?3, 'running', ?4, NULL, NULL)
ON CONFLICT(download_id, step_order) DO UPDATE SET
    status = 'running',
    started_at = excluded.started_at,
    finished_at = NULL,
    error_message = NULL;
```

#### 3.2 Step Completion (`complete_step`)
Marks `status = 'completed'` and records `finished_at = Utc::now()`.

#### 3.3 Step Failure (`fail_step`)
Marks `status = 'failed'`, records `finished_at = Utc::now()`, and stores the truncated diagnostic tail (`error_message`).

---

### 4. Recovery Invariants & Crash Safety

1. **Database Foreign Key Integrity:** All records in `task_processing_steps` are bound to parent `downloads(id)` with `ON DELETE CASCADE`. Removing a download task automatically purges all audit history.
2. **Crash-Safe Reconciliation:** Upon restart, any task in `TaskStage::Processing`, `Verifying`, or `Finalizing` is reconciled via `reconcile_after_crash()`. Because staging files are isolated in temporary workspaces, stale staging files are swept without affecting finished downloads.
3. **Run ID Fencing:** Retrying a failed task increments `RunId`, ensuring any lingering background threads from the previous attempt are permanently ignored.
