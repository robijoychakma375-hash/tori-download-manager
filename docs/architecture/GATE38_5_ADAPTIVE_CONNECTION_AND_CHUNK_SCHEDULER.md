# GATE 38.5: ADAPTIVE CONNECTION AND CHUNK SCHEDULER

**Document Version:** 1.0.0  
**Status:** Approved & Verified  
**Scope:** Concurrency Governance, Straggler Work Stealing, and Byte Invariant Accounting  

---

## 1. Concurrency Governor & Budget Allocation

The `ConcurrencyGovernor` enforces system-wide and per-host connection ceilings to maintain optimal throughput without overwhelming the host OS network stack or triggering server-side IP rate limiting.

### Budget Invariants:
1. **User Setting Bounds:** Respects `user_max_connections` (configured via Gate 38.4 UI slider, default 1..16).
2. **Host-Level Concurrency Cap:** Maximum of 8 connections to any single domain/IP by default (`MAX_CONCURRENT_PER_HOST`).
3. **Global Concurrency Cap:** Global semaphore bounded to 32 active connections across all tasks (`MAX_CONCURRENT_GLOBAL`).
4. **Small File Single-Stream Containment:** Files smaller than 2 MiB, or responses lacking Content-Length, are automatically constrained to a single stream (`concurrency = 1`), preventing wasteful socket overhead.

---

## 2. Dynamic Straggler Work Stealing

In multi-connection HTTP downloads, network variances or slow TCP windows can cause one chunk worker to straggle while other workers have completed their segments.

TORI's `ChunkScheduler::try_steal_work` provides lock-free, race-safe work stealing:
1. **Donor Selection:** Identifies the incomplete chunk with the largest remaining byte budget (`remaining >= min_split_size`).
2. **Atomic Invariant Check:** Verifies `split_start > donor.start_byte + donor.written_bytes`. This guarantees that already committed bytes are never reassigned.
3. **Safe Truncation:** Shrinks the donor's `end_byte` to `split_start - 1`.
4. **New Chunk Allocation:** Spawns a new contiguous chunk covering `split_start..=old_end` and assigns it to an idle worker.
5. **Zero Duplicate Commitment:** Because chunk boundaries are mutually exclusive and contiguous, duplicate downloading of bytes is mathematically prevented.

---

## 3. Contiguous Chunk Invariant Validation

Before any download begins or resumes from SQLite, `ChunkScheduler::validate_chunk_invariants` validates:
- First chunk starts at byte 0.
- For all adjacent chunks: `chunk[i].end_byte + 1 == chunk[i+1].start_byte`.
- Zero gaps, zero overlaps.
- For all complete chunks: `chunk.is_complete == true` requires `chunk.written_bytes == (chunk.end_byte - chunk.start_byte + 1)`.
- If `total_bytes` is known: `last_chunk.end_byte + 1 == total_bytes`.
