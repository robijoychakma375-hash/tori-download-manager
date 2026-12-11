# GATE 38.5: DURABLE FILE WRITER AND CHECKPOINTS

**Document Version:** 1.0.0  
**Status:** Approved & Verified  
**Scope:** Sparse Preallocation, Checked Offset Writes, Crash Reconciliation, and Atomic Publication  

---

## 1. Durable File Writer (`DurableFileWriter`)

The file I/O layer handles writing directly into sparse `.tdm-part` files:
1. **Preallocation & Bounds Checking:** When `total_bytes` is known, the writer ensures destination capacity and verifies write offsets against `start_byte` and `total_bytes`.
2. **Checked Offset Writes:** `write_at(offset, buf)` uses Windows file seeking and synchronous unbuffered/buffered writes, preventing out-of-order byte overwriting.
3. **Flushing & Crash Durability:** `sync()` executes `File::sync_data` or OS-level `FlushFileBuffers`, ensuring written sectors are committed to physical non-volatile storage before SQLite chunk progress is acknowledged.

---

## 2. Windows Atomic Publication via `MoveFileExW`

A critical design enhancement in Gate 38.5 is eliminating dangerous "delete existing file, then rename part file" publication logic:
- If a system crash or power outage occurs after deletion but before rename, the user loses their existing file and the download remains unfinished.
- TORI utilizes the native Win32 `MoveFileExW` API with flags:
  - `MOVEFILE_REPLACE_EXISTING` (0x1): Atomically replaces destination file in a single OS kernel transaction.
  - `MOVEFILE_COPY_ALLOWED` (0x2): Enables fallback across filesystem volume boundaries if necessary.
  - `MOVEFILE_WRITE_THROUGH` (0x8): Guarantees the commit is written through to disk cache.

### Collision Policies
- **`Overwrite`:** Invokes `MoveFileExW` with `MOVEFILE_REPLACE_EXISTING`.
- **`AutoRename`:** Inspects target directory and generates deterministic non-conflicting names: `name (1).ext`, `name (2).ext` before atomic publication.
- **`Fail`:** Fails safely if destination exists without modifying or overwriting target data.

---

## 3. SQLite Checkpointing Without Migrations

To protect production database stability, Gate 38.5 performs all checkpoint persistence within the existing SQLite schema:
- **`downloads` Table:** Updates `run_id`, `state`, `downloaded_bytes`, `total_bytes`.
- **`download_chunks` Table:** Stores `chunk_index`, `start_byte`, `end_byte`, `written_bytes`, and `is_complete`.
- **Atomic Transactions:** Checkpoint updates execute within an explicit `BEGIN TRANSACTION ... COMMIT` block. If an error occurs, the transaction rolls back cleanly, maintaining 100% database consistency.
- **Physical Reconciliation:** On startup, the engine queries SQLite chunk states and verifies them against the physical file length of `.tdm-part` on disk. If disk length is less than recorded bytes (e.g. abrupt power cut during write), the chunk written length is safely truncated to the verified physical bytes.
