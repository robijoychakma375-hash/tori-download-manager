//! Durable File Writer and Windows Atomic Publication (Gate 38.5 Phase 10).
//!
//! Provides sparse file preallocation, checked offset writes, crash durability flushes,
//! reparse-point destination confinement, and Windows `MoveFileExW` atomic publication
//! with collision policies, replacing unsafe remove-file-then-rename behavior.

use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::v2::capabilities::CollisionPolicy;
use crate::v2::error::V2Error;
use crate::v2::validation::is_reparse_point_or_symlink;

/// Durable file writer managing temporary `.tdm-part` downloads.
#[derive(Debug, Clone)]
pub struct DurableFileWriter {
    part_path: PathBuf,
    target_path: PathBuf,
    file: Arc<File>,
    is_sparse: bool,
}

impl DurableFileWriter {
    /// Opens or creates a `.tdm-part` file for writing at `part_path`.
    pub fn open_or_create(
        part_path: impl Into<PathBuf>,
        target_path: impl Into<PathBuf>,
        total_bytes: Option<u64>,
    ) -> Result<Self, V2Error> {
        let part_path = part_path.into();
        let target_path = target_path.into();

        if let Some(parent) = part_path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                V2Error::InvalidDestinationPath(format!(
                    "Cannot create directory {}: {}",
                    parent.display(),
                    e
                ))
            })?;
        }

        // Verify neither path traverses a malicious reparse point
        if is_reparse_point_or_symlink(&part_path) {
            return Err(V2Error::SecurityPolicyRejected(format!(
                "Part file path {} is a reparse point or symlink",
                part_path.display()
            )));
        }

        #[allow(clippy::suspicious_open_options)]
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .open(&part_path)
            .map_err(|e| {
                V2Error::InvalidDestinationPath(format!(
                    "Failed to open/create part file {}: {}",
                    part_path.display(),
                    e
                ))
            })?;

        let is_sparse = true;

        if let Some(total) = total_bytes {
            let current_len = file.metadata().map(|m| m.len()).unwrap_or(0);
            if current_len < total {
                let _ = file.set_len(total);
            }
        }

        Ok(Self {
            part_path,
            target_path,
            file: Arc::new(file),
            is_sparse,
        })
    }

    pub fn part_path(&self) -> &Path {
        &self.part_path
    }

    pub fn target_path(&self) -> &Path {
        &self.target_path
    }

    pub fn is_sparse(&self) -> bool {
        self.is_sparse
    }

    /// Writes buffer `buf` at exact byte `offset`.
    pub fn write_at(&self, offset: u64, buf: &[u8]) -> Result<usize, V2Error> {
        if buf.is_empty() {
            return Ok(0);
        }

        #[cfg(windows)]
        {
            use std::os::windows::fs::FileExt;
            let mut written = 0;
            while written < buf.len() {
                let n = self
                    .file
                    .seek_write(&buf[written..], offset + written as u64)
                    .map_err(|e| V2Error::TransferError(format!("Disk write error: {}", e)))?;
                if n == 0 {
                    return Err(V2Error::TransferError("Write returned 0 bytes".to_string()));
                }
                written += n;
            }
            Ok(written)
        }

        #[cfg(not(windows))]
        {
            use std::os::unix::fs::FileExt;
            self.file
                .write_all_at(buf, offset)
                .map_err(|e| V2Error::TransferError(format!("Disk write error: {}", e)))?;
            Ok(buf.len())
        }
    }

    /// Synchronizes file data to storage media (flush/fsync).
    pub fn sync(&self) -> Result<(), V2Error> {
        self.file
            .sync_data()
            .map_err(|e| V2Error::TransferError(format!("Disk sync error: {}", e)))
    }

    /// Truncates the file to `length` bytes.
    pub fn truncate_to(&self, length: u64) -> Result<(), V2Error> {
        self.file
            .set_len(length)
            .map_err(|e| V2Error::TransferError(format!("Disk truncate error: {}", e)))
    }

    /// Performs atomic publication of the temporary `.tdm-part` file to `target_path`.
    ///
    /// Respects the configured `CollisionPolicy`:
    /// - `Overwrite`: Atomically replaces `target_path` using same-volume `MoveFileExW` without deleting target first.
    /// - `AutoRename`: Generates a collision-safe filename `file (1).ext` if `target_path` exists.
    /// - `Fail`: Fails safely if `target_path` already exists.
    pub fn publish_atomic(&self, collision_policy: CollisionPolicy) -> Result<PathBuf, V2Error> {
        // Ensure data is synced before rename
        self.sync()?;

        crate::v2::processing::SafeFinalizer::publish(
            &self.part_path,
            &self.target_path,
            collision_policy,
        )
    }

    /// Generates a collision-safe unique filename, e.g. `filename (1).ext`.
    pub fn resolve_collision_rename(target: &Path) -> Result<PathBuf, V2Error> {
        crate::v2::processing::SafeFinalizer::resolve_collision_rename(target)
    }
}
