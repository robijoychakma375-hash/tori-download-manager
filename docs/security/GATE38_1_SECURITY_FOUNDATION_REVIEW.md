# TORI Download Manager — Gate 38.1 Security Foundation Review
## URL & SSRF Policy · DNS-Rebinding Defense · `TORI_ALLOW_LOOPBACK` Narrowing · Windows Path & Junction Safety · Redaction

- **Gate:** Gate 38.1 — Download System V2 Foundation Implementation
- **Implementation Files:** `crates/tdm-core/src/v2/{security.rs,validation.rs,error.rs}`, `crates/tdm-core/src/resolver/{ssrf.rs,downloader.rs}`, `crates/tdm-core/src/engine/client.rs`, `crates/tdm-core/src/live/recorder.rs`, `src-tauri/src/lifecycle.rs`
- **Security Test Suite:** `crates/tdm-core/tests/gate38_1_security_foundation_tests.rs` (`SEC-01` .. `SEC-12` — **`12/12 PASS`**) + existing `tdm-core` `gate35_security_hardening_tests` (**`10/10 PASS`**) + `tdm-native-host` security tests (**`32/32 PASS`**)

---

## 1. Security Controls Implemented in Gate 38.1

| Area | Gate 38.0 Finding Addressed | Gate 38.1 Implementation | Test Evidence |
| :--- | :--- | :--- | :--- |
| **SSRF & IP/Hostname Policy** | `resolver/ssrf.rs` lacked DNS timeout, IPv6 bracket normalization (`"[::1]"`), and several restricted CIDRs | `v2/security.rs` (`UrlSecurityPolicy`, `validate_url_with_policy`) enforces `3s` async DNS timeout, trims brackets & root dots, blocks `0.0.0.0/8`, `10/8`, `100.64/10`, `127/8`, `169.254/16`, `172.16/12`, `192.0.0/24`, `192.0.2/24`, `192.168/16`, `198.18/15`, `198.51.100/24`, `203.0.113/24`, `224+/4`, `::1`, `::`, `fe80::/10`, `fc00::/7` (incl. `fd00:ec2::254`), `ff00::/8`, `2002::/16`, `64:ff9b::/96`, `2001:db8::/32`, and IPv4-mapped IPv6 `::ffff:*`. `resolver/ssrf.rs` delegates directly to `v2/security.rs`. | `sec_01`, `sec_02`, `sec_04`, `resolver::ssrf::tests` |
| **`TORI_ALLOW_LOOPBACK` Narrowing** | `TORI_ALLOW_LOOPBACK=1` bypassed ALL SSRF checks including `169.254.169.254` and RFC 1918 | `UrlSecurityPolicy::IsolatedLoopbackTest` strictly permits ONLY canonical `127.0.0.1`, `::1`, and literal `localhost` resolving exclusively to `127.0.0.1`/`::1`. Cloud metadata (`169.254.169.254`, `fd00:ec2::254`, `metadata.google.internal`), `127.0.0.2`, `0.0.0.0`, link-local, and RFC 1918 remain strictly blocked even when `TORI_ALLOW_LOOPBACK=1`. | `sec_03`, `sec_04` |
| **DNS-Rebinding Defense & Redirects** | TOCTOU gap between pre-validation DNS lookup and TCP connect; `engine/client.rs` allowed unrestricted redirects | Implemented `PinnedSsrfDnsResolver` (`impl reqwest::dns::Resolve`) validating every connect-time resolved IP under `UrlSecurityPolicy` + `ssrf_safe_redirect_policy_with(policy, max_hops=5)` + `build_secure_http_client(policy)` exported from `engine/client.rs`. Hardened legacy `build_http_client()` to block non-HTTP(S) and cloud-metadata redirects without breaking legacy localhost integration tests. | `sec_05`, `sec_06`, `sec_07` |
| **Windows Destination & Reparse-Point Safety** | Need reusable V2 path validation covering reserved names, ADS, trailing dots/spaces, and NTFS junctions | `v2/validation.rs` (`validate_safe_destination_root`, `validate_safe_output_filename`, `validate_confined_output_path`, `is_reparse_point_or_symlink`) rejects UNC (`\\`, `//`), DeviceNS (`\\.\`), Verbatim (`\\?\`), `..`, drive/absolute filename injection, NUL/control/BiDi spoofing (`\u{202E}`), NTFS ADS (`:`), trailing dots/spaces, Windows reserved device names (`CON`..`LPT9`), and symlinks / Windows NTFS directory junctions (`FILE_ATTRIBUTE_REPARSE_POINT` `0x0400`) plus canonical root escape checks. | `sec_08`, `sec_09`, `sec_10`, `sec_11` (tested with real Windows `mklink /J` junction!) |
| **Secret Redaction & Bounded Log Rotation** | Raw URLs logged in `live/recorder.rs:158` and `resolver/downloader.rs:126`; `lifecycle.log` Windows rotation failed on `ERROR_ALREADY_EXISTS` | Added `redact_url_for_log` and `redact_sensitive_text` (strips `user:pass@`, redacts sensitive query keys, `tori_*`, `Bearer`, `Authorization:`, `Cookie:`, `X-Tori-Token:`, including `url=https://...` prefixes); wired into `FailureInfo`, `live/recorder.rs`, `resolver/downloader.rs`, and `src-tauri/src/lifecycle.rs`; fixed Windows `lifecycle.log` rotation by removing stale `.log.1` before rename. | `sec_12`, `src-tauri` check PASS |

---

## 2. Preserved `v1.0.9` Security Controls (Zero Regression)

- Authorized Native Messaging origins (`V106-SEC-01..04`, Chrome/Edge/Firefox allowlist) — verified via `tdm-native-host` `32/32 PASS`.
- Constant-time pairing token validation & authenticated localhost API — verified via `server_tests` `8/8 PASS`.
- Named Pipe remote-client rejection & `EngineSpawnMutexGuard` — verified via `tdm-native-host` unit + `host_tests` `20/20 PASS`.
- Ed25519 + OpenPGP External Tools keyring verification — verified via `external_tools_security_matrix_tests` `5/5 PASS` and `gate35_security_hardening_tests` `10/10 PASS`.

---

## 3. Explicitly Deferred Security Work (Gates 38.2–38.8)

- Gate 38.2: Streaming byte caps on discovery manifests/HTML (`orchestrator.rs`, `pipeline.rs`) and Mix/Radio query-param hardening.
- Gate 38.4: Production Tauri CSP activation (`src-tauri/tauri.conf.json`).
- Gate 38.5: Full migration of all transport HTTP/HLS/DASH/Live clients to `build_secure_http_client` and `.torrent` multi-file path-traversal hardening (`torrent/parser.rs`).
- Gate 38.6: Windows Job-Object `ProcessSupervisor` (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`), pipe-deadlock fix (`tools/version.rs`), and CWD binary-search removal (`tools/activation.rs`).
- Gate 38.8: Named Pipe current-user-SID Windows DACL and localhost HTTP rate limiting.
