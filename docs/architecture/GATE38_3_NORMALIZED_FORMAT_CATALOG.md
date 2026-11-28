# GATE 38.3 — NORMALIZED FORMAT CATALOG ARCHITECTURE

- **Module:** `crates/tdm-core/src/v2/catalog.rs`
- **Schema Version:** `FORMAT_CATALOG_SCHEMA_VERSION = 3`
- **Hard Format Bound:** `MAX_CATALOG_FORMATS = 2,048`

---

## 1. Identity & Provenance Model (Phase 1)

Every `CatalogFormatEntry` preserves three distinct identity fields without ever relying on UI array indices or collapsing source identifiers into display labels:

1. **`source_format_id: String`:** Exact original source-specific format identifier (e.g., yt-dlp `"137"`, `"251"`, HLS `"hls_1920x1080_bw5000000_..."`, DASH `"dash_rep_v1080"`). Strictly validated via `validate_stable_format_id` (rejects empty strings, leading `-`, `idx:*`/`index:*`/`row:*`, control chars, disallowed characters, and length `> 128`).
2. **`composite_key: String`:** Deterministic scoped identity `{platform}:{extractor}:{source_kind}:{protocol}:{source_format_id}`. Guarantees that a DASH `1080p` representation and a yt-dlp `1080p` format with identical `source_format_id` remain unambiguously distinct (`FMT-09`).
3. **`resource_identity: String`:** Canonical resource identity (`{platform}:{external_id}` or `{platform}:url_{sha256_20}`) copied onto every entry so `StreamPairingEngine` enforces strict same-resource pairing (`PAIR-05`, `SEC3-05`).

---

## 2. Optional Media Metadata & Non-Fabrication Rules

- **Video (`CatalogVideoMetadata`):** Optional `width`, `height`, `display_resolution`, `fps`, `raw_vcodec`, normalized `VideoCodecFamily`, `pixel_format`, `DynamicRange` (`Sdr`, `Hdr10`, `Hdr10Plus`, `Hlg`, `DolbyVision`), and `video_bitrate_kbps`.
  - FPS is NEVER inferred from resolution.
  - Codecs are NEVER inferred from container file extensions alone.
  - HDR is NEVER claimed without explicit source `dynamic_range` metadata.
- **Audio (`CatalogAudioMetadata`):** Optional `raw_acodec`, normalized `AudioCodecFamily`, `audio_bitrate_kbps`, `sample_rate_hz`, `channels`, `channel_layout`, `language`, `is_descriptive_commentary`, and `is_default`.
  - Language is NEVER invented (`None` stays `None`, governed by `MissingLanguagePolicy`).
- **Honest Resource Sizing (`ResourceSize`):**
  - Reuses Gate 38.1 `ResourceSize::{Exact(u64), Estimated(u64), Unknown}`.
  - Zero byte counts (`Exact(0)`, `Estimated(0)`) normalize immediately to `ResourceSize::Unknown`.
  - `checked_combine_sizes` uses `u64::checked_add` (rejecting overflow `SEC3-08`) and ALWAYS downgrades exact inputs to `ResourceSize::Estimated` whenever `has_mux_or_transcode_overhead == true`.
  - `checked_estimate_bitrate_size` always returns `Estimated` or `Unknown` (never `Exact`).

---

## 3. Capability-Aware Format Availability (Phase 2)

Each format is evaluated against source status, live lifecycle, DRM/auth flags, and a verified `ToolCapabilitiesSnapshot` into:

| `FormatAvailability` | Trigger Conditions | Selectable for Download? |
| :--- | :--- | :---: |
| `Available` | Source available, non-DRM, non-expired, non-upcoming, and all required tools trusted & present | Yes |
| `RequiresTool { missing_tools, reason }` | Any `tool_dependencies` entry is missing or `ToolTrustOrigin::SystemUntrusted` | No (surfaced transparently) |
| `Unavailable { reason }` | `LiveStatus::Upcoming`, `auth_required`, `expired`, or source marked `available == false` | No |
| `Unsupported { reason }` | `drm_protected == true` (zero DRM circumvention) | No |

---

## 4. Boundedness, Deduplication & Deterministic Ordering

- **Malformed Input Rejection (`FMT-10`):** Entries with invalid format IDs, non-finite/out-of-range FPS, negative/non-finite bitrates, malformed codec/container/language tokens, or neither video nor audio capability are counted in `stats.rejected_malformed_count` and dropped safely.
- **Deterministic Deduplication (`FMT-12`):** Duplicate `composite_key` entries resolve via `duplicate_richness_score(availability_rank, metadata_richness, bitrate)` regardless of input arrival order.
- **Deterministic Total-Order Sort (`sort_catalog_entries_deterministic`):** Orders by `(availability_rank asc, media_kind asc, height desc, quantized_fps desc, quantized_bitrate desc, composite_key asc, source_format_id asc)` before enforcing `entries.truncate(MAX_CATALOG_FORMATS)` (`FMT-11`).
