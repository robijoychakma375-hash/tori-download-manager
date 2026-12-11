# GATE 38.3 — VIDEO & AUDIO QUALITY SELECTION POLICY

- **Module:** `crates/tdm-core/src/v2/selection.rs`
- **Reused Gate 38.1 Policy Enum:** `crates/tdm-core/src/v2/format.rs::FallbackPolicy`

---

## 1. Video Quality Selection Engine (`VideoQualitySelectionEngine`)

Supports all 7 required intents strictly over actual entries present in `NormalizedFormatCatalog` (NEVER fabricates resolutions such as 1080p/4K/8K, never upscales 720p -> 1080p, and never fabricates FPS):

- `BestQuality` — Ranked by `BestVideoPolicy` balancing container stream-copy compatibility, known standard codec, resolution height, FPS bucket (preferring smooth high-FPS up to 60 FPS), configured codec preference (`[Vp9, Av1, H264, Hevc, Vp8, Mpeg4]`), progressive tie-break, known bitrate, and deterministic `composite_key` / `source_format_id` tie-breaker. Does NOT blindly pick the largest file or bloated bitrate (`VID-01`).
- `BestCompatible` — Overrides codec order to `[H264, Hevc, Vp9, Av1, Mpeg4, Vp8]` with `preferred_container = Some(OutputContainer::Mp4)` for widest Windows player compatibility.
- `PreferredResolution { height, exact }` — Matches exact source height (`VID-02`, `VID-04`). When unavailable (`VID-03`, `VID-05`), honors `FallbackPolicy` strictly.
- `PreferredCodec { codec, exact }` — Validates standard codec family and matches exact family (`VID-08`).
- `PreferredFps { target_fps, exact }` — Preserves genuine source FPS within `±1.0 fps` (`VID-06`). Strict `30 FPS` on a `60 FPS`-only catalog returns structured `Unavailable` without silently substituting 60 FPS (`VID-07`).
- `SmallestAvailable` — Selects smallest known byte size, breaking ties by lowest resolution, lowest bitrate, and `composite_key` (`VID-11`).
- `ExactFormat { source_format_id }` — Validates via `validate_stable_format_id` and binds strictly to that exact source ID (`PLAN-01`, `SEC3-01`).

---

## 2. Audio Quality Selection Engine (`AudioQualitySelectionEngine`)

Supports `BestAudio`, `PreferredLanguage { language, required }`, `PreferredBitrateKbps { target_kbps, exact }`, `OriginalAudio`, and `ExactFormat { source_format_id }`.

### Codec-Aware Perceptual Scoring (Not Naive Numeric Bitrate)
Lossless codecs (`Flac`, `Alac`, `Pcm`) occupy tier `2`; standard lossy codecs occupy tier `1` weighted by explicit perceptual efficiency multipliers:

| Audio Codec Family | Lossless? | Efficiency Multiplier | Example Effective Score |
| :--- | :---: | :---: | :--- |
| `Flac`, `Alac`, `Pcm` | Yes | `2.50` (Tier 2) | Always above lossy when compatible |
| `Opus` | No | `1.45` | `160 kbps` -> `232.0` (outranks `192 kbps MP3`) |
| `Aac`, `Vorbis` | No | `1.15` | `128 kbps` -> `147.2` |
| `Eac3` | No | `1.05` | `384 kbps` -> `403.2` |
| `Ac3` | No | `0.90` | `384 kbps` -> `345.6` |
| `Mp3` | No | `0.85` | `192 kbps` -> `163.2` |
| `Unknown(_)` | No | Rejected (`AUD-08`) | Excluded from standard selection |

### Language, Commentary & Channel Rules
1. **BCP-47 Language Matching (`language_match_tier`):** Exact case-insensitive match (`3`) > primary subtag match (`2`, e.g., `"en"` vs `"en-US"`) > untagged track (`1`) > mismatched language (`0`).
2. **Missing Language Policy (`AUD-03`):** `MissingLanguagePolicy::AcceptAsFallback` permits untagged tracks without inventing a language; `MissingLanguagePolicy::RejectIfLanguageRequired` rejects untagged tracks when a specific language is required.
3. **Descriptive Commentary Avoidance (`AUD-04`):** When `avoid_descriptive_commentary == true` (default), normal audio tracks always outrank descriptive/commentary tracks even if the commentary track carries a higher bitrate.
4. **Channel Preference (`AUD-05`):** Supports `PreserveBest`, `PreferStereo`, and `PreferMultichannel` (5.1/7.1).

---

## 3. Strict vs Approved Fallback Policies & Selection Trace

- **`FallbackPolicy::StrictPrompt` (Default):** Never silently downgrades an explicit resolution, FPS, codec, language, or exact format ID. Returns `ExactSelectionUnavailable { requested, reason, fallback_permitted: false, available_alternatives }`.
- **`FallbackPolicy::ApprovedPreset`:** Applies ONLY explicitly authorized rules (`approved_fallback_nearest_lower_resolution` strictly `<= requested_height` with zero upscaling; `approved_fallback_relaxed_fps_or_codec`), and marks `SelectionOrigin::ApprovedFallback` + `explanation.used_approved_fallback = true`.
- **Explainability (`SelectionExplanation`):** Every selection includes `policy_summary`, `user_requested`, `used_approved_fallback`, step-by-step `decision_steps`, and `tie_breaker_applied`.
