//! Typed Retry-After Parsing, Error Classification, and Monotonic Backoff (Gate 38.5 Phase 5).
//!
//! Provides RFC 9110 Retry-After parsing (delay-seconds and HTTP-date), monotonic deadline
//! tracking to prevent wall-clock drift, jittered exponential backoff, immediate cancellation
//! interruption, and explicit transient vs permanent error classification.

use chrono::{DateTime, Utc};
use reqwest::header::{HeaderMap, RETRY_AFTER};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

use crate::v2::error::V2Error;

/// Maximum allowable server-suggested delay (1 hour). Unreasonable delays beyond this
/// are clamped or escalated to prevent unbounded worker starvation.
pub const MAX_RETRY_AFTER_DURATION: Duration = Duration::from_secs(3600);

/// Minimum jitter interval to avoid synchronized thundering herd retry spikes.
pub const DEFAULT_JITTER_RATIO: f64 = 0.25;

/// Classification of errors encountered during transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorClassification {
    /// Transient error that may succeed upon subsequent retry (e.g. 429, 503, timeout).
    Transient { suggested_delay: Option<Duration> },
    /// Permanent error that will not succeed with retry (e.g. 404, 401, InvalidRange, ResourceChanged).
    Permanent,
    /// Explicit cancellation requested by user or supervisor.
    Cancelled,
}

impl ErrorClassification {
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::Transient { .. })
    }

    pub fn is_permanent(&self) -> bool {
        matches!(self, Self::Permanent)
    }

    pub fn is_cancelled(&self) -> bool {
        matches!(self, Self::Cancelled)
    }
}

/// Parsed `Retry-After` specification with internal monotonic deadline.
#[derive(Debug, Clone, Copy)]
pub struct RetryAfterSpec {
    pub requested_delay: Duration,
    pub deadline: Instant,
}

impl RetryAfterSpec {
    /// Parses a `Retry-After` header value from a response header map.
    pub fn from_headers(headers: &HeaderMap) -> Option<Self> {
        let val_str = headers.get(RETRY_AFTER)?.to_str().ok()?.trim();
        Self::parse(val_str)
    }

    /// Parses an RFC 9110 `Retry-After` string (delay-seconds or HTTP-date).
    pub fn parse(header_value: &str) -> Option<Self> {
        let trimmed = header_value.trim();
        if trimmed.is_empty() {
            return None;
        }

        let now_wall = Utc::now();
        let now_instant = Instant::now();

        // 1. Try parsing integer delay-seconds
        if let Ok(secs) = trimmed.parse::<u64>() {
            let delay = Duration::from_secs(secs).min(MAX_RETRY_AFTER_DURATION);
            return Some(Self {
                requested_delay: delay,
                deadline: now_instant + delay,
            });
        }

        // 2. Try parsing RFC 2822 / RFC 7231 / RFC 9110 HTTP-date
        // e.g. "Fri, 31 Dec 2026 23:59:59 GMT"
        if let Ok(target_date) = DateTime::parse_from_rfc2822(trimmed) {
            let target_utc = target_date.with_timezone(&Utc);
            let diff = target_utc.signed_duration_since(now_wall);
            let delay = if diff.num_seconds() <= 0 {
                Duration::from_millis(100) // minimum safe non-negative delay
            } else {
                Duration::from_secs(diff.num_seconds() as u64).min(MAX_RETRY_AFTER_DURATION)
            };
            return Some(Self {
                requested_delay: delay,
                deadline: now_instant + delay,
            });
        }

        // 3. Fallback: RFC 3339
        if let Ok(target_date) = DateTime::parse_from_rfc3339(trimmed) {
            let target_utc = target_date.with_timezone(&Utc);
            let diff = target_utc.signed_duration_since(now_wall);
            let delay = if diff.num_seconds() <= 0 {
                Duration::from_millis(100)
            } else {
                Duration::from_secs(diff.num_seconds() as u64).min(MAX_RETRY_AFTER_DURATION)
            };
            return Some(Self {
                requested_delay: delay,
                deadline: now_instant + delay,
            });
        }

        None
    }

    /// Remaining duration until the monotonic deadline is reached.
    pub fn remaining_duration(&self) -> Duration {
        let now = Instant::now();
        if now >= self.deadline {
            Duration::ZERO
        } else {
            self.deadline - now
        }
    }
}

/// Helper for classifying HTTP status codes and errors.
pub fn classify_http_status(status_code: u16, headers: Option<&HeaderMap>) -> ErrorClassification {
    let suggested_delay = headers
        .and_then(RetryAfterSpec::from_headers)
        .map(|r| r.requested_delay);

    match status_code {
        408 | 429 | 500 | 502 | 503 | 504 => ErrorClassification::Transient { suggested_delay },
        _ => ErrorClassification::Permanent,
    }
}

/// Helper for classifying general engine/network errors.
pub fn classify_transfer_error(err: &V2Error) -> ErrorClassification {
    match err {
        V2Error::TransferCancelled => ErrorClassification::Cancelled,
        V2Error::ResourceChanged { .. } => ErrorClassification::Permanent,
        V2Error::InvalidRange(_) => ErrorClassification::Permanent,
        V2Error::SecurityPolicyRejected(_) => ErrorClassification::Permanent,
        V2Error::InvalidDestinationPath(_) => ErrorClassification::Permanent,
        V2Error::InputValidation(_) => ErrorClassification::Permanent,
        V2Error::UnsupportedResource(_) => ErrorClassification::Permanent,
        _ => ErrorClassification::Transient {
            suggested_delay: None,
        },
    }
}

/// Computes jittered exponential backoff for a given attempt index (0-indexed).
/// Uses monotonic math and bounded ceilings.
pub fn compute_backoff(
    attempt: u32,
    initial_backoff_ms: u64,
    max_backoff_ms: u64,
    retry_after: Option<Duration>,
) -> Duration {
    if let Some(ra) = retry_after {
        return ra.min(Duration::from_millis(max_backoff_ms));
    }

    let capped_attempt = attempt.min(10);
    let base_ms = initial_backoff_ms
        .saturating_mul(1u64 << capped_attempt)
        .min(max_backoff_ms);

    // Apply deterministic pseudorandom jitter using attempt and initial_backoff as seed components
    // to avoid requiring rand dependency if possible, or deterministic jitter
    let jitter_factor =
        ((attempt.wrapping_mul(1103515245).wrapping_add(12345)) % 100) as f64 / 100.0;
    let jitter_ms = (base_ms as f64 * DEFAULT_JITTER_RATIO * jitter_factor) as u64;
    let total_ms = base_ms.saturating_add(jitter_ms).min(max_backoff_ms);

    Duration::from_millis(total_ms)
}

/// Executes an interruptible sleep that terminates immediately if the cancellation token fires.
/// Returns `Ok(())` if the sleep completed, or `Err(V2Error::TransferCancelled)` if cancelled.
pub async fn interruptible_sleep(
    duration: Duration,
    cancel_token: &CancellationToken,
) -> Result<(), V2Error> {
    if cancel_token.is_cancelled() {
        return Err(V2Error::TransferCancelled);
    }

    tokio::select! {
        _ = cancel_token.cancelled() => Err(V2Error::TransferCancelled),
        _ = tokio::time::sleep(duration) => Ok(()),
    }
}
