use std::fs;
use std::path::{Component, Path, PathBuf, Prefix};

use url::Url;

use crate::v2::error::V2Error;

const WINDOWS_RESERVED_DEVICE_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

const FORBIDDEN_FILENAME_CHARS: &[char] = &['/', '\\', ':', '*', '?', '"', '<', '>', '|'];

/// Allowed network schemes across Download System V2 (Gate 38.0 Threat #3).
pub const SUPPORTED_DOWNLOAD_SCHEMES: &[&str] = &[
    "http", "https", "magnet", "rtsp", "rtmp", "rtmps", "srt", "rist", "rtp", "udp", "mms", "mmsh",
];

/// Validates URL syntax and allowlisted scheme without performing network I/O.
pub fn validate_supported_scheme(raw_url: &str) -> Result<Url, V2Error> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Err(V2Error::InputValidation(
            "URL must not be empty".to_string(),
        ));
    }
    if trimmed.starts_with('-') {
        return Err(V2Error::SecurityPolicyRejected(
            "URL must not start with '-' (CLI flag injection rejected)".to_string(),
        ));
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(V2Error::InputValidation(
            "URL must not contain whitespace or control characters".to_string(),
        ));
    }

    let parsed = Url::parse(trimmed)
        .map_err(|e| V2Error::InputValidation(format!("malformed URL: {}", e)))?;
    let scheme = parsed.scheme().to_ascii_lowercase();
    if !SUPPORTED_DOWNLOAD_SCHEMES.contains(&scheme.as_str()) {
        return Err(V2Error::SecurityPolicyRejected(format!(
            "unsupported or unsafe URL scheme '{}'",
            scheme
        )));
    }
    if scheme != "magnet" && parsed.host_str().map(|h| h.is_empty()).unwrap_or(true) {
        return Err(V2Error::InputValidation(
            "network URL must contain a valid host".to_string(),
        ));
    }
    Ok(parsed)
}

fn contains_bidi_control(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(
            c,
            '\u{061C}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
        )
    })
}

fn is_windows_reserved_name(component: &str) -> bool {
    let trimmed = component.trim_end_matches([' ', '.']);
    let stem = match trimmed.find('.') {
        Some(idx) => trimmed[..idx].trim(),
        None => trimmed.trim(),
    };
    WINDOWS_RESERVED_DEVICE_NAMES
        .iter()
        .any(|&r| stem.eq_ignore_ascii_case(r))
}

/// Returns `true` when `path` exists as a symlink or Windows reparse point (including NTFS junctions).
pub fn is_reparse_point_or_symlink(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

/// Strictly validates a standalone output filename (single path segment, zero directory injection,
/// zero Windows reserved names, zero trailing dots/spaces, zero ADS colons, zero BiDi/control chars).
pub fn validate_safe_output_filename(filename: &str) -> Result<(), V2Error> {
    if filename.is_empty() {
        return Err(V2Error::InvalidDestinationPath(
            "output filename must not be empty".to_string(),
        ));
    }
    if filename.len() > 255 {
        return Err(V2Error::InvalidDestinationPath(
            "output filename exceeds 255 bytes".to_string(),
        ));
    }
    if filename
        .chars()
        .any(|c| c == '\0' || (c as u32) < 32 || c == '\x7f')
    {
        return Err(V2Error::InvalidDestinationPath(
            "output filename contains control or NUL characters".to_string(),
        ));
    }
    if contains_bidi_control(filename) {
        return Err(V2Error::InvalidDestinationPath(
            "output filename contains Unicode BiDi spoofing control characters".to_string(),
        ));
    }
    if filename
        .chars()
        .any(|c| FORBIDDEN_FILENAME_CHARS.contains(&c))
    {
        return Err(V2Error::InvalidDestinationPath(format!(
            "output filename '{}' contains forbidden path or Windows characters",
            filename
        )));
    }
    if filename == "." || filename == ".." || filename.contains("..") {
        return Err(V2Error::InvalidDestinationPath(
            "output filename must not contain path traversal segments".to_string(),
        ));
    }
    if filename.ends_with('.') || filename.ends_with(' ') || filename.starts_with(' ') {
        return Err(V2Error::InvalidDestinationPath(
            "output filename must not have leading spaces or trailing dots/spaces on Windows"
                .to_string(),
        ));
    }
    if is_windows_reserved_name(filename) {
        return Err(V2Error::InvalidDestinationPath(format!(
            "output filename '{}' uses a reserved Windows device name",
            filename
        )));
    }
    Ok(())
}

/// Strictly validates a destination root or staging directory path under Windows semantics.
/// Rejects UNC paths, device namespaces, verbatim prefixes, traversal (`..`), control/BiDi chars,
/// Alternate Data Streams (`:`), trailing dots/spaces, Windows reserved device segments, and
/// existing symlink / NTFS junction reparse points along any ancestor component.
pub fn validate_safe_destination_root(path: &Path) -> Result<(), V2Error> {
    let raw = path.to_str().ok_or_else(|| {
        V2Error::InvalidDestinationPath("destination path is not valid UTF-8".to_string())
    })?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(V2Error::InvalidDestinationPath(
            "destination path must not be empty".to_string(),
        ));
    }
    if trimmed
        .chars()
        .any(|c| c == '\0' || (c as u32) < 32 || c == '\x7f')
    {
        return Err(V2Error::InvalidDestinationPath(
            "destination path contains NUL or control characters".to_string(),
        ));
    }
    if contains_bidi_control(trimmed) {
        return Err(V2Error::InvalidDestinationPath(
            "destination path contains Unicode BiDi spoofing controls".to_string(),
        ));
    }
    if trimmed.starts_with(r"\\") || trimmed.starts_with("//") {
        return Err(V2Error::InvalidDestinationPath(
            "UNC and Windows device namespace paths are rejected".to_string(),
        ));
    }

    for comp in path.components() {
        match comp {
            Component::ParentDir => {
                return Err(V2Error::InvalidDestinationPath(
                    "directory traversal ('..') is rejected".to_string(),
                ));
            }
            Component::Prefix(prefix) => match prefix.kind() {
                Prefix::UNC(_, _)
                | Prefix::VerbatimUNC(_, _)
                | Prefix::DeviceNS(_)
                | Prefix::Verbatim(_)
                | Prefix::VerbatimDisk(_) => {
                    return Err(V2Error::InvalidDestinationPath(
                        "UNC, verbatim, and device namespace path prefixes are rejected"
                            .to_string(),
                    ));
                }
                Prefix::Disk(_) => {}
            },
            Component::Normal(seg) => {
                let seg_str = seg.to_string_lossy();
                if seg_str.contains(':') {
                    return Err(V2Error::InvalidDestinationPath(format!(
                        "Alternate Data Stream / colon rejected in path segment '{}'",
                        seg_str
                    )));
                }
                if seg_str.ends_with('.') || seg_str.ends_with(' ') {
                    return Err(V2Error::InvalidDestinationPath(format!(
                        "trailing dot or space rejected in Windows path segment '{}'",
                        seg_str
                    )));
                }
                if seg_str
                    .chars()
                    .any(|c| matches!(c, '*' | '?' | '"' | '<' | '>' | '|'))
                {
                    return Err(V2Error::InvalidDestinationPath(format!(
                        "illegal Windows character in path segment '{}'",
                        seg_str
                    )));
                }
                if is_windows_reserved_name(&seg_str) {
                    return Err(V2Error::InvalidDestinationPath(format!(
                        "reserved Windows device name rejected in path segment '{}'",
                        seg_str
                    )));
                }
            }
            Component::RootDir | Component::CurDir => {}
        }
    }

    // Reject symlinks and NTFS reparse points / directory junctions on the path or any ancestor.
    let mut cursor = Some(path);
    while let Some(ancestor) = cursor {
        if is_reparse_point_or_symlink(ancestor) {
            return Err(V2Error::InvalidDestinationPath(
                "symlink or NTFS reparse point / junction rejected in destination path".to_string(),
            ));
        }
        cursor = ancestor.parent().filter(|p| !p.as_os_str().is_empty());
    }

    Ok(())
}

/// Resolves and verifies that a candidate relative output filename or subpath stays strictly
/// confined within `destination_root`, rejecting absolute-path injection, traversal, reserved
/// device names, and symlink/reparse-point escapes.
pub fn validate_confined_output_path(
    destination_root: &Path,
    relative_output: &str,
) -> Result<PathBuf, V2Error> {
    validate_safe_destination_root(destination_root)?;

    if relative_output.trim().is_empty() {
        return Err(V2Error::InvalidDestinationPath(
            "output path must not be empty".to_string(),
        ));
    }
    if relative_output.starts_with('/') || relative_output.starts_with('\\') {
        return Err(V2Error::InvalidDestinationPath(
            "absolute-path injection rejected in output filename".to_string(),
        ));
    }
    // Reject Windows drive-letter prefixes like "C:\evil.exe" or "D:foo.mp4"
    let bytes = relative_output.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(V2Error::InvalidDestinationPath(
            "drive-prefixed absolute-path injection rejected in output filename".to_string(),
        ));
    }

    let rel = Path::new(relative_output);
    let mut safe_rel = PathBuf::new();
    let mut segment_count = 0usize;

    for comp in rel.components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_str().ok_or_else(|| {
                    V2Error::InvalidDestinationPath("output segment is not valid UTF-8".to_string())
                })?;
                validate_safe_output_filename(s)?;
                safe_rel.push(s);
                segment_count += 1;
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(V2Error::InvalidDestinationPath(
                    "path traversal or absolute component rejected in output path".to_string(),
                ));
            }
            Component::CurDir => {
                return Err(V2Error::InvalidDestinationPath(
                    "relative dot component rejected in output path".to_string(),
                ));
            }
        }
    }

    if segment_count == 0 {
        return Err(V2Error::InvalidDestinationPath(
            "output path contains no valid filename segments".to_string(),
        ));
    }

    let joined = destination_root.join(&safe_rel);
    validate_safe_destination_root(&joined)?;

    // Canonical root containment check when destination_root already exists on disk.
    if destination_root.exists() {
        let canon_root = fs::canonicalize(destination_root).map_err(|e| {
            V2Error::InvalidDestinationPath(format!(
                "failed to canonicalize destination root: {}",
                e
            ))
        })?;
        // Walk up to deepest existing ancestor of `joined` and ensure it stays inside `canon_root`.
        let mut probe = joined.as_path();
        while !probe.exists() {
            match probe.parent() {
                Some(p) if !p.as_os_str().is_empty() => probe = p,
                _ => break,
            }
        }
        if probe.exists() {
            let canon_existing = fs::canonicalize(probe).map_err(|e| {
                V2Error::InvalidDestinationPath(format!(
                    "failed to canonicalize existing ancestor: {}",
                    e
                ))
            })?;
            if !canon_existing.starts_with(&canon_root) {
                return Err(V2Error::InvalidDestinationPath(
                    "resolved path escapes canonical destination root (reparse/symlink escape rejected)"
                        .to_string(),
                ));
            }
        }
    }

    Ok(joined)
}
