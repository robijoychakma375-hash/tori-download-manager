use std::io::Write;
use std::time::{Duration, Instant};

use flate2::write::{DeflateDecoder, GzDecoder, ZlibDecoder};
use reqwest::header::{
    ACCEPT_ENCODING, CONTENT_DISPOSITION, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_RANGE,
    CONTENT_TYPE, ETAG, LAST_MODIFIED, RANGE,
};
use reqwest::{Client, Response, StatusCode};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio_util::sync::CancellationToken;

use crate::engine::probe::{
    parse_content_disposition_filename, parse_content_range_bounds, sanitize_filename,
};
use crate::v2::capabilities::{ResourceSize, ResumeCapability};
use crate::v2::security::{
    build_secure_http_client, redact_sensitive_text, validate_url_with_policy, UrlSecurityPolicy,
};

/// Defensible per-category response size caps (Gate 38.2 Phase 9).
///
/// Rationale:
/// - `MAX_HTML_RESPONSE_BYTES` (2 MiB): accommodates rich SSR webpages (e.g. YouTube/news pages)
///   while rejecting multi-tens-of-MB HTML traps or accidental binary downloads.
/// - `MAX_JSON_METADATA_BYTES` (12 MiB): matches `MAX_JSON_OUTPUT_BYTES` for multi-format extractor
///   metadata payloads without permitting unbounded allocations.
/// - `MAX_HLS_MANIFEST_BYTES` (4 MiB): covers VOD playlists up to ~50,000 segments (~80 B/segment).
/// - `MAX_DASH_MANIFEST_BYTES` (4 MiB): covers multi-period/multi-representation MPDs safely.
/// - `MAX_DIRECT_PROBE_SNIFF_BYTES` (64 KiB): caps GET fallback header/magic sniff window so
///   probing never downloads a full media file.
pub const MAX_HTML_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_JSON_METADATA_BYTES: usize = 12 * 1024 * 1024;
pub const MAX_HLS_MANIFEST_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_DASH_MANIFEST_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_DIRECT_PROBE_SNIFF_BYTES: usize = 64 * 1024;

/// Maximum sniff window requested on bounded GET Range fallback (`bytes=0-1023`).
pub const DIRECT_PROBE_RANGE_BYTES: usize = 1024;

/// Default timeout for bounded streaming reads when caller does not specify a tighter budget.
pub const DEFAULT_BOUNDED_READ_TIMEOUT: Duration = Duration::from_secs(15);

/// Response category determining the exact maximum byte bound enforced during streaming reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponseCategory {
    HtmlMetadata,
    JsonMetadata,
    HlsManifest,
    DashManifest,
    DirectProbeSniff,
    Custom(usize),
}

impl ResponseCategory {
    pub const fn max_bytes(self) -> usize {
        match self {
            Self::HtmlMetadata => MAX_HTML_RESPONSE_BYTES,
            Self::JsonMetadata => MAX_JSON_METADATA_BYTES,
            Self::HlsManifest => MAX_HLS_MANIFEST_BYTES,
            Self::DashManifest => MAX_DASH_MANIFEST_BYTES,
            Self::DirectProbeSniff => MAX_DIRECT_PROBE_SNIFF_BYTES,
            Self::Custom(limit) => limit,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::HtmlMetadata => "html_metadata",
            Self::JsonMetadata => "json_metadata",
            Self::HlsManifest => "hls_manifest",
            Self::DashManifest => "dash_manifest",
            Self::DirectProbeSniff => "direct_probe_sniff",
            Self::Custom(_) => "custom",
        }
    }
}

/// Structured bounded HTTP streaming and probing errors (Gate 38.2 Phases 8, 9, 13).
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum BoundedHttpError {
    #[error("Response for {category} exceeded maximum size limit ({limit_bytes} bytes)")]
    ResponseTooLarge {
        category: &'static str,
        limit_bytes: usize,
        observed_bytes: usize,
    },
    #[error(
        "Compressed response for {category} exceeded decompressed size limit ({limit_bytes} bytes)"
    )]
    DecompressionLimitExceeded {
        category: &'static str,
        limit_bytes: usize,
    },
    #[error("Unsupported Content-Encoding '{0}' during bounded metadata read")]
    UnsupportedContentEncoding(String),
    #[error("Rejected binary Content-Type '{0}' while expecting text/manifest metadata")]
    UnexpectedBinaryContentType(String),
    #[error("Response body is not valid UTF-8: {0}")]
    InvalidUtf8(String),
    #[error("Malformed compressed response body: {0}")]
    MalformedCompressedBody(String),
    #[error("Bounded HTTP operation timed out after {elapsed_ms} ms")]
    Timeout { elapsed_ms: u64 },
    #[error("Bounded HTTP operation was cancelled")]
    Cancelled,
    #[error("Connection interrupted mid-stream: {0}")]
    MidStreamDisconnect(String),
    #[error("Remote server returned HTTP {0}")]
    HttpStatus(u16),
    #[error("Target URL or redirect blocked by SSRF security policy: {0}")]
    SsrfOrRedirectBlocked(String),
    #[error("HTTP request failed: {0}")]
    NetworkError(String),
}

/// Output returned by `read_bounded_response`.
#[derive(Debug, Clone)]
pub struct BoundedResponseBody {
    pub bytes: Vec<u8>,
    pub raw_bytes_read: usize,
    pub decompressed_bytes: usize,
    /// Peak in-memory buffer size observed while reading (always <= `category.max_bytes()`).
    pub peak_buffer_bytes: usize,
    pub content_encoding: Option<String>,
    pub content_type: Option<String>,
}

/// Sentinel writer that enforces a hard ceiling on decompressed bytes during streaming decode.
struct BoundedVecWriter {
    buf: Vec<u8>,
    limit: usize,
    exceeded: bool,
}

impl BoundedVecWriter {
    fn new(limit: usize) -> Self {
        Self {
            buf: Vec::with_capacity(limit.min(16 * 1024)),
            limit,
            exceeded: false,
        }
    }

    fn clear_and_drop_storage(&mut self) {
        self.buf.clear();
        self.buf.shrink_to_fit();
    }
}

impl Write for BoundedVecWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if self.buf.len().saturating_add(data.len()) > self.limit {
            self.exceeded = true;
            self.clear_and_drop_storage();
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "decompression_limit_exceeded",
            ));
        }
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SupportedEncoding {
    Identity,
    Gzip,
    Deflate,
}

fn parse_content_encoding(
    headers: &reqwest::header::HeaderMap,
) -> Result<(SupportedEncoding, Option<String>), BoundedHttpError> {
    let Some(raw) = headers
        .get(CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok((SupportedEncoding::Identity, None));
    };

    let lower = raw.to_ascii_lowercase();
    match lower.as_str() {
        "identity" => Ok((SupportedEncoding::Identity, Some(lower))),
        "gzip" | "x-gzip" => Ok((SupportedEncoding::Gzip, Some(lower))),
        "deflate" => Ok((SupportedEncoding::Deflate, Some(lower))),
        other => Err(BoundedHttpError::UnsupportedContentEncoding(
            other.to_string(),
        )),
    }
}

fn is_binary_non_text_content_type(ct: &str) -> bool {
    let media_type = ct
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    media_type.starts_with("video/")
        || media_type.starts_with("audio/")
        || media_type.starts_with("image/")
        || media_type == "application/octet-stream"
        || media_type == "application/zip"
        || media_type == "application/pdf"
        || media_type == "application/x-msdownload"
        || media_type == "application/vnd.microsoft.portable-executable"
        || media_type == "application/x-iso9660-image"
}

/// Streams a `reqwest::Response` chunk-by-chunk with strict byte caps, compressed expansion-bomb
/// defense, cooperative cancellation, and wall-clock timeout. Never retains an oversized buffer.
pub async fn read_bounded_response(
    mut resp: Response,
    category: ResponseCategory,
    cancel: &CancellationToken,
    timeout: Duration,
) -> Result<BoundedResponseBody, BoundedHttpError> {
    let limit = category.max_bytes();
    let start = Instant::now();
    let deadline = tokio::time::Instant::now() + timeout;

    let content_type = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string());

    let (encoding, content_encoding) = parse_content_encoding(resp.headers())?;

    // Check declared Content-Length only as an advisory early-reject for uncompressed bodies;
    // NEVER trust a small or absent Content-Length (BND-03) and NEVER pre-allocate huge buffers.
    if encoding == SupportedEncoding::Identity {
        if let Some(cl) = resp
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
        {
            if cl > limit as u64 {
                drop(resp);
                return Err(BoundedHttpError::ResponseTooLarge {
                    category: category.label(),
                    limit_bytes: limit,
                    observed_bytes: cl.min(usize::MAX as u64) as usize,
                });
            }
        }
    }

    match encoding {
        SupportedEncoding::Identity => {
            let mut buf = Vec::with_capacity(limit.min(16 * 1024));
            let mut raw_bytes_read = 0usize;
            let mut peak_buffer_bytes = 0usize;

            loop {
                let next_chunk = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        buf.clear();
                        buf.shrink_to_fit();
                        drop(resp);
                        return Err(BoundedHttpError::Cancelled);
                    }
                    _ = tokio::time::sleep_until(deadline) => {
                        buf.clear();
                        buf.shrink_to_fit();
                        drop(resp);
                        return Err(BoundedHttpError::Timeout {
                            elapsed_ms: start.elapsed().as_millis() as u64,
                        });
                    }
                    res = resp.chunk() => res,
                };

                match next_chunk {
                    Ok(Some(chunk)) => {
                        let new_total = raw_bytes_read.saturating_add(chunk.len());
                        if new_total > limit {
                            buf.clear();
                            buf.shrink_to_fit();
                            drop(resp);
                            return Err(BoundedHttpError::ResponseTooLarge {
                                category: category.label(),
                                limit_bytes: limit,
                                observed_bytes: new_total,
                            });
                        }
                        buf.extend_from_slice(&chunk);
                        raw_bytes_read = new_total;
                        if buf.len() > peak_buffer_bytes {
                            peak_buffer_bytes = buf.len();
                        }
                    }
                    Ok(None) => break,
                    Err(e) => {
                        buf.clear();
                        buf.shrink_to_fit();
                        return Err(BoundedHttpError::MidStreamDisconnect(
                            redact_sensitive_text(&e.to_string()),
                        ));
                    }
                }
            }

            let decompressed_bytes = buf.len();
            Ok(BoundedResponseBody {
                bytes: buf,
                raw_bytes_read,
                decompressed_bytes,
                peak_buffer_bytes,
                content_encoding,
                content_type,
            })
        }
        SupportedEncoding::Gzip => {
            let mut decoder = GzDecoder::new(BoundedVecWriter::new(limit));
            let mut raw_bytes_read = 0usize;
            let mut peak_buffer_bytes = 0usize;
            // Cap raw compressed intake as well (prevents infinite zero-output compressed streams).
            let raw_cap = limit.saturating_mul(2).max(64 * 1024);

            loop {
                let next_chunk = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        decoder.get_mut().clear_and_drop_storage();
                        drop(decoder);
                        drop(resp);
                        return Err(BoundedHttpError::Cancelled);
                    }
                    _ = tokio::time::sleep_until(deadline) => {
                        decoder.get_mut().clear_and_drop_storage();
                        drop(decoder);
                        drop(resp);
                        return Err(BoundedHttpError::Timeout {
                            elapsed_ms: start.elapsed().as_millis() as u64,
                        });
                    }
                    res = resp.chunk() => res,
                };

                match next_chunk {
                    Ok(Some(chunk)) => {
                        raw_bytes_read = raw_bytes_read.saturating_add(chunk.len());
                        if raw_bytes_read > raw_cap {
                            decoder.get_mut().clear_and_drop_storage();
                            drop(decoder);
                            drop(resp);
                            return Err(BoundedHttpError::DecompressionLimitExceeded {
                                category: category.label(),
                                limit_bytes: limit,
                            });
                        }
                        if let Err(e) = decoder.write_all(&chunk) {
                            let exceeded = decoder.get_ref().exceeded;
                            decoder.get_mut().clear_and_drop_storage();
                            drop(decoder);
                            drop(resp);
                            if exceeded {
                                return Err(BoundedHttpError::DecompressionLimitExceeded {
                                    category: category.label(),
                                    limit_bytes: limit,
                                });
                            }
                            return Err(BoundedHttpError::MalformedCompressedBody(e.to_string()));
                        }
                        let cur_len = decoder.get_ref().buf.len();
                        if cur_len > peak_buffer_bytes {
                            peak_buffer_bytes = cur_len;
                        }
                    }
                    Ok(None) => break,
                    Err(e) => {
                        decoder.get_mut().clear_and_drop_storage();
                        return Err(BoundedHttpError::MidStreamDisconnect(
                            redact_sensitive_text(&e.to_string()),
                        ));
                    }
                }
            }

            let writer = match decoder.finish() {
                Ok(w) => w,
                Err(e) => {
                    return Err(if e.to_string().contains("decompression_limit_exceeded") {
                        BoundedHttpError::DecompressionLimitExceeded {
                            category: category.label(),
                            limit_bytes: limit,
                        }
                    } else {
                        BoundedHttpError::MalformedCompressedBody(e.to_string())
                    });
                }
            };
            let cur_len = writer.buf.len();
            if cur_len > peak_buffer_bytes {
                peak_buffer_bytes = cur_len;
            }
            Ok(BoundedResponseBody {
                bytes: writer.buf,
                raw_bytes_read,
                decompressed_bytes: cur_len,
                peak_buffer_bytes,
                content_encoding,
                content_type,
            })
        }
        SupportedEncoding::Deflate => {
            // Read bounded raw deflate stream first (capped at `raw_cap`) so we can decode
            // standard zlib-wrapped RFC 1950 deflate and fall back to raw RFC 1951 deflate.
            let raw_cap = limit.saturating_mul(2).max(64 * 1024);
            let mut raw = Vec::with_capacity(limit.min(16 * 1024));
            loop {
                let next_chunk = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        raw.clear();
                        raw.shrink_to_fit();
                        drop(resp);
                        return Err(BoundedHttpError::Cancelled);
                    }
                    _ = tokio::time::sleep_until(deadline) => {
                        raw.clear();
                        raw.shrink_to_fit();
                        drop(resp);
                        return Err(BoundedHttpError::Timeout {
                            elapsed_ms: start.elapsed().as_millis() as u64,
                        });
                    }
                    res = resp.chunk() => res,
                };
                match next_chunk {
                    Ok(Some(chunk)) => {
                        if raw.len().saturating_add(chunk.len()) > raw_cap {
                            raw.clear();
                            raw.shrink_to_fit();
                            drop(resp);
                            return Err(BoundedHttpError::DecompressionLimitExceeded {
                                category: category.label(),
                                limit_bytes: limit,
                            });
                        }
                        raw.extend_from_slice(&chunk);
                    }
                    Ok(None) => break,
                    Err(e) => {
                        raw.clear();
                        raw.shrink_to_fit();
                        return Err(BoundedHttpError::MidStreamDisconnect(
                            redact_sensitive_text(&e.to_string()),
                        ));
                    }
                }
            }
            let raw_bytes_read = raw.len();

            // Try zlib-wrapped deflate first, then raw deflate.
            let decoded = decode_deflate_bounded(&raw, limit, category.label())?;
            let decompressed_bytes = decoded.len();
            Ok(BoundedResponseBody {
                bytes: decoded,
                raw_bytes_read,
                decompressed_bytes,
                peak_buffer_bytes: decompressed_bytes,
                content_encoding,
                content_type,
            })
        }
    }
}

fn decode_deflate_bounded(
    raw: &[u8],
    limit: usize,
    category: &'static str,
) -> Result<Vec<u8>, BoundedHttpError> {
    let mut zdec = ZlibDecoder::new(BoundedVecWriter::new(limit));
    match zdec.write_all(raw).and_then(|_| zdec.finish()) {
        Ok(w) => return Ok(w.buf),
        Err(e) if e.to_string().contains("decompression_limit_exceeded") => {
            return Err(BoundedHttpError::DecompressionLimitExceeded {
                category,
                limit_bytes: limit,
            });
        }
        Err(_) => {}
    }

    let mut rdec = DeflateDecoder::new(BoundedVecWriter::new(limit));
    match rdec.write_all(raw).and_then(|_| rdec.finish()) {
        Ok(w) => Ok(w.buf),
        Err(e) if e.to_string().contains("decompression_limit_exceeded") => {
            Err(BoundedHttpError::DecompressionLimitExceeded {
                category,
                limit_bytes: limit,
            })
        }
        Err(e) => Err(BoundedHttpError::MalformedCompressedBody(e.to_string())),
    }
}

/// Reads a bounded HTTP response strictly as UTF-8 text, rejecting unexpected binary
/// `Content-Type` payloads before decoding text (Gate 38.2 Phase 9).
pub async fn read_bounded_response_text(
    resp: Response,
    category: ResponseCategory,
    cancel: &CancellationToken,
    timeout: Duration,
) -> Result<String, BoundedHttpError> {
    if let Some(ct_owned) = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
    {
        if is_binary_non_text_content_type(&ct_owned) {
            drop(resp);
            return Err(BoundedHttpError::UnexpectedBinaryContentType(ct_owned));
        }
    }

    let body = read_bounded_response(resp, category, cancel, timeout).await?;
    String::from_utf8(body.bytes)
        .map_err(|e| BoundedHttpError::InvalidUtf8(e.utf8_error().to_string()))
}

/// Result of a safe, SSRF-hardened, bounded direct HTTP probe (Gate 38.2 Phase 8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectProbeMetadata {
    pub requested_url: String,
    pub resolved_url: String,
    pub status_code: u16,
    /// True if HEAD succeeded; false if bounded GET Range fallback was required.
    pub head_succeeded: bool,
    pub used_bounded_get_fallback: bool,
    pub filename: String,
    pub filename_from_content_disposition: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_encoding: Option<String>,
    /// Honest resource size: `Exact` ONLY when uncompressed & authoritative; otherwise `Unknown`.
    pub size: ResourceSize,
    /// Honest resume capability: `ByteExactRange` ONLY when `206 Partial Content` + valid `Content-Range` confirmed.
    pub resume_capability: ResumeCapability,
    pub accept_ranges_claimed: bool,
    pub range_probe_verified: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    pub is_strong_etag: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_modified: Option<String>,
    pub is_direct_download_plausible: bool,
    pub sniffed_hls_manifest: bool,
    pub sniffed_dash_manifest: bool,
    pub sniffed_html_webpage: bool,
    pub bytes_read_during_probe: usize,
}

/// Executes a bounded, SSRF-hardened direct HTTP probe using Gate 38.1's `PinnedSsrfDnsResolver`
/// and 5-hop redirect validator:
/// 1. Validates URL against `policy` (including DNS check).
/// 2. Attempts `HEAD` with `Accept-Encoding: identity`.
/// 3. Falls back to bounded `GET Range: bytes=0-1023` when `HEAD` is unsupported or to verify
///    real HTTP 206 byte-range capability without ever downloading the full resource.
/// 4. Sanitizes `Content-Disposition` (never trusted as a filesystem path).
/// 5. Never claims `ResourceSize::Exact` on compressed or unknown-length streams.
pub async fn probe_direct_http_bounded(
    raw_url: &str,
    policy: UrlSecurityPolicy,
    cancel: &CancellationToken,
    timeout: Duration,
) -> Result<DirectProbeMetadata, BoundedHttpError> {
    let client = build_secure_http_client(policy)
        .map_err(|e| BoundedHttpError::NetworkError(redact_sensitive_text(&e.to_string())))?;
    probe_direct_http_with_client(&client, raw_url, policy, cancel, timeout).await
}

/// Same as `probe_direct_http_bounded`, accepting a pre-built SSRF-hardened `reqwest::Client`.
pub async fn probe_direct_http_with_client(
    client: &Client,
    raw_url: &str,
    policy: UrlSecurityPolicy,
    cancel: &CancellationToken,
    timeout: Duration,
) -> Result<DirectProbeMetadata, BoundedHttpError> {
    if cancel.is_cancelled() {
        return Err(BoundedHttpError::Cancelled);
    }

    let start = Instant::now();
    let deadline = tokio::time::Instant::now() + timeout;

    // 1. Validate URL + DNS upfront under Gate 38.1 SSRF policy.
    let validated = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(BoundedHttpError::Cancelled),
        _ = tokio::time::sleep_until(deadline) => {
            return Err(BoundedHttpError::Timeout {
                elapsed_ms: start.elapsed().as_millis() as u64,
            });
        }
        res = validate_url_with_policy(raw_url, policy) => res,
    }
    .map_err(|e| BoundedHttpError::SsrfOrRedirectBlocked(redact_sensitive_text(&e.to_string())))?;

    let target_str = validated.url.to_string();

    // 2. Attempt HEAD first.
    let head_fut = client
        .head(&target_str)
        .header(ACCEPT_ENCODING, "identity")
        .send();

    let head_res = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(BoundedHttpError::Cancelled),
        _ = tokio::time::sleep_until(deadline) => {
            return Err(BoundedHttpError::Timeout {
                elapsed_ms: start.elapsed().as_millis() as u64,
            });
        }
        res = head_fut => res,
    };

    let mut head_succeeded = false;
    let mut resolved_url = target_str.clone();
    let mut status_code = 0u16;
    let mut content_type: Option<String> = None;
    let mut content_encoding: Option<String> = None;
    let mut content_length: Option<u64> = None;
    let mut filename_cd: Option<String> = None;
    let mut accept_ranges_claimed = false;
    let mut etag: Option<String> = None;
    let mut last_modified: Option<String> = None;
    let mut need_get_fallback = false;

    match head_res {
        Ok(resp) => {
            let st = resp.status();
            status_code = st.as_u16();
            resolved_url = resp.url().to_string();

            if st.is_success() {
                head_succeeded = true;
                extract_probe_headers(
                    resp.headers(),
                    &mut content_type,
                    &mut content_encoding,
                    &mut content_length,
                    &mut filename_cd,
                    &mut accept_ranges_claimed,
                    &mut etag,
                    &mut last_modified,
                );
                // Verify claimed range support or sniff manifest/unknown content with bounded GET.
                if accept_ranges_claimed || content_length.is_none() {
                    need_get_fallback = true;
                }
            } else if matches!(
                st,
                StatusCode::METHOD_NOT_ALLOWED
                    | StatusCode::NOT_IMPLEMENTED
                    | StatusCode::BAD_REQUEST
                    | StatusCode::FORBIDDEN
            ) {
                need_get_fallback = true;
            } else {
                return Err(BoundedHttpError::HttpStatus(st.as_u16()));
            }
        }
        Err(e) => {
            let msg = redact_sensitive_text(&e.to_string());
            if is_ssrf_or_redirect_error(&msg) {
                return Err(BoundedHttpError::SsrfOrRedirectBlocked(msg));
            }
            if e.is_timeout() {
                return Err(BoundedHttpError::Timeout {
                    elapsed_ms: start.elapsed().as_millis() as u64,
                });
            }
            // Retry with bounded GET fallback if HEAD was rejected/reset by server.
            need_get_fallback = true;
        }
    }

    let mut range_probe_verified = false;
    let mut bytes_read_during_probe = 0usize;
    let mut sniff_bytes: Vec<u8> = Vec::new();
    let mut used_bounded_get_fallback = false;

    // 3. Bounded GET fallback (`Range: bytes=0-1023`, read at most 1024 bytes, NEVER full body!).
    if need_get_fallback {
        used_bounded_get_fallback = true;
        let get_target = if head_succeeded {
            resolved_url.as_str()
        } else {
            target_str.as_str()
        };
        let range_hdr = format!("bytes=0-{}", DIRECT_PROBE_RANGE_BYTES - 1);
        let get_fut = client
            .get(get_target)
            .header(RANGE, range_hdr)
            .header(ACCEPT_ENCODING, "identity")
            .send();

        let get_res = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(BoundedHttpError::Cancelled),
            _ = tokio::time::sleep_until(deadline) => {
                return Err(BoundedHttpError::Timeout {
                    elapsed_ms: start.elapsed().as_millis() as u64,
                });
            }
            res = get_fut => res,
        };

        match get_res {
            Ok(mut resp) => {
                let st = resp.status();
                status_code = st.as_u16();
                resolved_url = resp.url().to_string();

                if !st.is_success() {
                    if !head_succeeded {
                        return Err(BoundedHttpError::HttpStatus(st.as_u16()));
                    }
                } else {
                    let mut get_cl: Option<u64> = None;
                    extract_probe_headers(
                        resp.headers(),
                        &mut content_type,
                        &mut content_encoding,
                        &mut get_cl,
                        &mut filename_cd,
                        &mut accept_ranges_claimed,
                        &mut etag,
                        &mut last_modified,
                    );

                    if st == StatusCode::PARTIAL_CONTENT {
                        if let Some(cr) = resp
                            .headers()
                            .get(CONTENT_RANGE)
                            .and_then(|v| v.to_str().ok())
                        {
                            if let Some((r_start, r_end, parsed_total)) =
                                parse_content_range_bounds(cr)
                            {
                                if r_start == 0 && r_end < DIRECT_PROBE_RANGE_BYTES as u64 {
                                    range_probe_verified = true;
                                }
                                if let Some(total) = parsed_total {
                                    content_length = Some(total);
                                }
                            }
                        }
                    } else if st == StatusCode::OK {
                        // Server ignored Range header; do NOT treat as range-resumable.
                        range_probe_verified = false;
                        if content_length.is_none() {
                            content_length = get_cl;
                        }
                    }

                    // Sniff AT MOST `DIRECT_PROBE_RANGE_BYTES` (1 KiB) and IMMEDIATELY drop response
                    // so a 500 MiB `200 OK` server NEVER gets downloaded during metadata probing (PRB-08).
                    while sniff_bytes.len() < DIRECT_PROBE_RANGE_BYTES {
                        let chunk_res = tokio::select! {
                            biased;
                            _ = cancel.cancelled() => {
                                drop(resp);
                                return Err(BoundedHttpError::Cancelled);
                            }
                            _ = tokio::time::sleep_until(deadline) => {
                                drop(resp);
                                return Err(BoundedHttpError::Timeout {
                                    elapsed_ms: start.elapsed().as_millis() as u64,
                                });
                            }
                            c = resp.chunk() => c,
                        };
                        match chunk_res {
                            Ok(Some(chunk)) => {
                                let take =
                                    (DIRECT_PROBE_RANGE_BYTES - sniff_bytes.len()).min(chunk.len());
                                sniff_bytes.extend_from_slice(&chunk[..take]);
                                bytes_read_during_probe =
                                    bytes_read_during_probe.saturating_add(take);
                                if sniff_bytes.len() >= DIRECT_PROBE_RANGE_BYTES {
                                    break;
                                }
                            }
                            Ok(None) | Err(_) => break,
                        }
                    }
                    // Explicitly drop response immediately to close/abort any remaining server body.
                    drop(resp);
                }
            }
            Err(e) => {
                let msg = redact_sensitive_text(&e.to_string());
                if is_ssrf_or_redirect_error(&msg) {
                    return Err(BoundedHttpError::SsrfOrRedirectBlocked(msg));
                }
                if e.is_timeout() {
                    return Err(BoundedHttpError::Timeout {
                        elapsed_ms: start.elapsed().as_millis() as u64,
                    });
                }
                if !head_succeeded {
                    return Err(BoundedHttpError::NetworkError(msg));
                }
            }
        }
    }

    // 4. Honest size accuracy: compressed or missing length MUST report `ResourceSize::Unknown`.
    let is_compressed = content_encoding
        .as_deref()
        .map(|ce| !ce.eq_ignore_ascii_case("identity"))
        .unwrap_or(false);
    let size = if is_compressed {
        ResourceSize::Unknown
    } else if let Some(len) = content_length {
        ResourceSize::Exact(len)
    } else {
        ResourceSize::Unknown
    };

    // 5. Honest resume capability: NEVER trust `Accept-Ranges` alone without `206` confirmation.
    let resume_capability = if range_probe_verified && !is_compressed {
        ResumeCapability::ByteExactRange
    } else {
        ResumeCapability::RestartOnly
    };

    // 6. Content sniffing for HLS / DASH / HTML webpage distinction.
    let sniff_str = String::from_utf8_lossy(&sniff_bytes);
    let sniff_trimmed = sniff_str.trim_start_matches('\u{feff}').trim_start();
    let lower_ct = content_type
        .as_deref()
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

    let sniffed_hls_manifest = sniff_trimmed.starts_with("#EXTM3U")
        || lower_ct == "application/vnd.apple.mpegurl"
        || lower_ct == "application/x-mpegurl";
    let sniffed_dash_manifest =
        sniff_trimmed.contains("<MPD") || lower_ct == "application/dash+xml";
    let sniffed_html_webpage = !sniffed_hls_manifest
        && !sniffed_dash_manifest
        && (lower_ct == "text/html"
            || lower_ct == "application/xhtml+xml"
            || sniff_trimmed
                .to_ascii_lowercase()
                .starts_with("<!doctype html")
            || sniff_trimmed.to_ascii_lowercase().starts_with("<html"));

    let filename_from_content_disposition = filename_cd.is_some();
    let raw_filename = filename_cd.unwrap_or_else(|| extract_url_fallback_filename(&resolved_url));
    let filename = sanitize_filename(&raw_filename);

    let is_strong_etag = etag.as_ref().map(|e| !e.starts_with("W/")).unwrap_or(false);

    let is_direct_download_plausible = !sniffed_hls_manifest
        && !sniffed_dash_manifest
        && (!sniffed_html_webpage || filename_from_content_disposition);

    Ok(DirectProbeMetadata {
        requested_url: raw_url.trim().to_string(),
        resolved_url,
        status_code,
        head_succeeded,
        used_bounded_get_fallback,
        filename,
        filename_from_content_disposition,
        content_type: content_type.map(|ct| {
            ct.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase()
        }),
        content_encoding,
        size,
        resume_capability,
        accept_ranges_claimed,
        range_probe_verified,
        etag,
        is_strong_etag,
        last_modified,
        is_direct_download_plausible,
        sniffed_hls_manifest,
        sniffed_dash_manifest,
        sniffed_html_webpage,
        bytes_read_during_probe,
    })
}

#[allow(clippy::too_many_arguments)]
fn extract_probe_headers(
    headers: &reqwest::header::HeaderMap,
    content_type: &mut Option<String>,
    content_encoding: &mut Option<String>,
    content_length: &mut Option<u64>,
    filename_cd: &mut Option<String>,
    accept_ranges_claimed: &mut bool,
    etag: &mut Option<String>,
    last_modified: &mut Option<String>,
) {
    if let Some(ct) = headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()) {
        *content_type = Some(ct.trim().to_string());
    }
    if let Some(ce) = headers.get(CONTENT_ENCODING).and_then(|v| v.to_str().ok()) {
        let trimmed = ce.trim().to_ascii_lowercase();
        if !trimmed.is_empty() {
            *content_encoding = Some(trimmed);
        }
    }
    if let Some(cl) = headers
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
    {
        *content_length = Some(cl);
    }
    if filename_cd.is_none() {
        if let Some(cd) = headers
            .get(CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok())
        {
            *filename_cd = parse_content_disposition_filename(cd);
        }
    }
    if let Some(ar) = headers.get("accept-ranges").and_then(|v| v.to_str().ok()) {
        if ar.trim().eq_ignore_ascii_case("bytes") {
            *accept_ranges_claimed = true;
        }
    }
    if let Some(et) = headers.get(ETAG).and_then(|v| v.to_str().ok()) {
        *etag = Some(et.trim().to_string());
    }
    if let Some(lm) = headers.get(LAST_MODIFIED).and_then(|v| v.to_str().ok()) {
        *last_modified = Some(lm.trim().to_string());
    }
}

fn is_ssrf_or_redirect_error(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("ssrf")
        || lower.contains("restricted")
        || lower.contains("too many http redirects")
        || lower.contains("redirect")
        || lower.contains("dns rebinding")
        || lower.contains("disallowed scheme")
}

fn extract_url_fallback_filename(url_str: &str) -> String {
    if let Ok(parsed) = url::Url::parse(url_str) {
        if let Some(mut segs) = parsed.path_segments() {
            if let Some(last) = segs.rfind(|s| !s.is_empty()) {
                return crate::engine::probe::percent_decode_str(last)
                    .unwrap_or_else(|| last.to_string());
            }
        }
    }
    "download.bin".to_string()
}
