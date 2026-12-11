//! Download System V2 Media Processing & FFmpeg Integration (Gate 38.6).
//!
//! Provides shell-free FFmpeg execution, Windows Job Object process supervision,
//! stream copy remuxing (MP4/MKV/WebM/TS), profile-driven audio extraction (AAC/MP3/Opus/FLAC),
//! FFprobe structural verification, SQLite processing step auditing, and hardened
//! same-volume atomic finalization.

pub mod audio;
pub mod checkpoint;
pub mod executor;
pub mod finalize;
pub mod mux;
pub mod pipeline;
pub mod probe;
pub mod supervisor;

pub use audio::{AudioExtractSpec, AudioExtractor};
pub use checkpoint::{ProcessingAuditRecorder, ProcessingStepRecord};
pub use executor::{
    DiagnosticBuffer, FFmpegExecutor, ProcessingProgress, DEFAULT_PROCESSING_TIMEOUT,
    MAX_STDERR_DIAGNOSTIC_BYTES, MAX_STDERR_DIAGNOSTIC_LINES,
};
pub use finalize::{win_finalize, SafeFinalizer};
pub use mux::{RemuxSpec, StreamMuxer};
pub use pipeline::{MediaProcessingPipeline, ProcessingJobSpec};
pub use probe::{FFprobeVerifier, ProbeFormat, ProbeResult, ProbeStream};
pub use supervisor::{ProcessSupervisor, WinJobObject};
