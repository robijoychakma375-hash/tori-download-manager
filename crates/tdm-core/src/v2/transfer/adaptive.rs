//! Adaptive Connection Controller and Fair Global Concurrency Scheduling (Gate 38.5 Phase 7).
//!
//! Enforces user-selected connection caps from the Gate 38.4 UI slider, per-host limits,
//! global concurrency ceilings, unknown-size single-stream gating, RTT/throughput feedback,
//! backoff hysteresis, and race-free permit allocation.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, Semaphore};

use crate::v2::error::V2Error;

/// Maximum allowable global concurrent transfer connections across all downloads.
pub const DEFAULT_MAX_GLOBAL_CONNECTIONS: usize = 32;

/// Maximum allowable concurrent connections to a single host/domain.
pub const DEFAULT_MAX_PER_HOST_CONNECTIONS: usize = 8;

/// Minimum file size required before multi-connection partitioning is considered (2 MiB).
pub const MIN_MULTI_CONNECTION_SIZE: u64 = 2 * 1024 * 1024;

/// Connection controller configuration for a specific task.
#[derive(Debug, Clone)]
pub struct AdaptiveConnectionConfig {
    pub user_max_connections: usize,
    pub global_max_connections: usize,
    pub host_max_connections: usize,
    pub sample_window: Duration,
    pub min_split_bytes: u64,
}

impl Default for AdaptiveConnectionConfig {
    fn default() -> Self {
        Self {
            user_max_connections: 4,
            global_max_connections: DEFAULT_MAX_GLOBAL_CONNECTIONS,
            host_max_connections: DEFAULT_MAX_PER_HOST_CONNECTIONS,
            sample_window: Duration::from_millis(500),
            min_split_bytes: MIN_MULTI_CONNECTION_SIZE,
        }
    }
}

/// Global host and connection budget governor.
pub struct ConcurrencyGovernor {
    global_semaphore: Arc<Semaphore>,
    host_semaphores: Mutex<HashMap<String, Arc<Semaphore>>>,
    max_per_host: usize,
}

impl ConcurrencyGovernor {
    pub fn new(max_global: usize, max_per_host: usize) -> Self {
        Self {
            global_semaphore: Arc::new(Semaphore::new(max_global)),
            host_semaphores: Mutex::new(HashMap::new()),
            max_per_host,
        }
    }

    /// Acquires a global and per-host permit atomically for `host`.
    pub async fn acquire_permit(&self, host: &str) -> Result<TransferPermit, V2Error> {
        let global_permit = self
            .global_semaphore
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| V2Error::TransferCancelled)?;

        let host_sem = {
            let mut map = self.host_semaphores.lock().await;
            map.entry(host.to_string())
                .or_insert_with(|| Arc::new(Semaphore::new(self.max_per_host)))
                .clone()
        };

        let host_permit = match host_sem.acquire_owned().await {
            Ok(p) => p,
            Err(_) => return Err(V2Error::TransferCancelled),
        };

        Ok(TransferPermit {
            _global: global_permit,
            _host: host_permit,
        })
    }
}

/// RAII token holding acquired concurrency permits.
pub struct TransferPermit {
    _global: tokio::sync::OwnedSemaphorePermit,
    _host: tokio::sync::OwnedSemaphorePermit,
}

/// Dynamic adaptive controller monitoring throughput, errors, and pacing workers.
pub struct AdaptiveConnectionController {
    config: AdaptiveConnectionConfig,
    active_target_connections: AtomicUsize,
    last_evaluation: std::sync::Mutex<Instant>,
    last_bytes: AtomicUsize,
    last_speed_bps: AtomicUsize,
    consecutive_slowdowns: AtomicUsize,
}

impl AdaptiveConnectionController {
    pub fn new(
        config: AdaptiveConnectionConfig,
        is_range_supported: bool,
        total_bytes: Option<u64>,
    ) -> Self {
        // Enforce invariants:
        // 1. If Range is not supported -> exactly 1 connection.
        // 2. If total size is unknown or < 2 MiB -> exactly 1 connection.
        // 3. Otherwise start conservatively at min(2, user_max).
        let initial = if !is_range_supported {
            1
        } else if let Some(tot) = total_bytes {
            if tot < config.min_split_bytes {
                1
            } else {
                config.user_max_connections.clamp(1, 2)
            }
        } else {
            1 // unknown size -> single stream
        };

        Self {
            config,
            active_target_connections: AtomicUsize::new(initial),
            last_evaluation: std::sync::Mutex::new(Instant::now()),
            last_bytes: AtomicUsize::new(0),
            last_speed_bps: AtomicUsize::new(0),
            consecutive_slowdowns: AtomicUsize::new(0),
        }
    }

    /// Current target connection count (strictly bounded by user maximum).
    pub fn target_connections(&self) -> usize {
        self.active_target_connections.load(Ordering::Relaxed)
    }

    /// Records throughput sample and evaluates whether to increase or decrease concurrency.
    pub fn record_sample(&self, total_committed_bytes: u64, error_occurred: bool) -> usize {
        let mut last_eval = match self.last_evaluation.lock() {
            Ok(g) => g,
            Err(_) => return self.target_connections(),
        };

        let now = Instant::now();
        let elapsed = now.duration_since(*last_eval);
        if elapsed < self.config.sample_window {
            return self.target_connections();
        }

        let current_committed = total_committed_bytes as usize;
        let prev_committed = self.last_bytes.swap(current_committed, Ordering::SeqCst);
        let delta_bytes = current_committed.saturating_sub(prev_committed);
        let speed_bps = if elapsed.as_secs_f64() > 0.0 {
            (delta_bytes as f64 / elapsed.as_secs_f64()) as usize
        } else {
            0
        };

        let prev_speed = self.last_speed_bps.swap(speed_bps, Ordering::SeqCst);
        *last_eval = now;

        let current_target = self.active_target_connections.load(Ordering::SeqCst);

        if error_occurred {
            // Immediate backoff on server errors / throttling
            let new_target = (current_target / 2).max(1);
            self.active_target_connections
                .store(new_target, Ordering::SeqCst);
            self.consecutive_slowdowns.store(0, Ordering::Relaxed);
            return new_target;
        }

        // Hysteresis: require 2 consecutive slowdowns before reducing concurrency
        if speed_bps < prev_speed && prev_speed > 0 {
            let slowdowns = self.consecutive_slowdowns.fetch_add(1, Ordering::SeqCst) + 1;
            if slowdowns >= 2 && current_target > 1 {
                let new_target = (current_target - 1).max(1);
                self.active_target_connections
                    .store(new_target, Ordering::SeqCst);
                self.consecutive_slowdowns.store(0, Ordering::Relaxed);
                return new_target;
            }
        } else if speed_bps > prev_speed && current_target < self.config.user_max_connections {
            // Throughput increased without error: try stepping up concurrency
            self.consecutive_slowdowns.store(0, Ordering::Relaxed);
            let new_target = (current_target + 1).min(self.config.user_max_connections);
            self.active_target_connections
                .store(new_target, Ordering::SeqCst);
            return new_target;
        }

        current_target
    }
}
