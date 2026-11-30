//! Chunk Planning, Atomic Work Stealing, and Byte Accounting (Gate 38.5 Phases 8 & 9).
//!
//! Provides deterministic non-overlapping chunk partition planning, atomic straggler work stealing,
//! contiguous coverage verification, and exact accounting of unique committed bytes.

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::types::ChunkRecord;
use crate::v2::error::V2Error;

/// Default minimum remaining bytes for a chunk to be eligible for work-stealing split (2 MiB).
pub const DEFAULT_MIN_SPLIT_SIZE: u64 = 2 * 1024 * 1024;

/// Result of an atomic work-stealing split operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkSplitPlan {
    pub original_index: usize,
    pub new_index: usize,
    pub original_new_end: u64,
    pub new_chunk_start: u64,
    pub new_chunk_end: u64,
}

/// State and scheduler for chunk allocation and work-stealing.
#[derive(Debug)]
pub struct ChunkScheduler {
    #[allow(dead_code)]
    task_id: String,
    #[allow(dead_code)]
    total_bytes: Option<u64>,
    chunks: Mutex<Vec<ChunkRecord>>,
    min_split_size: u64,
}

impl ChunkScheduler {
    /// Creates a new chunk scheduler initialized with partitioned chunks for `total_bytes`.
    pub fn new(task_id: impl Into<String>, total_bytes: Option<u64>, concurrency: usize) -> Self {
        let task_id = task_id.into();
        let chunks = Self::plan_initial_chunks(&task_id, total_bytes, concurrency);
        Self {
            task_id,
            total_bytes,
            chunks: Mutex::new(chunks),
            min_split_size: DEFAULT_MIN_SPLIT_SIZE,
        }
    }

    /// Creates a chunk scheduler restored from existing durable database chunk records (resume).
    pub fn from_existing(
        task_id: impl Into<String>,
        total_bytes: Option<u64>,
        existing_chunks: Vec<ChunkRecord>,
    ) -> Result<Self, V2Error> {
        let task_id = task_id.into();
        Self::validate_chunk_invariants(&existing_chunks, total_bytes)?;
        Ok(Self {
            task_id,
            total_bytes,
            chunks: Mutex::new(existing_chunks),
            min_split_size: DEFAULT_MIN_SPLIT_SIZE,
        })
    }

    /// Plans initial non-overlapping, contiguous chunks covering `0..=total_bytes-1`.
    pub fn plan_initial_chunks(
        task_id: &str,
        total_bytes: Option<u64>,
        concurrency: usize,
    ) -> Vec<ChunkRecord> {
        let concurrency = concurrency.clamp(1, 32);

        match total_bytes {
            None => {
                // Unknown total size: exactly 1 open-ended chunk
                vec![ChunkRecord {
                    id: None,
                    download_id: task_id.to_string(),
                    chunk_index: 0,
                    start_byte: 0,
                    end_byte: i64::MAX as u64,
                    written_bytes: 0,
                    is_complete: false,
                }]
            }
            Some(0) => vec![],
            Some(total) if concurrency == 1 || total < (concurrency as u64) => {
                // Single concurrency or file smaller than concurrency bytes: exactly 1 chunk covering 0..=total-1
                vec![ChunkRecord {
                    id: None,
                    download_id: task_id.to_string(),
                    chunk_index: 0,
                    start_byte: 0,
                    end_byte: total.saturating_sub(1),
                    written_bytes: 0,
                    is_complete: false,
                }]
            }
            Some(total) => {
                let num_chunks = concurrency as u64;
                let chunk_size = total / num_chunks;
                let mut chunks = Vec::with_capacity(concurrency);

                let mut current_start = 0u64;
                for i in 0..concurrency {
                    let is_last = i == concurrency - 1;
                    let end_byte = if is_last {
                        total.saturating_sub(1)
                    } else {
                        current_start + chunk_size - 1
                    };

                    chunks.push(ChunkRecord {
                        id: None,
                        download_id: task_id.to_string(),
                        chunk_index: i,
                        start_byte: current_start,
                        end_byte,
                        written_bytes: 0,
                        is_complete: false,
                    });

                    current_start = end_byte + 1;
                }
                chunks
            }
        }
    }

    /// Validates fundamental chunk invariants:
    /// - Non-empty (unless total is 0)
    /// - Non-overlapping and sorted
    /// - Contiguous with zero gaps
    /// - Covers full total_bytes if known
    pub fn validate_chunk_invariants(
        chunks: &[ChunkRecord],
        expected_total: Option<u64>,
    ) -> Result<(), V2Error> {
        if chunks.is_empty() {
            if expected_total == Some(0) {
                return Ok(());
            }
            return Err(V2Error::ProgressInvariant(
                "No chunks recorded for download".to_string(),
            ));
        }

        let mut sorted = chunks.to_vec();
        sorted.sort_by_key(|c| c.start_byte);

        if sorted[0].start_byte != 0 {
            return Err(V2Error::ProgressInvariant(format!(
                "First chunk starts at byte {} instead of 0",
                sorted[0].start_byte
            )));
        }

        let mut expected_next_start = 0u64;
        for c in &sorted {
            if c.start_byte != expected_next_start {
                return Err(V2Error::ProgressInvariant(format!(
                    "Unwritten gap or overlap before chunk {}: expected start {}, found {}",
                    c.chunk_index, expected_next_start, c.start_byte
                )));
            }
            if c.start_byte > c.end_byte {
                return Err(V2Error::ProgressInvariant(format!(
                    "Chunk {} has invalid bounds: start {} > end {}",
                    c.chunk_index, c.start_byte, c.end_byte
                )));
            }
            let chunk_len = c.end_byte.saturating_sub(c.start_byte).saturating_add(1);
            if c.written_bytes > chunk_len {
                return Err(V2Error::ProgressInvariant(format!(
                    "Chunk {} written_bytes {} exceeds chunk length {}",
                    c.chunk_index, c.written_bytes, chunk_len
                )));
            }
            if c.is_complete && c.written_bytes != chunk_len {
                return Err(V2Error::ProgressInvariant(format!(
                    "Chunk {} marked complete but written_bytes {} != expected {}",
                    c.chunk_index, c.written_bytes, chunk_len
                )));
            }
            expected_next_start = c.end_byte.saturating_add(1);
        }

        if let Some(total) = expected_total {
            if total > 0 && expected_next_start != total {
                return Err(V2Error::ProgressInvariant(format!(
                    "Chunks end at byte {} but expected total is {}",
                    expected_next_start, total
                )));
            }
        }

        Ok(())
    }

    /// Computes the exact total number of unique committed bytes across all chunks.
    pub async fn total_committed_bytes(&self) -> u64 {
        let guard = self.chunks.lock().await;
        guard.iter().map(|c| c.written_bytes).sum()
    }

    /// Returns true if all chunks have finished writing and are marked complete.
    pub async fn is_all_complete(&self) -> bool {
        let guard = self.chunks.lock().await;
        !guard.is_empty() && guard.iter().all(|c| c.is_complete)
    }

    /// Snapshot of all current chunk records.
    pub async fn snapshot_chunks(&self) -> Vec<ChunkRecord> {
        let guard = self.chunks.lock().await;
        guard.clone()
    }

    /// Updates progress for a specific chunk index atomically.
    pub async fn update_progress(&self, chunk_index: usize, written: u64, is_complete: bool) {
        let mut guard = self.chunks.lock().await;
        if let Some(c) = guard.iter_mut().find(|c| c.chunk_index == chunk_index) {
            c.written_bytes = written;
            if is_complete && c.end_byte >= (i64::MAX as u64) - 1000 {
                c.end_byte = c.start_byte.saturating_add(written).saturating_sub(1);
            }
            c.is_complete = is_complete;
        }
    }

    /// Handles server returning HTTP 200 for chunk 0 (server ignored Range and sent the full stream).
    /// Expands chunk 0 to cover the full stream and removes any secondary chunks.
    pub async fn handle_200_full_stream(&self, written_bytes: u64, is_complete: bool) {
        let mut guard = self.chunks.lock().await;
        if let Some(c) = guard.iter_mut().find(|c| c.chunk_index == 0) {
            c.written_bytes = written_bytes;
            c.end_byte = c.start_byte.saturating_add(written_bytes).saturating_sub(1);
            c.is_complete = is_complete;
        }
        // Remove any secondary chunks since chunk 0 consumed the full stream from byte 0
        guard.retain(|c| c.chunk_index == 0);
    }

    /// Evaluates and atomically performs work stealing from a straggling chunk.
    ///
    /// Finds the incomplete chunk with the largest remaining byte budget (>= min_split_size).
    /// Safely shrinks the donor chunk's `end_byte` to `split_start - 1` and inserts
    /// a new contiguous chunk covering `split_start..=old_end`.
    pub async fn try_steal_work(&self) -> Option<(ChunkSplitPlan, ChunkRecord)> {
        let mut guard = self.chunks.lock().await;
        let mut best_idx: Option<usize> = None;
        let mut max_remaining: u64 = 0;
        let mut max_chunk_index: usize = 0;

        for (i, c) in guard.iter().enumerate() {
            if c.chunk_index > max_chunk_index {
                max_chunk_index = c.chunk_index;
            }
            if c.is_complete {
                continue;
            }
            let chunk_len = c.end_byte.saturating_sub(c.start_byte).saturating_add(1);
            let remaining = chunk_len.saturating_sub(c.written_bytes);
            if remaining >= self.min_split_size && remaining > max_remaining {
                max_remaining = remaining;
                best_idx = Some(i);
            }
        }

        let donor_pos = best_idx?;
        let donor = &mut guard[donor_pos];

        let chunk_len = donor
            .end_byte
            .saturating_sub(donor.start_byte)
            .saturating_add(1);
        let remaining = chunk_len.saturating_sub(donor.written_bytes);
        let split_remaining = remaining / 2;
        let new_chunk_start = donor.end_byte.saturating_sub(split_remaining) + 1;

        // Invariant guard: split start must strictly exceed donor's currently written offset
        let donor_written_offset = donor.start_byte + donor.written_bytes;
        if new_chunk_start <= donor_written_offset {
            return None;
        }

        let original_index = donor.chunk_index;
        let old_end = donor.end_byte;
        let original_new_end = new_chunk_start - 1;
        let new_index = max_chunk_index + 1;

        // Perform atomic split
        donor.end_byte = original_new_end;

        let new_chunk = ChunkRecord {
            id: None,
            download_id: donor.download_id.clone(),
            chunk_index: new_index,
            start_byte: new_chunk_start,
            end_byte: old_end,
            written_bytes: 0,
            is_complete: false,
        };

        guard.push(new_chunk.clone());

        let plan = ChunkSplitPlan {
            original_index,
            new_index,
            original_new_end,
            new_chunk_start,
            new_chunk_end: old_end,
        };

        Some((plan, new_chunk))
    }
}
