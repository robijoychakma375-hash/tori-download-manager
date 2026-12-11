//! Bandwidth Limiting Integration (Gate 38.5 Phase 12).
//!
//! Provides unified rate limiting across direct HTTP, multi-worker chunks,
//! and segmented transfers, respecting both global and per-task speed bounds.

use std::sync::Arc;

pub use crate::engine::limiter::BandwidthLimiter;

/// Composite bandwidth limiter applying both a per-task limiter and a global limiter.
#[derive(Clone, Default)]
pub struct CompositeBandwidthLimiter {
    task_limiter: Option<Arc<BandwidthLimiter>>,
    global_limiter: Option<Arc<BandwidthLimiter>>,
}

impl CompositeBandwidthLimiter {
    pub fn new(
        task_limiter: Option<Arc<BandwidthLimiter>>,
        global_limiter: Option<Arc<BandwidthLimiter>>,
    ) -> Self {
        Self {
            task_limiter,
            global_limiter,
        }
    }

    /// Acquires `bytes` permits across both limiters concurrently.
    pub async fn acquire(&self, bytes: u64) {
        if bytes == 0 {
            return;
        }

        if let Some(tl) = &self.task_limiter {
            tl.acquire(bytes).await;
        }

        if let Some(gl) = &self.global_limiter {
            gl.acquire(bytes).await;
        }
    }
}
