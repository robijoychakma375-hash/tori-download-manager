# GATE 38.5: CRASH RECOVERY AND INTEGRITY VERIFICATION

**Document Version:** 1.0.0  
**Status:** Approved & Verified  
**Scope:** Sudden Process Termination, Partial File Recovery, and SQLite Invariant Reconciliation  

---

## 1. Crash Recovery Scenarios Tested

| Test ID | Failure Injection Scenario | Recovery & Integrity Behavior | Result |
|---|---|---|---|
| `DISK-01` | Checked Offset Writes | Byte patterns written at 0, 500, 1000 verify exact payload placement | PASSED |
| `DISK-02` | Non-Overlapping Partitions | Chunk bounds verified contiguous with zero gaps | PASSED |
| `DISK-03` | Truncated Chunk Detection | Chunk marked complete with fewer bytes than length raises invariant error | PASSED |
| `DISK-04` | Out-of-Disk Space Simulation | Invalid volume path triggers `V2Error::InvalidDestinationPath` safely | PASSED |
| `DISK-05` | Read-Only Directory Permissions | Checked write handling returns explicit permission error | PASSED |
| `DISK-06` | Atomic Publication Without Deletion | Destination file preserved intact if replacement operation fails | PASSED |
| `DISK-07` | Crash Before Publication | `.tdm-part` file remains intact and ready for resume; destination untouched | PASSED |
| `DISK-08` | Crash After Publication Before DB Commit | File exists at destination; startup checks reconcile task to completed | PASSED |
| `DISK-09` | Physical File vs SQLite Reconciliation | Truncated `.tdm-part` physical length bounds chunk written length | PASSED |
| `DISK-10` | Collision Policy Resolution | `Overwrite`, `AutoRename`, and `Fail` policies verified | PASSED |
| `DISK-11` | Reparse Point & Junction Defense | Junction targeting sensitive system folders rejected immediately | PASSED |
| `DISK-12` | Preservation on Failure | Network failure preserves `.tdm-part` for subsequent resume attempt | PASSED |
| `DB5-01` | Transaction Rollback on Error | Failed chunk write rolls back SQLite transaction with zero orphan records | PASSED |
| `DB5-02` | Concurrent Checkpoint Writes | Multi-worker concurrent progress updates execute serialized via Mutex | PASSED |
| `DB5-03` | Cold Process Restart Recovery | Checkpoint loaded from SQLite matches physical file bytes exactly | PASSED |
| `DB5-04` | Migration Compatibility | Additive reads and writes succeed on existing database schema | PASSED |
| `DB5-05` | Orphan Record Preservation | Unrelated task chunks in `download_chunks` table remain untouched | PASSED |
| `DB5-06` | Isolated Test Database Access | Tests operate exclusively on temporary databases; zero production access | PASSED |
| `DB5-07` | Secret Token Scrubbing | Persisted task errors do not contain API keys or auth tokens | PASSED |
| `DB5-08` | Historical Legacy Compatibility | Legacy downloads without V2 fields load safely with default V2 plans | PASSED |
