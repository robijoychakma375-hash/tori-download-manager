# GATE 38.3 — FORMAT SELECTION SECURITY REVIEW

- **Scope:** `crates/tdm-core/src/v2/{catalog,output,selection,planner,format}.rs`, `src-tauri/src/{commands,lib}.rs`
- **Security Standard:** Fail-closed validation, zero shell execution, zero DRM circumvention, strict trust-boundary enforcement, zero credential leakage, bounded memory/input budgets.
- **Automated Security Suite:** `SEC3-01` .. `SEC3-10` in `crates/tdm-core/tests/gate38_3_taskplan_and_security_tests.rs` (`10/10` PASSED).

---

## 1. Threat Matrix & Verified Controls (Phase 12)

| ID | Threat Vector | Implemented Control & Code Location | Verified By |
| :--- | :--- | :--- | :--- |
| **`SEC3-01`** | **Format ID Argument Injection & Index Spoofing** | `validate_stable_format_id` (`v2/format.rs`) enforced in catalog normalization, selection intents, stream pairing, output decisions, and `TaskPlan::try_new` (including serde deserialization). Rejects leading `-`, `idx:*`/`index:*`/`row:*`, control chars, shell chars (`;`, `&`, `|`), whitespace, and length `> 128`. | `sec3_01_to_sec3_10_comprehensive_security_controls`, `fmt_09` |
| **`SEC3-02`** | **CLI Argument Injection & Malicious Metadata Titles** | `MediaProcessingPlan::ffmpeg_arg_template` is strictly a validated `Vec<String>` using symbolic placeholders (`<INPUT_VIDEO>`, `<INPUT_AUDIO>`, `<OUTPUT>`) and mandatory `--` end-of-options guard — NEVER constructs shell strings and NEVER interpolates user titles into FFmpeg args. Titles are sanitized via `sanitize_title_to_windows_stem` + `sanitize_metadata_text`. | `sec3_01_to_sec3_10_comprehensive_security_controls` |
| **`SEC3-03`** | **Invalid Codec & Container Tokens** | `validate_codec_token` (`<= 64` chars, no leading `-`, strict ASCII allowlist), `validate_container_token` (`<= 32` chars, strict allowlist), `parse_output_container_strict` reject unrecognized or malicious container/codec strings. | `sec3_01_to_sec3_10_comprehensive_security_controls`, `fmt_10` |
| **`SEC3-04`** | **Output Path Traversal, Reserved Names & BiDi Spoofing** | `build_safe_output_filename` and `resolve_output_path_with_collision` delegate strictly to Gate 38.1 `validate_safe_output_filename`, `validate_safe_destination_root`, and `validate_confined_output_path` (blocking `..`, `C:\...`, UNC/verbatim prefixes, NTFS ADS `:`, `CON`/`NUL`/`PRN`/`AUX`/`COM*`/`LPT*`, Unicode BiDi RLO/LRO, and symlink/junction reparse points). | `sec3_01_to_sec3_10_comprehensive_security_controls`, `out_09`, `out_10` |
| **`SEC3-05`** | **Cross-Resource Stream Pairing** | Every `CatalogFormatEntry` embeds `resource_identity`. `StreamPairingEngine::pair_explicit_entries` & `pair_for_video` fail closed with `V2Error::SecurityPolicyRejected` if `video.resource_identity != audio.resource_identity`. | `sec3_01_to_sec3_10_comprehensive_security_controls`, `pair_05` |
| **`SEC3-06`** | **Oversized Format Lists & Memory Exhaustion** | `NormalizedFormatCatalog::build` enforces hard upper bound `MAX_CATALOG_FORMATS = 2,048` (`stats.truncated_by_bound`), bounds metadata strings (`MAX_TEXT_FIELD_LEN = 512`), caps FFmpeg probe stdout (`MAX_FFMPEG_CAPABILITY_STDOUT_BYTES = 2 MiB`), and rejects oversized IDs (`> 128`). Peak estimated RAM for 3,000 raw formats capped at 2,048 is `2,460 KiB` (`2.40 MiB`). | `sec3_01_to_sec3_10_comprehensive_security_controls`, `fmt_11`, Bench #10 |
| **`SEC3-07`** | **Credential, Signed URL & Token Leakage** | `TaskPlan::try_new` rejects embedded `user:pass@` URL credentials; `sanitize_metadata_text` routes any text containing `://`, `@`, `=`, `?`, `:`, or `> 96` chars through Gate 38.1 `redact_sensitive_text` stripping `token=`, `sig=`, `key=`, `auth=`, `expires=` values. | `sec3_01_to_sec3_10_comprehensive_security_controls` |
| **`SEC3-08`** | **Size Arithmetic Overflow** | `checked_combine_sizes` and `checked_estimate_bitrate_size` use `u64::checked_add` / `u64::checked_mul` and reject overflow cleanly with `V2Error::InputValidation` (zero wrapping arithmetic). | `sec3_01_to_sec3_10_comprehensive_security_controls` |
| **`SEC3-09`** | **Untrusted Tool Capabilities / Binary Hijacking** | `ToolCapabilitiesSnapshot` enforces `ToolTrustOrigin` (`ManagedVerified`, `BundledVerified`, `RollbackVerified` only). `ToolTrustOrigin::SystemUntrusted` is NEVER executed during probing and is strictly rejected as non-executable for FFmpeg processing plans. | `sec3_01_to_sec3_10_comprehensive_security_controls`, `gate38_3_trusted_coordinator_probe_handles_missing_tools_cleanly` |
| **`SEC3-10`** | **DRM & Access Control Enforcement** | DRM-protected formats are marked `FormatAvailability::Unsupported` in catalog, rejected by `VideoQualitySelectionEngine`, `AudioQualitySelectionEngine`, `StreamPairingEngine`, `OutputContainerDecisionEngine`, and `DownloadTaskPlanner`. Zero DRM circumvention exists. | `sec3_01_to_sec3_10_comprehensive_security_controls`, `pair_11` |

---

## 2. Preserved Gate 38.1 / 38.2 & `v1.0.9` Security Controls

- Gate 38.1 SSRF DNS-pinning (`PinnedSsrfDnsResolver`), redirect hop limits, and Windows reparse-point guards: **PRESERVED (`12/12` passing)**.
- Gate 38.2 bounded HTTP streaming, decompression bomb protection, XXE/DOCTYPE blocking, per-URI manifest SSRF checks, and subprocess reaping: **PRESERVED (`49/49` passing)**.
- `v1.0.9` External Tools Ed25519 + OpenPGP RSA-4096 cryptographic verification and anti-replay manifest revision 2: **PRESERVED (`external_tools_updater_tests` `11/11` + `updater_cryptography_tests` `11/11` passing; manifest rev 2 untouched)**.
- Browser Companion `v1.0.11` localhost HTTP `Origin` / `Host` / `X-Tori-Token` constant-time checks and Named Pipe security: **PRESERVED (`tdm-native-host` passing)**.
