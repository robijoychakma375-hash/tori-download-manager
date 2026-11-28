# TORI DOWNLOAD MANAGER — ARCHITECTURE SPECIFICATION
## Hardened Atomic Publication & Collision Safety

**DOCUMENT IDENTIFIER:** TORI-GATE-38-6-ARCH-005  
**MODULE:** `crates/tdm-core/src/v2/processing/finalize.rs`  
**SUBSYSTEM:** Atomic Filesystem Publication, Cross-Volume Copy-Verify-Swap & Symlink Defense  

---

### 1. Threat Model & Publication Hazards

Desktop download managers face severe data corruption risks during file publication:
1. **Destructive Partial Overwrites:** The standard Win32 `MoveFileExW` API with `MOVEFILE_COPY_ALLOWED` permits non-atomic cross-volume copying. If the copy is interrupted by power loss or a crash, an existing file at the destination is destroyed and replaced with a corrupt partial file.
2. **Symlink / Reparse Point Attacks:** Malicious actors or corrupted directories can point symlinks to sensitive system files. Unchecked moves can overwrite system files or follow directory junctions.
3. **Name Collisions:** When the destination file already exists, arbitrary overwrites can destroy user data unless authorized by explicit collision policies.

---

### 2. Same-Volume Atomic Publication

When the staging directory and target directory reside on the same filesystem volume:

```
[ Staging File ] ──(MoveFileExW: REPLACE_EXISTING | WRITE_THROUGH)──> [ Target File ]
                   (Single NTFS directory entry swap - 100% Atomic)
```

#### 2.1 Strict Windows API Flags
`SafeFinalizer::same_volume_atomic_rename` invokes Win32 `MoveFileExW` with:
- `MOVEFILE_REPLACE_EXISTING` (0x01)
- `MOVEFILE_WRITE_THROUGH` (0x08)
- **STRICTLY ZERO** `MOVEFILE_COPY_ALLOWED` (0x02)

Because `MOVEFILE_COPY_ALLOWED` is completely omitted, `MoveFileExW` is guaranteed to succeed ONLY if the move can be executed as a single, atomic directory entry transaction within NTFS. If a cross-volume move is attempted with these flags, the kernel returns `ERROR_NOT_SAME_DEVICE` (0x11), which is safely caught and handled.

---

### 3. Cross-Volume Copy-Verify-Swap Protocol

When staging and destination reside on different drives (e.g. staging on `C:\` and user library on `F:\`), true hardware-level atomic moves are impossible. `SafeFinalizer` implements a crash-resilient 4-stage protocol:

```
Stage 1: Staging Source (Vol C:) ──(Copy 64KB Chunks)──> Temp Staging (Vol F: dest.tmp.<uuid>)
Stage 2: Flush to Hardware via File::sync_all()
Stage 3: Byte-Length Verification (source.len() == dest_tmp.len())
Stage 4: Same-Volume Atomic Move (dest.tmp.<uuid> ──MoveFileExW──> dest)
Stage 5: Cleanup initial source file on Vol C:
```

#### 3.1 Protection Guarantee
At no point during copying is the real destination file (`dest`) touched or truncated. If power is lost during Stage 1, only the temporary staging file `dest.tmp.<uuid>` is left behind, which is easily cleaned up on the next startup. The user's original destination file remains completely unharmed.

---

### 4. Collision Policies (`CollisionPolicy`)

When the destination target file exists, `SafeFinalizer` applies the configured policy:

| Policy | Behavior | Implementation |
|---|---|---|
| `Overwrite` | Replaces existing file | Passes `MOVEFILE_REPLACE_EXISTING` |
| `AutoRename` | Appends incremental suffix | Generates `file (1).ext`, `file (2).ext` up to 10,000 |
| `Fail` | Aborts publication | Returns `V2Error::FileAlreadyExists` without writing |

---

### 5. Symlink & Reparse Point Protection

Before performing any filesystem operations, `SafeFinalizer::verify_not_symlink_or_reparse` queries file attributes via `GetFileAttributesW`.
- If `FILE_ATTRIBUTE_REPARSE_POINT` (0x400) is present, publication is rejected with `V2Error::SecurityViolation`.
- This prevents symlink redirection, directory traversal, and privilege escalation vulnerabilities.
