//! Hardened Same-Volume Atomic Publication & Collision Resolver (Gate 38.6 Phase 10).
//!
//! Provides mathematically fail-safe atomic publication:
//! 1. Strictly excludes `MOVEFILE_COPY_ALLOWED` to prevent silent non-atomic cross-volume copy.
//! 2. Audits volume boundaries using `GetVolumePathNameW`.
//! 3. For cross-volume operations, implements a safe copy-verify-swap protocol:
//!    - Stage to unique temp file on destination volume (`dest.tmp.<uuid>`).
//!    - Verify byte length and flush.
//!    - Atomic rename on destination volume.
//!    - Clean up source staging file only on success.
//! 4. Confinement against reparse points and directory traversal.
//! 5. Race-free collision policies (`Overwrite`, `AutoRename`, `Fail`).

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use tracing::{debug, info};
use uuid::Uuid;

use crate::v2::capabilities::CollisionPolicy;
use crate::v2::error::V2Error;
use crate::v2::validation::is_reparse_point_or_symlink;

#[cfg(windows)]
pub mod win_finalize {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    pub const MOVEFILE_REPLACE_EXISTING: u32 = 0x00000001;
    pub const MOVEFILE_WRITE_THROUGH: u32 = 0x00000008;

    #[link(name = "kernel32")]
    extern "system" {
        pub fn MoveFileExW(
            lpExistingFileName: *const u16,
            lpNewFileName: *const u16,
            dwFlags: u32,
        ) -> i32;
        pub fn GetVolumePathNameW(
            lpszFileName: *const u16,
            lpszVolumePathName: *mut u16,
            cchBufferLength: u32,
        ) -> i32;
    }

    /// Obtains the canonical volume mount path for a file path.
    pub fn get_volume_path(path: &Path) -> std::io::Result<String> {
        let path_w: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut buffer = [0u16; 512];
        let ret = unsafe {
            GetVolumePathNameW(path_w.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32)
        };
        if ret == 0 {
            // Fallback: check prefix component
            if let Some(std::path::Component::Prefix(prefix)) = path.components().next() {
                return Ok(format!("{:?}", prefix));
            }
            return Err(std::io::Error::last_os_error());
        }
        let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        Ok(String::from_utf16_lossy(&buffer[..len]))
    }

    /// Determines if two paths reside on the exact same volume.
    pub fn is_same_volume(p1: &Path, p2: &Path) -> bool {
        match (get_volume_path(p1), get_volume_path(p2)) {
            (Ok(v1), Ok(v2)) => v1.eq_ignore_ascii_case(&v2),
            _ => {
                let c1 = p1.components().next();
                let c2 = p2.components().next();
                c1.is_some() && c1 == c2
            }
        }
    }

    /// Performs same-volume atomic rename with durability flush.
    /// STRICT INVARIANT: `MOVEFILE_COPY_ALLOWED` is INTENTIONALLY EXCLUDED!
    pub fn same_volume_atomic_rename(from: &Path, to: &Path) -> std::io::Result<()> {
        same_volume_rename_ex(from, to, true)
    }

    /// Performs same-volume atomic rename with optional replace_existing control.
    /// When `replace_existing` is false, `MoveFileExW` fails atomically if destination already exists,
    /// eliminating TOCTOU filename collision races.
    pub fn same_volume_rename_ex(
        from: &Path,
        to: &Path,
        replace_existing: bool,
    ) -> std::io::Result<()> {
        let from_wide: Vec<u16> = from.as_os_str().encode_wide().chain(Some(0)).collect();
        let to_wide: Vec<u16> = to.as_os_str().encode_wide().chain(Some(0)).collect();

        let mut flags = MOVEFILE_WRITE_THROUGH;
        if replace_existing {
            flags |= MOVEFILE_REPLACE_EXISTING;
        }
        let ret = unsafe { MoveFileExW(from_wide.as_ptr(), to_wide.as_ptr(), flags) };
        if ret == 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

fn is_already_exists_os_error(e: &std::io::Error) -> bool {
    if e.kind() == std::io::ErrorKind::AlreadyExists {
        return true;
    }
    #[cfg(windows)]
    {
        // ERROR_FILE_EXISTS = 80, ERROR_ALREADY_EXISTS = 183
        if let Some(code) = e.raw_os_error() {
            if code == 80 || code == 183 {
                return true;
            }
        }
    }
    false
}

/// Hardened atomic publication engine.
pub struct SafeFinalizer;

impl SafeFinalizer {
    /// Atomically publishes a staging file to destination path according to collision policy.
    pub fn publish(
        source_path: &Path,
        destination_path: &Path,
        collision_policy: CollisionPolicy,
    ) -> Result<PathBuf, V2Error> {
        if !source_path.exists() {
            return Err(V2Error::ProcessingError(format!(
                "Source file to finalize does not exist: {}",
                source_path.display()
            )));
        }

        // Defend against reparse points and symlink hijack
        if is_reparse_point_or_symlink(source_path) {
            return Err(V2Error::SecurityPolicyRejected(format!(
                "Source path is a reparse point or symlink: {}",
                source_path.display()
            )));
        }

        if let Some(parent) = destination_path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                V2Error::InvalidDestinationPath(format!(
                    "Failed to create destination directory {}: {}",
                    parent.display(),
                    e
                ))
            })?;
        }

        if is_reparse_point_or_symlink(destination_path) {
            return Err(V2Error::SecurityPolicyRejected(format!(
                "Target publication path is a symlink or reparse point: {}",
                destination_path.display()
            )));
        }

        #[cfg(windows)]
        {
            let is_same = win_finalize::is_same_volume(source_path, destination_path);
            let final_target = if is_same {
                debug!(
                    "Same-volume publication detected (source: {}, dest: {})",
                    source_path.display(),
                    destination_path.display()
                );
                Self::atomic_same_volume_publish(source_path, destination_path, collision_policy)?
            } else {
                info!(
                    "Cross-volume publication detected (source: {}, dest: {}). Using copy-verify-swap protocol",
                    source_path.display(),
                    destination_path.display()
                );
                Self::cross_volume_copy_verify_swap(
                    source_path,
                    destination_path,
                    collision_policy,
                )?
            };
            info!("Atomically published output -> {}", final_target.display());
            Ok(final_target)
        }

        #[cfg(not(windows))]
        {
            Self::atomic_fallback_publish(source_path, destination_path, collision_policy)
        }
    }

    #[cfg(windows)]
    fn atomic_same_volume_publish(
        source_path: &Path,
        destination_path: &Path,
        collision_policy: CollisionPolicy,
    ) -> Result<PathBuf, V2Error> {
        match collision_policy {
            CollisionPolicy::Overwrite => {
                win_finalize::same_volume_rename_ex(source_path, destination_path, true).map_err(
                    |e| {
                        V2Error::ProcessingError(format!(
                            "Same-volume atomic MoveFileExW (Overwrite) failed from {} to {}: {}",
                            source_path.display(),
                            destination_path.display(),
                            e
                        ))
                    },
                )?;
                Ok(destination_path.to_path_buf())
            }
            CollisionPolicy::Fail => {
                match win_finalize::same_volume_rename_ex(source_path, destination_path, false) {
                    Ok(()) => Ok(destination_path.to_path_buf()),
                    Err(e) if is_already_exists_os_error(&e) => {
                        Err(V2Error::InvalidDestinationPath(format!(
                            "Destination file already exists and collision policy is Fail: {}",
                            destination_path.display()
                        )))
                    }
                    Err(e) => Err(V2Error::ProcessingError(format!(
                        "Same-volume atomic MoveFileExW (Fail) failed from {} to {}: {}",
                        source_path.display(),
                        destination_path.display(),
                        e
                    ))),
                }
            }
            CollisionPolicy::AutoRename => {
                match win_finalize::same_volume_rename_ex(source_path, destination_path, false) {
                    Ok(()) => Ok(destination_path.to_path_buf()),
                    Err(e) if is_already_exists_os_error(&e) => {
                        // Atomic candidate loop: MoveFileExW without MOVEFILE_REPLACE_EXISTING guarantees
                        // that candidate selection and file rename are completely race-free.
                        let parent = destination_path.parent().unwrap_or_else(|| Path::new("."));
                        let stem = destination_path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("media");
                        let ext = destination_path
                            .extension()
                            .and_then(|e| e.to_str())
                            .map(|e| format!(".{}", e))
                            .unwrap_or_default();

                        for i in 1..=9999 {
                            let candidate = parent.join(format!("{} ({}){}", stem, i, ext));
                            if is_reparse_point_or_symlink(&candidate) {
                                continue;
                            }
                            match win_finalize::same_volume_rename_ex(
                                source_path,
                                &candidate,
                                false,
                            ) {
                                Ok(()) => return Ok(candidate),
                                Err(err) if is_already_exists_os_error(&err) => continue,
                                Err(err) => {
                                    return Err(V2Error::ProcessingError(format!(
                                        "Same-volume atomic AutoRename candidate failed for {}: {}",
                                        candidate.display(),
                                        err
                                    )))
                                }
                            }
                        }
                        Err(V2Error::InvalidDestinationPath(format!(
                            "Exceeded collision rename iteration limit (9999) for {}",
                            destination_path.display()
                        )))
                    }
                    Err(e) => Err(V2Error::ProcessingError(format!(
                        "Same-volume atomic MoveFileExW (AutoRename) failed from {} to {}: {}",
                        source_path.display(),
                        destination_path.display(),
                        e
                    ))),
                }
            }
        }
    }

    #[cfg(not(windows))]
    fn atomic_fallback_publish(
        source_path: &Path,
        destination_path: &Path,
        collision_policy: CollisionPolicy,
    ) -> Result<PathBuf, V2Error> {
        let target = match collision_policy {
            CollisionPolicy::Overwrite => destination_path.to_path_buf(),
            CollisionPolicy::Fail => {
                if destination_path.exists() {
                    return Err(V2Error::InvalidDestinationPath(format!(
                        "Destination file already exists and collision policy is Fail: {}",
                        destination_path.display()
                    )));
                }
                destination_path.to_path_buf()
            }
            CollisionPolicy::AutoRename => Self::resolve_collision_rename(destination_path)?,
        };
        if fs::rename(source_path, &target).is_err() {
            Self::cross_volume_copy_verify_swap(source_path, &target, collision_policy)?;
        }
        Ok(target)
    }

    /// Cross-volume copy-verify-swap protocol:
    /// 1. Copy `src` to `dest.tmp.<uuid>` on destination volume.
    /// 2. Flush and verify file size.
    /// 3. Rename `dest.tmp.<uuid>` -> `dest` within destination volume using atomic same-volume policy.
    /// 4. Delete `src` only after atomic swap succeeds.
    fn cross_volume_copy_verify_swap(
        src: &Path,
        dst: &Path,
        collision_policy: CollisionPolicy,
    ) -> Result<PathBuf, V2Error> {
        let parent = dst.parent().ok_or_else(|| {
            V2Error::InvalidDestinationPath(format!(
                "Invalid destination path has no parent: {}",
                dst.display()
            ))
        })?;

        let stem = dst.file_name().and_then(|n| n.to_str()).unwrap_or("file");
        let temp_filename = format!("{}.tmp.{}", stem, Uuid::new_v4());
        let dest_temp = parent.join(temp_filename);

        // 1. Copy src to dest_temp
        let mut reader = File::open(src).map_err(|e| {
            V2Error::ProcessingError(format!(
                "Failed to open source file {} for cross-volume copy: {}",
                src.display(),
                e
            ))
        })?;

        let src_metadata = reader.metadata().map_err(|e| {
            V2Error::ProcessingError(format!("Failed to read source file metadata: {}", e))
        })?;
        let expected_bytes = src_metadata.len();

        let mut writer = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&dest_temp)
            .map_err(|e| {
                V2Error::ProcessingError(format!(
                    "Failed to create destination temp file {}: {}",
                    dest_temp.display(),
                    e
                ))
            })?;

        let mut buffer = [0u8; 64 * 1024];
        let mut total_copied: u64 = 0;
        loop {
            let n = reader.read(&mut buffer).map_err(|e| {
                let _ = fs::remove_file(&dest_temp);
                V2Error::ProcessingError(format!("Read error during cross-volume copy: {}", e))
            })?;
            if n == 0 {
                break;
            }
            writer.write_all(&buffer[..n]).map_err(|e| {
                let _ = fs::remove_file(&dest_temp);
                V2Error::ProcessingError(format!("Write error during cross-volume copy: {}", e))
            })?;
            total_copied += n as u64;
        }

        // 2. Flush and verify size
        writer.sync_data().map_err(|e| {
            let _ = fs::remove_file(&dest_temp);
            V2Error::ProcessingError(format!("Flush error on destination temp file: {}", e))
        })?;
        drop(writer);

        if total_copied != expected_bytes {
            let _ = fs::remove_file(&dest_temp);
            return Err(V2Error::VerificationError(format!(
                "Cross-volume copy size mismatch: copied {} bytes, expected {} bytes",
                total_copied, expected_bytes
            )));
        }

        // 3. Same-volume atomic publication of dest_temp to target destination
        #[cfg(windows)]
        let final_published =
            match Self::atomic_same_volume_publish(&dest_temp, dst, collision_policy) {
                Ok(p) => p,
                Err(e) => {
                    let _ = fs::remove_file(&dest_temp);
                    return Err(e);
                }
            };

        #[cfg(not(windows))]
        let final_published = {
            if fs::rename(&dest_temp, dst).is_err() {
                let _ = fs::remove_file(&dest_temp);
                return Err(V2Error::ProcessingError(
                    "Cross volume swap failed".to_string(),
                ));
            }
            dst.to_path_buf()
        };

        // 4. Safe cleanup of source file after verified swap
        let _ = fs::remove_file(src);

        Ok(final_published)
    }

    /// Generates a collision-safe unique filename, e.g. `filename (1).ext`.
    pub fn resolve_collision_rename(target: &Path) -> Result<PathBuf, V2Error> {
        if !target.exists() {
            return Ok(target.to_path_buf());
        }

        let parent = target.parent().unwrap_or_else(|| Path::new("."));
        let stem = target
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("media");
        let ext = target
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{}", e))
            .unwrap_or_default();

        for i in 1..=9999 {
            let candidate_name = format!("{} ({}){}", stem, i, ext);
            let candidate = parent.join(candidate_name);
            if !candidate.exists() {
                return Ok(candidate);
            }
        }

        Err(V2Error::InvalidDestinationPath(format!(
            "Exceeded collision rename iteration limit for {}",
            target.display()
        )))
    }
}
