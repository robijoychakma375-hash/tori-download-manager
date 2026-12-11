//! RFC 9110 HTTP Range and Content-Range Validation (Gate 38.5 Phase 3).
//!
//! Provides strict byte-range request generation, Content-Range parsing,
//! HTTP 206 validation, HTTP 200 fallback protection, HTTP 416 completion verification,
//! and representation encoding consistency checks.

use reqwest::header::{
    HeaderMap, ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_RANGE, RANGE,
};
use serde::{Deserialize, Serialize};

use crate::v2::error::V2Error;

/// Validated Content-Range bounds returned in an HTTP 206 response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidatedContentRange {
    pub start: u64,
    pub end: u64,
    pub total: Option<u64>,
}

impl ValidatedContentRange {
    /// Total number of bytes covered by this slice (inclusive bounds `start..=end`).
    pub const fn slice_len(self) -> u64 {
        self.end.saturating_sub(self.start).saturating_add(1)
    }
}

/// Fallback strategy when a server ignores a Range request and returns HTTP 200.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RangeFallbackAction {
    /// Safely abort with structured `RangeNotSupported` error.
    #[default]
    FailSafe,
    /// Restart from byte 0 into an isolated generation file (never overwrites or appends to partial).
    RestartToIsolatedGeneration,
}

/// Outcome of handling an HTTP 416 Range Not Satisfiable response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Range416Resolution {
    /// Local partial bytes already equal the verified resource total; candidate for completion verification.
    AlreadyComplete { total_bytes: u64 },
    /// Stale range requested beyond EOF or representation changed; requires fresh probe / revalidation.
    StaleRangeRequested {
        requested_offset: u64,
        server_total: Option<u64>,
    },
}

/// RFC 9110 Range Validator.
#[derive(Debug, Clone, Copy, Default)]
pub struct RangeValidator;

impl RangeValidator {
    /// Formats an RFC 9110 `Range` header value for a byte slice `start..=end`.
    pub fn format_range_header(start: u64, end: u64) -> String {
        format!("bytes={}-{}", start, end)
    }

    /// Formats an open-ended RFC 9110 `Range` header value starting at `start`.
    pub fn format_open_range_header(start: u64) -> String {
        format!("bytes={}-", start)
    }

    /// Applies default safe range headers to a request builder:
    /// - `Range: bytes=start-end`
    /// - `Accept-Encoding: identity` (prevents server from returning gzipped partial slice with altered byte offsets)
    pub fn apply_range_headers(
        builder: reqwest::RequestBuilder,
        start: u64,
        end: u64,
    ) -> reqwest::RequestBuilder {
        if end >= (i64::MAX as u64) - 1000 {
            builder
                .header(RANGE, Self::format_open_range_header(start))
                .header(ACCEPT_ENCODING, "identity")
        } else {
            builder
                .header(RANGE, Self::format_range_header(start, end))
                .header(ACCEPT_ENCODING, "identity")
        }
    }

    /// Parses an RFC 9110 `Content-Range` header value:
    /// e.g. `bytes 0-1023/2048` or `bytes 500-999/*` or `bytes */2048` (416).
    pub fn parse_content_range(header_value: &str) -> Result<ValidatedContentRange, V2Error> {
        let trimmed = header_value.trim();
        let rest = trimmed.strip_prefix("bytes ").ok_or_else(|| {
            V2Error::InvalidRange(format!(
                "Content-Range does not start with 'bytes ': {}",
                trimmed
            ))
        })?;

        let (range_part, total_part) = rest.split_once('/').ok_or_else(|| {
            V2Error::InvalidRange(format!("Content-Range missing '/' delimiter: {}", trimmed))
        })?;

        let (start_str, end_str) = range_part.split_once('-').ok_or_else(|| {
            V2Error::InvalidRange(format!(
                "Content-Range range portion missing '-' delimiter: {}",
                range_part
            ))
        })?;

        let start: u64 = start_str.trim().parse().map_err(|e| {
            V2Error::InvalidRange(format!(
                "Invalid start offset '{}' in Content-Range: {}",
                start_str, e
            ))
        })?;
        let end: u64 = end_str.trim().parse().map_err(|e| {
            V2Error::InvalidRange(format!(
                "Invalid end offset '{}' in Content-Range: {}",
                end_str, e
            ))
        })?;

        if start > end {
            return Err(V2Error::InvalidRange(format!(
                "Content-Range start {} exceeds end {}: {}",
                start, end, trimmed
            )));
        }

        let total = if total_part.trim() == "*" {
            None
        } else {
            let t: u64 = total_part.trim().parse().map_err(|e| {
                V2Error::InvalidRange(format!(
                    "Invalid total length '{}' in Content-Range: {}",
                    total_part, e
                ))
            })?;
            if end >= t {
                return Err(V2Error::InvalidRange(format!(
                    "Content-Range end {} >= total length {}: {}",
                    end, t, trimmed
                )));
            }
            Some(t)
        };

        Ok(ValidatedContentRange { start, end, total })
    }

    /// Parses the total length from an HTTP 416 `Content-Range: bytes */total` response.
    pub fn parse_416_total(header_value: &str) -> Option<u64> {
        let trimmed = header_value.trim();
        let rest = trimmed.strip_prefix("bytes ")?;
        let (range_part, total_part) = rest.split_once('/')?;
        if range_part.trim() != "*" {
            return None;
        }
        total_part.trim().parse::<u64>().ok()
    }

    /// Strictly validates an HTTP 206 Partial Content response against expected parameters.
    pub fn validate_206_response(
        headers: &HeaderMap,
        expected_start: u64,
        expected_end: u64,
        expected_total: Option<u64>,
    ) -> Result<ValidatedContentRange, V2Error> {
        // Verify Content-Encoding is identity or omitted (reject unexpected gzip/br transformation)
        if let Some(enc) = headers.get(CONTENT_ENCODING).and_then(|v| v.to_str().ok()) {
            let enc_trimmed = enc.trim().to_ascii_lowercase();
            if !enc_trimmed.is_empty() && enc_trimmed != "identity" {
                return Err(V2Error::InvalidRange(format!(
                    "HTTP 206 returned unexpected Content-Encoding '{}'; byte offsets cannot be guaranteed",
                    enc_trimmed
                )));
            }
        }

        let cr_header = headers
            .get(CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| {
                V2Error::InvalidRange("HTTP 206 response missing Content-Range header".to_string())
            })?;

        let parsed = Self::parse_content_range(cr_header)?;

        if parsed.start != expected_start {
            return Err(V2Error::InvalidRange(format!(
                "Content-Range start mismatch: expected {}, server returned {}",
                expected_start, parsed.start
            )));
        }

        if parsed.end > expected_end {
            return Err(V2Error::InvalidRange(format!(
                "Content-Range end {} exceeds requested end {}",
                parsed.end, expected_end
            )));
        }

        if let (Some(exp_tot), Some(actual_tot)) = (expected_total, parsed.total) {
            if exp_tot != actual_tot {
                return Err(V2Error::ResourceChanged {
                    field: "total_bytes".to_string(),
                    expected: exp_tot.to_string(),
                    actual: actual_tot.to_string(),
                });
            }
        }

        // Check Content-Length matches slice length if provided
        if let Some(cl) = headers
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
        {
            let expected_slice = parsed.slice_len();
            if cl != expected_slice {
                return Err(V2Error::InvalidRange(format!(
                    "HTTP 206 Content-Length {} does not match Content-Range slice length {}",
                    cl, expected_slice
                )));
            }
        }

        Ok(parsed)
    }

    /// Evaluates server response when status is 200 OK after sending a Range request.
    ///
    /// If the client requested byte 0 to EOF and the file was not partially downloaded,
    /// HTTP 200 is acceptable as a single-stream full download.
    /// BUT if `requested_start > 0` or we requested a sub-slice, the server ignored Range.
    /// We must NOT append full content at `requested_start` or corrupt existing files!
    pub fn evaluate_200_fallback(
        requested_start: u64,
        requested_end: u64,
        expected_total: Option<u64>,
        headers: &HeaderMap,
    ) -> Result<RangeFallbackAction, V2Error> {
        let is_subslice = expected_total
            .map(|tot| requested_end.saturating_add(1) < tot)
            .unwrap_or(false);

        let content_length = headers
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());

        let len_mismatches_slice = content_length
            .map(|cl| {
                cl > requested_end
                    .saturating_sub(requested_start)
                    .saturating_add(1)
            })
            .unwrap_or(false);

        if requested_start > 0 || is_subslice || len_mismatches_slice {
            // Server ignored Range request!
            return Err(V2Error::InvalidRange(format!(
                "Server ignored Range header and returned HTTP 200 for sub-range {}-{}. Fallback required.",
                requested_start, requested_end
            )));
        }

        // Full download from byte 0
        Ok(RangeFallbackAction::FailSafe)
    }

    /// Evaluates an HTTP 416 Range Not Satisfiable response.
    pub fn evaluate_416_response(
        local_persisted_bytes: u64,
        expected_total: Option<u64>,
        headers: &HeaderMap,
    ) -> Range416Resolution {
        let server_total = headers
            .get(CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(Self::parse_416_total)
            .or(expected_total);

        if let Some(total) = server_total {
            if local_persisted_bytes == total && total > 0 {
                return Range416Resolution::AlreadyComplete { total_bytes: total };
            }
        }

        Range416Resolution::StaleRangeRequested {
            requested_offset: local_persisted_bytes,
            server_total,
        }
    }
}
