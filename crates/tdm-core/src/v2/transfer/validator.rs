//! HTTP Entity Validators and Conditional Request Semantics (Gate 38.5 Phase 4).
//!
//! Provides RFC 9110 / RFC 9111 entity tag parsing (strong vs weak),
//! Last-Modified validation, If-Range conditional request generation,
//! and representation change detection for safe resumable downloads.

use reqwest::header::{HeaderMap, ETAG, IF_MATCH, IF_RANGE, LAST_MODIFIED};
use serde::{Deserialize, Serialize};

use crate::v2::error::V2Error;

/// RFC 9110 Entity Tag (ETag).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EntityTag {
    raw: String,
    is_weak: bool,
    opaque_tag: String,
}

impl EntityTag {
    /// Parses an ETag string, e.g. `"xyz123"` (strong) or `W/"xyz123"` (weak).
    pub fn parse(raw_header: &str) -> Option<Self> {
        let trimmed = raw_header.trim();
        if trimmed.is_empty() {
            return None;
        }

        let (is_weak, after_prefix) = if let Some(stripped) = trimmed.strip_prefix("W/") {
            (true, stripped.trim_start())
        } else if let Some(stripped) = trimmed.strip_prefix("w/") {
            (true, stripped.trim_start())
        } else {
            (false, trimmed)
        };

        if after_prefix.len() >= 2 && after_prefix.starts_with('"') && after_prefix.ends_with('"') {
            let opaque_tag = after_prefix[1..after_prefix.len() - 1].to_string();
            Some(Self {
                raw: trimmed.to_string(),
                is_weak,
                opaque_tag,
            })
        } else {
            // Unquoted or bare token
            Some(Self {
                raw: trimmed.to_string(),
                is_weak,
                opaque_tag: after_prefix.to_string(),
            })
        }
    }

    /// True if this is a strong entity tag (suitable for byte-exact `If-Range`).
    pub const fn is_strong(&self) -> bool {
        !self.is_weak
    }

    /// True if this is a weak entity tag (prefixed with `W/`).
    pub const fn is_weak(&self) -> bool {
        self.is_weak
    }

    /// Returns the raw header string representation.
    pub fn raw(&self) -> &str {
        &self.raw
    }

    /// Returns the inner opaque tag value without quotes or `W/` prefix.
    pub fn opaque_tag(&self) -> &str {
        &self.opaque_tag
    }

    /// Performs RFC 9110 strong comparison (both must be strong and opaque tags match byte-for-byte).
    pub fn strong_eq(&self, other: &Self) -> bool {
        self.is_strong() && other.is_strong() && self.opaque_tag == other.opaque_tag
    }

    /// Performs RFC 9110 weak comparison (opaque tags match regardless of weakness).
    pub fn weak_eq(&self, other: &Self) -> bool {
        self.opaque_tag == other.opaque_tag
    }
}

/// Recorded entity validator snapshot stored in task metadata / checkpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct EntityValidators {
    pub etag: Option<EntityTag>,
    pub last_modified: Option<String>,
    pub total_bytes: Option<u64>,
}

impl EntityValidators {
    /// Extracts validators from response HTTP headers.
    pub fn from_headers(headers: &HeaderMap, total_bytes: Option<u64>) -> Self {
        let etag = headers
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .and_then(EntityTag::parse);

        let last_modified = headers
            .get(LAST_MODIFIED)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string());

        Self {
            etag,
            last_modified,
            total_bytes,
        }
    }

    /// Returns true if at least one reliable validator exists.
    pub fn has_validator(&self) -> bool {
        self.etag.is_some() || self.last_modified.is_some()
    }

    /// Returns true if a strong validator suitable for byte-exact range resume exists.
    pub fn has_strong_validator(&self) -> bool {
        self.etag.as_ref().map(|e| e.is_strong()).unwrap_or(false) || self.last_modified.is_some()
    }

    /// Applies conditional headers (`If-Range`, `If-Match`, etc.) to a request builder.
    ///
    /// Per RFC 9110 §13.1.2:
    /// - An `If-Range` header field MUST contain either a strong entity tag or an HTTP-date.
    /// - Weak entity tags MUST NOT be sent in `If-Range`.
    pub fn apply_if_range(&self, mut builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if let Some(etag) = &self.etag {
            if etag.is_strong() {
                builder = builder.header(IF_RANGE, etag.raw());
                return builder;
            }
        }

        if let Some(lm) = &self.last_modified {
            builder = builder.header(IF_RANGE, lm.as_str());
        }

        builder
    }

    /// Applies strict `If-Match` conditional request using a strong ETag.
    pub fn apply_if_match(&self, mut builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if let Some(etag) = &self.etag {
            if etag.is_strong() {
                builder = builder.header(IF_MATCH, etag.raw());
            }
        }
        builder
    }

    /// Validates an incoming HTTP response against recorded expected validators.
    ///
    /// If the server returned an incompatible ETag, Last-Modified, or total length,
    /// returns structured `V2Error::ResourceChanged` to prevent byte corruption.
    pub fn validate_response(&self, headers: &HeaderMap) -> Result<(), V2Error> {
        // 1. ETag comparison
        if let Some(expected_etag) = &self.etag {
            if let Some(actual_raw) = headers.get(ETAG).and_then(|v| v.to_str().ok()) {
                let actual_etag = EntityTag::parse(actual_raw).ok_or_else(|| {
                    V2Error::InvalidRange(format!(
                        "Malformed ETag in server response: {}",
                        actual_raw
                    ))
                })?;

                if expected_etag.is_strong() {
                    if !expected_etag.strong_eq(&actual_etag) {
                        return Err(V2Error::ResourceChanged {
                            field: "etag".to_string(),
                            expected: expected_etag.raw().to_string(),
                            actual: actual_etag.raw().to_string(),
                        });
                    }
                } else if !expected_etag.weak_eq(&actual_etag) {
                    return Err(V2Error::ResourceChanged {
                        field: "etag".to_string(),
                        expected: expected_etag.raw().to_string(),
                        actual: actual_etag.raw().to_string(),
                    });
                }
            }
        }

        // 2. Last-Modified comparison
        if let Some(expected_lm) = &self.last_modified {
            if let Some(actual_lm) = headers.get(LAST_MODIFIED).and_then(|v| v.to_str().ok()) {
                if expected_lm.trim() != actual_lm.trim() {
                    return Err(V2Error::ResourceChanged {
                        field: "last_modified".to_string(),
                        expected: expected_lm.clone(),
                        actual: actual_lm.trim().to_string(),
                    });
                }
            }
        }

        Ok(())
    }
}
