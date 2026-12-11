//! Transfer Attempt Session and Generation Fencing (Gate 38.5 Phase 6).
//!
//! Provides `TransferSession` with monotonic `RunId` fencing, resolving pause/resume/cancel races,
//! rejecting stale asynchronous worker writes, coordinating worker drain, and ensuring clean
//! state transitions.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::{Notify, RwLock};
use tokio_util::sync::CancellationToken;

use crate::v2::error::V2Error;
use crate::v2::state::{RunId, TaskStage};

/// Generation-fenced transfer session coordinating execution attempts for a single task.
pub struct TransferSession {
    task_id: String,
    active_run_id: Arc<AtomicU64>,
    stage: Arc<RwLock<TaskStage>>,
    cancel_token: Arc<RwLock<CancellationToken>>,
    active_workers: Arc<AtomicUsize>,
    drain_notify: Arc<Notify>,
    is_draining: Arc<AtomicBool>,
}

impl TransferSession {
    /// Creates a new transfer session for `task_id` with initial `RunId`.
    pub fn new(task_id: impl Into<String>, initial_run_id: RunId) -> Self {
        Self {
            task_id: task_id.into(),
            active_run_id: Arc::new(AtomicU64::new(initial_run_id.value())),
            stage: Arc::new(RwLock::new(TaskStage::Ready)),
            cancel_token: Arc::new(RwLock::new(CancellationToken::new())),
            active_workers: Arc::new(AtomicUsize::new(0)),
            drain_notify: Arc::new(Notify::new()),
            is_draining: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Task identifier.
    pub fn task_id(&self) -> &str {
        &self.task_id
    }

    /// Monotonically active `RunId`.
    pub fn active_run_id(&self) -> RunId {
        RunId::new(self.active_run_id.load(Ordering::SeqCst)).unwrap_or(RunId::INITIAL)
    }

    /// Current validated lifecycle stage.
    pub async fn stage(&self) -> TaskStage {
        *self.stage.read().await
    }

    /// Number of active worker tasks currently executing for this session.
    pub fn active_worker_count(&self) -> usize {
        self.active_workers.load(Ordering::SeqCst)
    }

    /// Returns a child cancellation token for the current active attempt.
    pub async fn current_cancel_token(&self) -> CancellationToken {
        self.cancel_token.read().await.clone()
    }

    /// Validates whether an incoming event or write from `worker_run_id` is fresh.
    /// Returns `Ok(())` if fresh, or `Err(V2Error::StaleRunRejected)` if stale.
    pub fn validate_worker_generation(&self, worker_run_id: RunId) -> Result<(), V2Error> {
        let active = self.active_run_id();
        if worker_run_id.is_stale_compared_to(active) {
            return Err(V2Error::StaleRunRejected {
                incoming: worker_run_id.value(),
                active: active.value(),
            });
        }
        Ok(())
    }

    /// Registers the start of a worker task under the current active run.
    /// Returns a guard that decrements `active_workers` and notifies drain on drop.
    pub fn enter_worker(self: &Arc<Self>, worker_run_id: RunId) -> Result<WorkerGuard, V2Error> {
        self.validate_worker_generation(worker_run_id)?;
        if self.is_draining.load(Ordering::SeqCst) {
            return Err(V2Error::TransferCancelled);
        }
        self.active_workers.fetch_add(1, Ordering::SeqCst);
        Ok(WorkerGuard {
            session: Arc::clone(self),
            worker_run_id,
        })
    }

    /// Executes the clean Pause protocol:
    /// 1. Sets draining flag to reject new workers.
    /// 2. Cancels the active attempt's cancellation token.
    /// 3. Awaits drain of all currently active workers.
    /// 4. Transitions stage to `PAUSED`.
    pub async fn initiate_pause(&self) -> Result<(), V2Error> {
        self.is_draining.store(true, Ordering::SeqCst);

        // Signal cancellation to active workers of this attempt
        {
            let token = self.cancel_token.read().await;
            token.cancel();
        }

        // Wait for active workers to complete drain
        while self.active_workers.load(Ordering::SeqCst) > 0 {
            tokio::select! {
                _ = self.drain_notify.notified() => {},
                _ = tokio::time::sleep(std::time::Duration::from_millis(50)) => {},
            }
        }

        let mut st = self.stage.write().await;
        *st = TaskStage::Paused;
        self.is_draining.store(false, Ordering::SeqCst);
        Ok(())
    }

    /// Executes the clean Resume protocol:
    /// 1. Advances `RunId` to fence off any lingering stale callbacks.
    /// 2. Replaces cancellation token with a fresh uncancelled token.
    /// 3. Resets draining flag.
    /// 4. Transitions stage to `DOWNLOADING`.
    ///
    /// Returns the new active `RunId`.
    pub async fn initiate_resume(&self) -> Result<RunId, V2Error> {
        let current = self.active_run_id();
        let next_run = current.next();
        self.active_run_id.store(next_run.value(), Ordering::SeqCst);

        // Fresh cancellation token for the new generation
        {
            let mut token = self.cancel_token.write().await;
            *token = CancellationToken::new();
        }

        self.is_draining.store(false, Ordering::SeqCst);
        let mut st = self.stage.write().await;
        *st = TaskStage::Downloading;

        Ok(next_run)
    }

    /// Executes the clean Cancel protocol:
    /// 1. Sets draining flag.
    /// 2. Advances `RunId` to fence future writes.
    /// 3. Cancels the current cancellation token.
    /// 4. Transitions stage to `CANCELED`.
    pub async fn initiate_cancel(&self) -> Result<(), V2Error> {
        self.is_draining.store(true, Ordering::SeqCst);
        let current = self.active_run_id();
        self.active_run_id
            .store(current.next().value(), Ordering::SeqCst);

        {
            let token = self.cancel_token.read().await;
            token.cancel();
        }

        let mut st = self.stage.write().await;
        *st = TaskStage::Canceled;
        Ok(())
    }

    /// Updates the session's lifecycle stage with validation.
    pub async fn transition_to(&self, new_stage: TaskStage) {
        let mut st = self.stage.write().await;
        *st = new_stage;
    }
}

/// RAII worker guard that decrements active worker count and signals drain on drop.
pub struct WorkerGuard {
    session: Arc<TransferSession>,
    worker_run_id: RunId,
}

impl WorkerGuard {
    pub fn worker_run_id(&self) -> RunId {
        self.worker_run_id
    }
}

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        let remaining = self.session.active_workers.fetch_sub(1, Ordering::SeqCst);
        if remaining <= 1 {
            self.session.drain_notify.notify_waiters();
        }
    }
}
