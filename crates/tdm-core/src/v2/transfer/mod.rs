//! Download System V2 Transfer Engine and Robust Resume (Gate 38.5).
//!
//! Provides RFC 9110 HTTP Range validation, entity validators (ETag/Last-Modified/If-Range),
//! typed Retry-After and exponential backoff, generation fencing with `RunId`,
//! adaptive connection scheduling, dynamic chunk allocation and work-stealing,
//! durable Windows atomic publication, SQLite checkpoints, and HLS/DASH segmented transfer.

pub mod adaptive;
pub mod checkpoint;
pub mod chunk;
pub mod coordinator;
pub mod dash;
pub mod hls;
pub mod limiter;
pub mod range;
pub mod retry;
pub mod session;
pub mod validator;
pub mod writer;

pub use adaptive::{
    AdaptiveConnectionConfig, AdaptiveConnectionController, ConcurrencyGovernor, TransferPermit,
    DEFAULT_MAX_GLOBAL_CONNECTIONS, DEFAULT_MAX_PER_HOST_CONNECTIONS, MIN_MULTI_CONNECTION_SIZE,
};
pub use checkpoint::TransferCheckpoint;
pub use chunk::{ChunkScheduler, ChunkSplitPlan, DEFAULT_MIN_SPLIT_SIZE};
pub use coordinator::TransferCoordinator;
pub use dash::{
    DashTrackCheckpoint, DashTransferCoordinator, ResolvedDashSegment, MAX_DASH_CONCURRENT_SEGMENTS,
};
pub use hls::{HlsCheckpoint, HlsTransferCoordinator, MAX_HLS_CONCURRENT_SEGMENTS};
pub use limiter::{BandwidthLimiter, CompositeBandwidthLimiter};
pub use range::{Range416Resolution, RangeFallbackAction, RangeValidator, ValidatedContentRange};
pub use retry::{
    classify_http_status, classify_transfer_error, compute_backoff, interruptible_sleep,
    ErrorClassification, RetryAfterSpec, MAX_RETRY_AFTER_DURATION,
};
pub use session::{TransferSession, WorkerGuard};
pub use validator::{EntityTag, EntityValidators};
pub use writer::DurableFileWriter;
