# GATE 38.2 — SSRF, BOUNDED STREAMING & CANCELLATION SECURITY AUDIT

## 1. Security Review Scope & Verdict

Conducted under `security-auditor` and `code-review-checklist` methodology covering URL/network controls, parser/streaming limits, extractor subprocess isolation, Metadata Cache v3 integrity, and legacy security preservation.

**Security Audit Verdict:** **PASS (`0` critical/high/medium findings remaining).**

---

## 2. URL, SSRF, DNS Rebinding & Redirect Controls

| Control | Implementation | Evidence |
|---|---|---|
| Dangerous scheme rejection | `DownloadInputController::validate_and_classify` blocks `javascript:`, `file:`, `data:`, `vbscript:`, `ftp:`, custom schemes | `INP-02` |
| CLI argument & control-char injection | Leading `-`, `\0`, `\r`, `\n`, whitespace rejected before URL parsing; `--` separator before URL in `yt-dlp` args | `INP-02`, `resolver/extractor.rs` |
| Embedded credential blocking | `user:pass@host` rejected upfront with `EmbeddedCredentialsNotAllowed` | `INP-02` |
| Private / loopback / metadata blocking | Gate 38.1 `UrlSecurityPolicy::Production` blocks `localhost`, `127.0.0.0/8`, `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `169.254.169.254`, `::1`, `::ffff:127.0.0.1`, `metadata.google.internal`, `.local`, `.internal` | `INP-08`, `SEC-01..08` |
| Isolated loopback override scope | `UrlSecurityPolicy::IsolatedLoopbackTest` permits ONLY canonical `127.0.0.1`, `::1`, literal `localhost`; STILL blocks `169.254.169.254`, `10.0.0.1`, RFC 1918 | `INP-08`, `PRB-04`, `SEC-03` |
| DNS-rebinding TOCTOU defense | All V2 discovery HTTP clients use `build_secure_http_client(policy)` with Gate 38.1 `PinnedSsrfDnsResolver` | `SEC-06`, `v2/bounded_http.rs` |
| Redirect validation & hop cap | Every hop validated by `ssrf_safe_redirect_policy_with(policy, 5)`; private/metadata redirects blocked | `PRB-03`, `PRB-04`, `SEC-05`, `SEC-07` |
| Manifest external URI SSRF check | Every HLS variant/audio/subtitle/segment/key URI and DASH `BaseURL`/`Initialization`/`SegmentURL` checked by `validate_manifest_uri` | `STR-09` |
| Untrusted `Content-Disposition` | Sanitized via `parse_content_disposition_filename` + `sanitize_filename` (strips `../`, drive prefixes, BiDi overrides, Windows reserved names like `CON.txt` -> `_CON.txt`) | `PRB-06` |
| Untrusted thumbnail URLs | `sanitize_thumbnail_url` validates `http`/`https` and `UrlSecurityPolicy` before exposing `thumbnail_url` | `v2/discovery.rs` |

---

## 3. Elimination of Unbounded Response Reads (Phase 9)

All 3 targeted unbounded `resp.text()` calls identified in Gate 38.0 were replaced with `read_bounded_response_text`:

| Legacy Location | Previous Behavior | Gate 38.2 Bounded Replacement | Limit |
|---|---|---|---:|
| `crates/tdm-core/src/resolver/orchestrator.rs:1011` | Unbounded `resp.text()` on HTML scraping | `read_bounded_response_text(..., ResponseCategory::HtmlMetadata, ...)` | `2 MiB` |
| `crates/tdm-core/src/resolver/pipeline.rs:408` | Unbounded `resp.text()` on HLS manifest probe | `read_bounded_response_text(..., ResponseCategory::HlsManifest, ...)` | `4 MiB` |
| `crates/tdm-core/src/resolver/pipeline.rs:517` | Unbounded `resp.text()` on DASH MPD probe | `read_bounded_response_text(..., ResponseCategory::DashManifest, ...)` | `4 MiB` |

### Bounded Streaming Defenses (`crates/tdm-core/src/v2/bounded_http.rs`)
- **Exact & Overflow Enforcement:** Exact limit (`BND-01`) succeeds; `limit + 1` bytes (`BND-02`) immediately clears/shrinks the buffer, drops the response, and returns `ResponseTooLarge`.
- **Untrusted `Content-Length` & Chunked Streams:** Never pre-allocates huge buffers from `Content-Length` and never skips byte counting when `Content-Length` is omitted or misleading (`BND-03`, `BND-04`).
- **Compressed Decompression Bomb Defense (`BND-05`):** Streams `Content-Encoding: gzip` and `deflate` through `flate2` (`1.1.10`, already locked in `Cargo.lock`) into `BoundedVecWriter`. A 512 KiB gzip bomb compressed to `< 2 KiB` is aborted immediately at the `8,192 B` limit (`DecompressionLimitExceeded`) and freed. Unsupported encodings (`br`, `zstd`) fail closed.
- **Binary Payload Rejection (`BND-08`):** `read_bounded_response_text` rejects binary `Content-Type` (`video/*`, `audio/*`, `image/*`, `application/octet-stream`, `application/zip`, `application/pdf`) before decoding UTF-8.
- **No Full-Body Probe Download (`PRB-08`):** Bounded GET fallback requests `Range: bytes=0-1023`, reads at most `1,024` bytes, and immediately drops the `Response` so a 50 MiB `200 OK` server is aborted immediately (`bytes_read_during_probe <= 1024`).
- **XXE / Entity Expansion Defense (`STR-07`):** DASH inspection rejects `<!DOCTYPE` and `<!ENTITY` before XML parsing.

---

## 4. Subprocess Isolation, Cancellation & Honest Supervision Scope

- **No Shell Execution:** `spawn_bounded_cancellable_command` spawns programs directly via `tokio::process::Command::new(program)` with explicit argument arrays (`stdin(Stdio::null())`, Windows `CREATE_NO_WINDOW`, `--` option terminator before URL).
- **Bounded Stdout/Stderr:** Caps `stdout` at `12 MiB` and `stderr` at `32 KiB`; overflows terminate and reap the child immediately.
- **Implemented & Verified Cleanup (`CAN-04`, `CAN-06`, `CAN-07`):** On cancellation, timeout, or output overflow, pipes are dropped and `child.kill().await` + `child.wait().await` execute deterministically. Verified with real spawned Windows `PING.EXE` processes and OS `tasklist` PID liveness checks (`0` surviving immediate child PIDs; cancel latency `1.80 ms`, timeout cleanup overhead `5.26 ms`).
- **Deferred Descendant-Tree Supervision (Honest Engineering Boundary):** Full reusable Windows Job-Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) descendant-tree supervision is deferred to **Gate 38.6**. Gate 38.2 explicitly distinguishes verified immediate child-PID termination from full process-tree Job Objects and makes no false claim regarding arbitrary grandchild trees.

---

## 5. Secret Redaction & Cache Isolation

- **Error & Log Redaction:** All 20 `DiscoveryErrorCode` messages and `clean_ytdlp_error` outputs pass through `redact_sensitive_text`, stripping `user:pass@`, `token=`, `sig=`, `Authorization: Bearer ...`, `Cookie: ...`, and `tori_*` tokens (verified across all 20 error codes in `CMP-01..08`).
- **Cache v3 Isolation & SQL Injection Defense:** All SQLite cache queries use strictly parameterized SQL (`DB3-12` verifies `'; DROP TABLE downloads; --` payloads cannot execute). Authenticated scopes (`AuthScope::ScopedHash`), `LiveStream`, and `DynamicMixRadio` return `TTL = 0` and are never persisted into the global shared cache (`DB3-10`).
- **Legacy Security Controls Preserved:** Zero weakening of `v1.0.9` Native Messaging auth, localhost HTTP/SSE pairing tokens, External Tools Ed25519/OpenPGP verification (`external_tools_security_matrix_tests` & `external_tools_updater_tests` `11/11` PASS), or Gate 38.1 security tests (`12/12` PASS).
