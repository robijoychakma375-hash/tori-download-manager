use reqwest::header::{
    ACCEPT_ENCODING, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, ETAG, LAST_MODIFIED, RANGE,
};
use reqwest::Client;
use url::Url;

use crate::error::{EngineError, Result};

#[derive(Debug, Clone)]
pub struct ProbeResult {
    pub resolved_url: String,
    pub filename: String,
    pub has_filename_from_header: bool,
    pub content_type: Option<String>,
    pub total_bytes: Option<u64>,
    pub supports_ranges: bool,
    pub etag: Option<String>,
    pub is_strong_etag: bool,
    pub last_modified: Option<String>,
}

pub async fn probe_url(client: &Client, raw_url: &str) -> Result<ProbeResult> {
    probe_url_with_options(client, raw_url, None, None).await
}

pub async fn probe_url_with_referer(
    client: &Client,
    raw_url: &str,
    referer: Option<&str>,
) -> Result<ProbeResult> {
    probe_url_with_options(client, raw_url, referer, None).await
}

pub async fn probe_url_with_options(
    client: &Client,
    raw_url: &str,
    referer: Option<&str>,
    user_agent: Option<&str>,
) -> Result<ProbeResult> {
    let trimmed = raw_url.trim();

    // Magnet links
    if trimmed.starts_with("magnet:") {
        let parsed = crate::torrent::parse_magnet_uri(trimmed)?;
        let has_header = parsed.display_name.is_some();
        let name = parsed
            .display_name
            .unwrap_or_else(|| format!("magnet_{}", &parsed.info_hash_hex[..8]));
        return Ok(ProbeResult {
            resolved_url: trimmed.to_string(),
            filename: name,
            has_filename_from_header: has_header,
            content_type: None,
            total_bytes: parsed.exact_length,
            supports_ranges: true,
            etag: None,
            is_strong_etag: false,
            last_modified: None,
        });
    }

    // Local .torrent files (file:// or raw path)
    if trimmed.starts_with("file://")
        || (trimmed.ends_with(".torrent") && std::path::Path::new(trimmed).exists())
    {
        let path = if let Some(stripped) = trimmed.strip_prefix("file:///") {
            stripped
        } else if let Some(stripped) = trimmed.strip_prefix("file://") {
            stripped
        } else {
            trimmed
        };
        if let Ok(meta) = crate::torrent::parse_torrent_file(path) {
            return Ok(ProbeResult {
                resolved_url: trimmed.to_string(),
                filename: meta.name,
                has_filename_from_header: true,
                content_type: None,
                total_bytes: Some(meta.total_bytes),
                supports_ranges: true,
                etag: None,
                is_strong_etag: false,
                last_modified: None,
            });
        }
    }

    // Live stream protocols (RTSP, RTMP, SRT, RIST, RTP, UDP, MMS)
    if let Some(proto) = crate::live::detect_live_protocol(trimmed) {
        let stream_name = if let Ok(u) = Url::parse(trimmed) {
            let path = u.path().trim_matches('/');
            if !path.is_empty() {
                let segment = path.split('/').next_back().unwrap_or("live");
                let clean = sanitize_filename(segment);
                if clean.is_empty() || clean == "_" {
                    format!("{}_stream.mp4", proto.as_str())
                } else if !clean.contains('.') {
                    format!("{}.mp4", clean)
                } else {
                    clean
                }
            } else {
                format!("{}_stream.mp4", proto.as_str())
            }
        } else {
            format!("{}_stream.mp4", proto.as_str())
        };

        return Ok(ProbeResult {
            resolved_url: trimmed.to_string(),
            filename: stream_name,
            has_filename_from_header: false,
            content_type: None,
            total_bytes: None,
            supports_ranges: false,
            etag: None,
            is_strong_etag: false,
            last_modified: None,
        });
    }

    let parsed_url = Url::parse(raw_url).map_err(|e| EngineError::InvalidUrl(e.to_string()))?;
    if parsed_url.scheme() != "http" && parsed_url.scheme() != "https" {
        return Err(EngineError::InvalidUrl(format!(
            "Unsupported protocol '{}', only HTTP, HTTPS, magnet, and live streams (RTSP, RTMP, SRT, RIST, RTP, UDP, MMS) are supported",
            parsed_url.scheme()
        )));
    }

    // Explicitly reject video portal webpage URLs (e.g. YouTube watch pages) that are not direct media streams
    let lower_raw = trimmed.to_lowercase();
    if (lower_raw.contains("youtube.com/watch") || lower_raw.contains("youtu.be/"))
        && !lower_raw.contains(".mp4")
        && !lower_raw.contains(".m3u8")
        && !lower_raw.contains(".mpd")
    {
        return Err(EngineError::InvalidUrl(
            "Video watch page URLs cannot be downloaded directly. TORI requires a direct playable media stream, HLS (.m3u8), or DASH (.mpd) URL."
                .to_string(),
        ));
    }

    // Attempt 1: HEAD request (bounded to 4s so slow/ignored HEAD does not delay handoff)
    let mut head_req = client
        .head(raw_url)
        .header(ACCEPT_ENCODING, "identity")
        .timeout(std::time::Duration::from_secs(4));
    head_req = crate::engine::referer::apply_referer(head_req, referer, raw_url);
    head_req = crate::engine::user_agent::apply_user_agent(head_req, user_agent);
    let head_response = head_req.send().await;

    let mut can_use_head = false;
    let mut resolved_url = raw_url.to_string();
    let mut filename_from_header: Option<String> = None;
    let mut head_content_length: Option<u64> = None;
    let mut head_etag: Option<String> = None;
    let mut head_last_modified: Option<String> = None;
    let mut head_accept_ranges_bytes = false;
    let mut response_content_type: Option<String> = None;

    if let Ok(resp) = head_response {
        let status = resp.status();
        resolved_url = resp.url().to_string();

        if status.is_success() {
            can_use_head = true;
            let headers = resp.headers();

            if let Some(ct) = headers
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
            {
                response_content_type = Some(ct.to_string());
            }

            if let Some(cd) = headers
                .get(CONTENT_DISPOSITION)
                .and_then(|v| v.to_str().ok())
            {
                filename_from_header = parse_content_disposition_filename(cd);
            }

            if let Some(cl) = headers.get(CONTENT_LENGTH).and_then(|v| v.to_str().ok()) {
                head_content_length = cl.trim().parse::<u64>().ok();
            }

            if let Some(et) = headers.get(ETAG).and_then(|v| v.to_str().ok()) {
                head_etag = Some(et.trim().to_string());
            }

            if let Some(lm) = headers.get(LAST_MODIFIED).and_then(|v| v.to_str().ok()) {
                head_last_modified = Some(lm.trim().to_string());
            }

            if let Some(ar) = headers.get("accept-ranges").and_then(|v| v.to_str().ok()) {
                if ar.trim().eq_ignore_ascii_case("bytes") {
                    head_accept_ranges_bytes = true;
                }
            }
        }
    }

    // Now, verify actual byte range support with GET Range: bytes=0-0
    // As mandated by RFC 9110 & TDM architecture: do not rely on Accept-Ranges alone.
    let mut range_attempts = 0;
    let range_probe = loop {
        let probe_target_url = if can_use_head { &resolved_url } else { raw_url };
        let mut req = client
            .get(probe_target_url)
            .header(RANGE, "bytes=0-0")
            .header(ACCEPT_ENCODING, "identity")
            .timeout(std::time::Duration::from_secs(12));
        req = crate::engine::referer::apply_referer(req, referer, probe_target_url);
        req = crate::engine::user_agent::apply_user_agent(req, user_agent);

        match req.send().await {
            Ok(resp)
                if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS
                    && range_attempts < 3 =>
            {
                range_attempts += 1;
                tokio::time::sleep(std::time::Duration::from_millis(100 * range_attempts)).await;
            }
            res => break res,
        }
    };

    let mut supports_ranges = false;
    let mut total_bytes = head_content_length;
    let mut final_etag = head_etag;
    let mut final_last_modified = head_last_modified;

    match range_probe {
        Ok(resp) => {
            let status = resp.status();
            resolved_url = resp.url().to_string();
            let headers = resp.headers();

            if let Some(ct) = headers
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
            {
                response_content_type = Some(ct.to_string());
            }

            if filename_from_header.is_none() {
                if let Some(cd) = headers
                    .get(CONTENT_DISPOSITION)
                    .and_then(|v| v.to_str().ok())
                {
                    filename_from_header = parse_content_disposition_filename(cd);
                }
            }

            if let Some(et) = headers.get(ETAG).and_then(|v| v.to_str().ok()) {
                final_etag = Some(et.trim().to_string());
            }

            if let Some(lm) = headers.get(LAST_MODIFIED).and_then(|v| v.to_str().ok()) {
                final_last_modified = Some(lm.trim().to_string());
            }

            if status == reqwest::StatusCode::PARTIAL_CONTENT {
                // Verify the server actually honored `Range: bytes=0-0` instead of returning
                // the full body or a malformed Content-Range with HTTP 206.
                if let Some(cr) = headers.get(CONTENT_RANGE).and_then(|v| v.to_str().ok()) {
                    if let Some((start, end, parsed_total)) = parse_content_range_bounds(cr) {
                        if let Some(t) = parsed_total {
                            total_bytes = Some(t);
                        } else if start == 0 && end > 0 {
                            total_bytes = total_bytes.or_else(|| end.checked_add(1));
                        }

                        if start == 0 && end == 0 {
                            supports_ranges = true;
                        } else {
                            tracing::warn!(
                                "Probe received HTTP 206 for Range bytes=0-0 with unexpected Content-Range '{}'; disabling multi-chunk Range mode and falling back to single-stream",
                                cr
                            );
                            supports_ranges = false;
                        }
                    } else {
                        tracing::warn!(
                            "Probe received HTTP 206 with malformed Content-Range '{}'; disabling multi-chunk Range mode",
                            cr
                        );
                        supports_ranges = false;
                    }
                } else {
                    tracing::warn!(
                        "Probe received HTTP 206 without Content-Range header; disabling multi-chunk Range mode"
                    );
                    supports_ranges = false;
                }
            } else if status == reqwest::StatusCode::OK {
                // Server returned 200 OK: ignored Range header, single stream only
                supports_ranges = false;
                if total_bytes.is_none() {
                    if let Some(cl) = headers.get(CONTENT_LENGTH).and_then(|v| v.to_str().ok()) {
                        total_bytes = cl.trim().parse::<u64>().ok();
                    }
                }
            } else if !status.is_success() {
                return Err(EngineError::HttpStatus(status.as_u16()));
            }
        }
        Err(e) => {
            if !can_use_head {
                return Err(EngineError::Http(e));
            }
            // If HEAD worked but range GET failed with network error, consider non-resumable
            supports_ranges = false;
        }
    }

    let is_strong_etag = final_etag
        .as_ref()
        .map(|e| !e.starts_with("W/"))
        .unwrap_or(false);

    let is_hls =
        resolved_url.to_lowercase().contains(".m3u8") || raw_url.to_lowercase().contains(".m3u8");
    let is_dash =
        resolved_url.to_lowercase().contains(".mpd") || raw_url.to_lowercase().contains(".mpd");

    let has_filename_header = filename_from_header.is_some();
    if !is_hls && !is_dash {
        if let Some(ref ct) = response_content_type {
            let lower_ct = ct.to_lowercase();
            let lower_url = resolved_url.to_lowercase();
            let is_html_mime = lower_ct.starts_with("text/html")
                || lower_ct.starts_with("application/xhtml")
                || lower_ct.starts_with("text/vnd.wap.wml");
            let has_explicit_html_ext = lower_url.ends_with(".html") || lower_url.ends_with(".htm");

            if is_html_mime && !has_filename_header && !has_explicit_html_ext {
                return Err(EngineError::InvalidUrl(
                    "URL returned an HTML webpage rather than a direct media stream or downloadable file. Webpage URLs cannot be downloaded directly as media."
                        .to_string(),
                ));
            }
        }
    }

    let has_filename_from_header = filename_from_header.is_some();
    let filename = filename_from_header.unwrap_or_else(|| extract_filename_from_url(&resolved_url));
    let (final_total_bytes, final_supports_ranges) = if is_hls || is_dash {
        (None, true)
    } else {
        (
            total_bytes,
            (supports_ranges && head_accept_ranges_bytes) || supports_ranges,
        )
    };

    Ok(ProbeResult {
        resolved_url,
        filename: sanitize_filename(&filename),
        has_filename_from_header,
        content_type: response_content_type
            .as_deref()
            .and_then(normalize_content_type),
        total_bytes: final_total_bytes,
        supports_ranges: final_supports_ranges,
        etag: final_etag,
        is_strong_etag,
        last_modified: final_last_modified,
    })
}

fn normalize_content_type(ct: &str) -> Option<String> {
    let media_type = ct.split(';').next()?.trim().to_ascii_lowercase();
    if media_type.is_empty() {
        None
    } else {
        Some(media_type)
    }
}

pub fn parse_content_range_total(content_range: &str) -> Option<u64> {
    // Example format: "bytes 0-0/1048576" or "bytes 0-1023/*"
    let parts: Vec<&str> = content_range.split('/').collect();
    if parts.len() == 2 {
        let total_str = parts[1].trim();
        if total_str != "*" {
            return total_str.parse::<u64>().ok();
        }
    }
    None
}

pub fn parse_content_range_bounds(content_range: &str) -> Option<(u64, u64, Option<u64>)> {
    // "bytes 0-499/1234" -> (0, 499, Some(1234))
    let clean = content_range.trim();
    let prefix = clean.get(..6)?;
    if !prefix.eq_ignore_ascii_case("bytes ") {
        return None;
    }
    let after_bytes = clean[6..].trim();
    let slash_parts: Vec<&str> = after_bytes.split('/').collect();
    if slash_parts.len() != 2 {
        return None;
    }
    let range_parts: Vec<&str> = slash_parts[0].split('-').collect();
    if range_parts.len() != 2 {
        return None;
    }
    let start = range_parts[0].trim().parse::<u64>().ok()?;
    let end = range_parts[1].trim().parse::<u64>().ok()?;
    if start > end {
        return None;
    }
    let total = if slash_parts[1].trim() == "*" {
        None
    } else {
        let parsed = slash_parts[1].trim().parse::<u64>().ok()?;
        if parsed == 0 || end >= parsed {
            return None;
        }
        Some(parsed)
    };
    Some((start, end, total))
}

fn split_header_params(header: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut in_quotes = false;
    let mut escaped = false;

    for (idx, ch) in header.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_quotes && ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if ch == ';' && !in_quotes {
            parts.push(&header[start..idx]);
            start = idx + 1;
        }
    }
    parts.push(&header[start..]);
    parts
}

fn unescape_quoted_header_value(val: &str) -> String {
    let trimmed = val.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        let inner = &trimmed[1..trimmed.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                if let Some(next) = chars.next() {
                    // Only unescape quoted-pair characters (`\"` / `\\`) so raw Windows paths retain `\`.
                    if next == '"' || next == '\\' {
                        out.push(next);
                    } else {
                        out.push('\\');
                        out.push(next);
                    }
                } else {
                    out.push('\\');
                }
            } else {
                out.push(c);
            }
        }
        return out;
    }
    if trimmed.len() >= 2 && trimmed.starts_with('\'') && trimmed.ends_with('\'') {
        return trimmed[1..trimmed.len() - 1].to_string();
    }
    trimmed.to_string()
}

/// Rejects NUL/control bytes, strips directory/drive prefixes, and drops `.` / `..` / empty names.
pub fn extract_safe_header_filename_candidate(raw: &str) -> Option<String> {
    if raw
        .chars()
        .any(|c| c == '\0' || (c as u32) < 32 || c == '\x7f')
    {
        return None;
    }

    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut basename = trimmed.rsplit(['/', '\\']).next()?.trim();
    let bytes = basename.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        basename = basename[2..].rsplit(['/', '\\']).next()?.trim();
    }

    if basename.is_empty()
        || basename == "."
        || basename == ".."
        || basename.chars().all(|c| c == '.' || c.is_whitespace())
    {
        return None;
    }

    Some(basename.to_string())
}

fn decode_rfc5987_ext_value(raw: &str) -> Option<String> {
    let unquoted = raw.trim().trim_matches('"').trim();
    if let Some(first_quote) = unquoted.find('\'') {
        let charset = unquoted[..first_quote].trim();
        let after_first = &unquoted[first_quote + 1..];
        if let Some(second_quote) = after_first.find('\'') {
            let value_part = &after_first[second_quote + 1..];
            let decoded_bytes = percent_decode_bytes(value_part);
            if charset.eq_ignore_ascii_case("iso-8859-1") || charset.eq_ignore_ascii_case("latin1")
            {
                return Some(decoded_bytes.into_iter().map(|b| b as char).collect());
            }
            return String::from_utf8(decoded_bytes).ok();
        }
    }
    percent_decode_str(unquoted)
}

pub fn parse_content_disposition_filename(cd: &str) -> Option<String> {
    let mut ext_candidate: Option<String> = None;
    let mut basic_candidate: Option<String> = None;

    for part in split_header_params(cd) {
        let Some((raw_key, raw_val)) = part.split_once('=') else {
            continue;
        };
        let key = raw_key.trim().to_ascii_lowercase();
        let val = raw_val.trim();

        if key == "filename*" {
            if let Some(decoded) = decode_rfc5987_ext_value(val) {
                if let Some(safe) = extract_safe_header_filename_candidate(&decoded) {
                    ext_candidate = Some(safe);
                }
            }
        } else if key == "filename" {
            let unquoted = unescape_quoted_header_value(val);
            if let Some(safe) = extract_safe_header_filename_candidate(&unquoted) {
                if basic_candidate.is_none() {
                    basic_candidate = Some(safe);
                }
            }
        }
    }

    // RFC 6266: `filename*` takes precedence over `filename` regardless of parameter order.
    ext_candidate.or(basic_candidate)
}

fn percent_decode_bytes(s: &str) -> Vec<u8> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let h1 = (bytes[i + 1] as char).to_digit(16);
            let h2 = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h1), Some(h2)) = (h1, h2) {
                out.push(((h1 << 4) | h2) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

pub fn percent_decode_str(s: &str) -> Option<String> {
    String::from_utf8(percent_decode_bytes(s)).ok()
}

fn extract_filename_from_url(url_str: &str) -> String {
    if let Ok(parsed) = Url::parse(url_str) {
        if let Some(mut segments) = parsed.path_segments() {
            if let Some(last) = segments.rfind(|s| !s.is_empty()) {
                if let Some(decoded) = percent_decode_str(last) {
                    return decoded;
                }
                return last.to_string();
            }
        }
    }
    "download.bin".to_string()
}

pub fn sanitize_filename(name: &str) -> String {
    let forbidden = ['/', '\\', ':', '*', '?', '"', '<', '>', '|'];
    let mut clean: String = name
        .chars()
        .filter(|&c| {
            // Strip Unicode BiDi override/embedding/isolate controls that can spoof extensions
            !matches!(
                c,
                '\u{061C}'
                    | '\u{200E}'
                    | '\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2066}'..='\u{2069}'
            )
        })
        .map(|c| {
            if forbidden.contains(&c) || (c as u32) < 32 || c == '\x7f' {
                '_'
            } else {
                c
            }
        })
        .collect();

    // Trim whitespace and trailing dots (illegal on Windows)
    clean = clean.trim().trim_end_matches('.').trim().to_string();
    if clean.is_empty() {
        return "download.bin".to_string();
    }

    // Windows reserved device names (check trimmed stem to catch e.g. "CON .txt")
    let reserved = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];

    let stem = match clean.find('.') {
        Some(idx) => clean[..idx].trim(),
        None => clean.trim(),
    };

    if reserved.iter().any(|&r| stem.eq_ignore_ascii_case(r)) {
        clean = format!("_{}", clean);
    }

    if clean.len() > 255 {
        let mut end = 255;
        while !clean.is_char_boundary(end) {
            end -= 1;
        }
        clean.truncate(end);
        clean = clean.trim().trim_end_matches('.').trim().to_string();
        if clean.is_empty() {
            return "download.bin".to_string();
        }
    }

    clean
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_filename_windows_reserved_and_illegal() {
        assert_eq!(sanitize_filename("CON.txt"), "_CON.txt");
        assert_eq!(sanitize_filename("prn.tar.gz"), "_prn.tar.gz");
        assert_eq!(
            sanitize_filename("my:video*file?.mp4"),
            "my_video_file_.mp4"
        );
        assert_eq!(sanitize_filename("trailing_dots..."), "trailing_dots");
        assert_eq!(sanitize_filename("   "), "download.bin");
        assert_eq!(sanitize_filename("nul"), "_nul");
    }

    #[test]
    fn test_sanitize_filename_char_boundary_truncation() {
        // Multi-byte Unicode characters (crab emoji: 4 bytes)
        // With 1 byte prefix 'a' + 70 crabs (280 bytes) = 281 bytes.
        // Byte 255 is within the 64th crab (bytes 253..257).
        // Must truncate safely to byte 253 without panicking!
        let input = format!("a{}", "🦀".repeat(70));
        let sanitized = sanitize_filename(&input);
        assert!(sanitized.len() <= 255);
        assert_eq!(sanitized.len(), 253);
        assert!(sanitized.starts_with('a'));

        // Japanese characters (3 bytes each)
        let jp_input = format!("b{}", "日本語".repeat(40));
        let jp_sanitized = sanitize_filename(&jp_input);
        assert!(jp_sanitized.len() <= 255);
        assert!(jp_sanitized.starts_with('b'));
    }

    #[test]
    fn test_sanitize_filename_security_path_traversal_and_nul() {
        // Path traversal attempts
        assert_eq!(sanitize_filename("../../etc/passwd"), ".._.._etc_passwd");
        assert_eq!(
            sanitize_filename("..\\..\\windows\\system32\\cmd.exe"),
            ".._.._windows_system32_cmd.exe"
        );
        assert_eq!(sanitize_filename(".."), "download.bin");
        assert_eq!(sanitize_filename("..."), "download.bin");

        // NUL bytes and control characters
        assert_eq!(sanitize_filename("evil\0file.exe"), "evil_file.exe");
        assert_eq!(sanitize_filename("file\r\nname.txt"), "file__name.txt");

        // Windows reserved devices with extensions
        assert_eq!(sanitize_filename("aux.json"), "_aux.json");
        assert_eq!(sanitize_filename("com1.txt"), "_com1.txt");
        assert_eq!(sanitize_filename("lpt9.bin"), "_lpt9.bin");
    }

    #[test]
    fn test_percent_decode_and_extract_filename() {
        // Unicode percent decoding
        let u1 = "https://example.com/unicode_%E6%97%A5%E6%9C%AC%E8%AA%9E_test.zip";
        assert_eq!(extract_filename_from_url(u1), "unicode_日本語_test.zip");

        // Preservation of '+' and '&' in URL paths
        let u2 = "https://example.com/file+with+plus&and.bin";
        assert_eq!(extract_filename_from_url(u2), "file+with+plus&and.bin");

        // Invalid percent encoding fallback
        assert!(percent_decode_str("test%FF%FEinvalid").is_none());

        // Fallback for empty segment
        assert_eq!(
            extract_filename_from_url("https://example.com/"),
            "download.bin"
        );
    }

    #[tokio::test]
    async fn test_probe_rejects_youtube_watch_urls() {
        let client = reqwest::Client::new();
        let res = probe_url(&client, "https://www.youtube.com/watch?v=dQw4w9WgXcQ").await;
        assert!(res.is_err());
        let err = res.err().unwrap().to_string();
        assert!(err.contains("Video watch page URLs cannot be downloaded directly"));
    }

    #[tokio::test]
    async fn test_probe_rejects_html_webpage_responses() {
        use tokio::io::AsyncWriteExt;
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        tokio::spawn(async move {
            use tokio::io::AsyncReadExt;
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut buf = [0u8; 1024];
                let _ = socket.read(&mut buf).await;
                let html = "<!DOCTYPE html><html><body>Article Page</body></html>";
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    html.len(),
                    html
                );
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
            }
        });

        let client = reqwest::Client::new();
        let test_url = format!("http://127.0.0.1:{}/article_news_item", port);
        let res = probe_url(&client, &test_url).await;
        assert!(res.is_err());
        let err = res.err().unwrap().to_string();
        assert!(err.contains("URL returned an HTML webpage rather than a direct media stream"));
    }
}
