# TORI DOWNLOAD MANAGER — GATE 38.4 SECURITY REVIEW
## Frontend & Additive IPC Security Architecture Review

---

## 1. Threat Model & Security Posture

Gate 38.4 interfaces the untrusted web (user-entered URLs, remote HTTP headers, and metadata returned by media extractors) with local OS capabilities (file creation, FFmpeg processing, process spawning).

The primary threats addressed in this review:
1. **SSRF (Server-Side Request Forgery) in Discovery & Thumbnail Probing:** Malicious URLs targeting internal loopback services (`127.0.0.1`, `[::1]`), cloud metadata endpoints (`169.254.169.254`), or private LAN subnets.
2. **Command & Argument Injection in FFmpeg / External Tools:** Filenames or metadata containing shell metacharacters, leading dashes, or protocol wrappers.
3. **Double-Extension & Path Traversal Vulnerabilities:** Malicious downloads masquerading as innocuous files (`payload.iso.exe`, `../../payload.exe`).
4. **Credential Leakage in User-Facing Error Messages:** Raw URLs containing embedded HTTP basic auth credentials (`https://user:pass@host/file`) leaked into logs, UI banners, or error toasts.
5. **DOM Injection & Cross-Site Scripting (XSS):** Malicious SVG thumbnails containing `<script>` tags, or untrusted HTML strings injected into modal dialogs.

---

## 2. Hardening Measures Implemented

### 2.1 SSRF-Hardened Thumbnail Fetcher (`fetch_safe_thumbnail_v2`)
- Enforces `UrlSecurityPolicy::DefaultStrict`: strictly rejects loopback, link-local, private LAN IP ranges, and unsupported schemes.
- Disables HTTP redirects to prevent open-redirect SSRF bypasses.
- Enforces an incremental body read bound (max 512 KB) to prevent image decompression bombs.
- Validates raster image magic bytes (PNG `89 50 4E 47`, JPEG `FF D8 FF`, WebP `RIFF....WEBP`, GIF `GIF8`).
- Converts the validated raster image directly to a base64 data URI (`data:image/png;base64,...`), completely preventing arbitrary external HTTP requests by WebView2.
- Strictly rejects SVG images to prevent embedded script execution.

### 2.2 Credential Redaction (`sanitizeUserErrorMessage`)
Both Rust and frontend error formatting pipelines scrub credentials and authentication tokens from error strings before display:
```ts
export function sanitizeUserErrorMessage(rawMessage: string): string {
  // Redact embedded userinfo credentials: https://user:pass@host -> https://[redacted]@host
  let sanitized = rawMessage.replace(/([a-zA-Z][a-zA-Z0-9+.-]*:\/\/)[^/\s:@]+:[^/\s:@]+@/g, '$1[redacted]@');
  // Redact query parameter tokens: ?token=... / &key=... -> ?token=[redacted]
  sanitized = sanitized.replace(/([?&](?:token|key|api_key|auth|sig|signature)=)[^&\s]+/gi, '$1[redacted]');
  return sanitized;
}
```

### 2.3 Double-Extension & Windows Reserved Name Rejection
- Rust's `validate_safe_output_filename` and frontend's `validateFilenameClient` reject Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1..9`, `LPT1..9`).
- Rejects trailing dots and trailing spaces which cause filesystem alias confusion on Windows.
- Preserves genuine direct file extensions without duplicating them.

### 2.4 Focus Trap & Native Dialog Semantics
- Uses HTML5 native `<dialog>` rather than custom `<div>` overlays.
- Binds Tab/Shift+Tab focus cycling strictly inside the dialog.
- Background scrolling is frozen on the window while modal is open.
