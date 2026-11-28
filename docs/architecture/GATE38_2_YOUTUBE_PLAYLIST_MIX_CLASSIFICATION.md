# GATE 38.2 — YOUTUBE VIDEO, PLAYLIST & DYNAMIC MIX/RADIO CLASSIFICATION

## 1. Deterministic Local Classification Rules (`crates/tdm-core/src/v2/input.rs`)

YouTube hosts recognized: `youtube.com`, `www.youtube.com`, `m.youtube.com`, `music.youtube.com`, `youtu.be`, `youtube-nocookie.com`, and `*.youtube.com`.

All URL forms are classified purely locally in `< 5 µs` without executing `yt-dlp`:

| URL Family | Parsed Context | `preliminary_kind` | `recommended_action` | `ambiguity` | Test Evidence |
|---|---|---|---|---|---|
| `youtube.com/watch?v=<11ch>` / `m.youtube.com/watch?v=...` | `video_id`, `is_mobile`, `start_time_secs` (`t=`/`time_continue=`) | `SingleMedia` | `DownloadDirectly` | `None` | `YT-01`, `INP-04` |
| `youtu.be/<11ch>?t=120` | `video_id`, `start_time_secs` | `SingleMedia` | `DownloadDirectly` | `None` | `YT-02` |
| `youtube.com/shorts/<11ch>` | `video_id`, `is_shorts=true` | `SingleMedia` | `DownloadDirectly` | `None` | `YT-03` |
| `youtube.com/live/<11ch>` | `video_id`, `is_live_path=true`, `live_hint_unconfirmed=true` | `SingleMedia` (never assumes `LiveNow`!) | `DownloadDirectly` | `None` | `YT-04`, `LIVE-04` |
| `youtube.com/playlist?list=PL...` | `playlist_id`, `StandardPlaylist` | `Playlist` | `InspectPlaylist` | `None` | `YT-05` |
| `youtube.com/playlist?list=RDMM...` | `playlist_id`, `DynamicMixRadio` | `DynamicMixRadio` | `Unsupported` | `None` | `YT-06` |
| `youtube.com/watch?v=<id>&list=RD...` / `start_radio=1` | `video_id` + `playlist_id`, `DynamicMixRadio` | `DynamicMixRadio` | `DownloadCurrentVideo` | `None` | `YT-06`, `YT-07`, `YT-10` |
| `youtube.com/watch?v=<id>&list=PL...` / `OLAK...` | `video_id` + `playlist_id`, `StandardPlaylist` | `SingleMedia` | `PromptVideoOrPlaylist` | `VideoAndPlaylist` | `INP-06`, `YT-08`, `YT-10` |
| `youtube.com/watch?v=short` / invalid chars / empty | Rejected upfront | `Err(InvalidYoutubeVideoId)` | — | — | `YT-09` |

---

## 2. Video ID & Playlist ID Validation

- **Video ID (`is_valid_youtube_video_id`):** Strictly requires 11 ASCII characters matching `[A-Za-z0-9_-]{11}`. Malformed or empty IDs fail closed with `InputValidationError::InvalidYoutubeVideoId` (`YT-09`).
- **List Prefix Taxonomy (`classify_youtube_list_id`):**
  - `WL`, `LL` -> `YoutubeListKind::PrivateUserList`
  - `RD*` (`RD`, `RDAMVM`, `RDMM`, `RDCLAK`, `RDEM`, `RDQM`, `RDAO`), `UL*`, or `start_radio=1` -> `YoutubeListKind::DynamicMixRadio`
  - `PL*`, `OLAK*`, `UU*`, `FL*`, `PU*`, `EL*`, `TLGG*`, or valid `>= 10`-char alphanumeric/dash/underscore list -> `YoutubeListKind::StandardPlaylist`
  - Otherwise -> `YoutubeListKind::UnknownList`

---

## 3. Anti-Auto-Expansion & Dynamic Mix/Radio Protections

1. **No Unbounded Mix/Radio Enumeration (`YT-06`, `YT-07`, `YT-10`):**
   - `MediaDiscoveryCoordinator::extract_mix_current_video` NEVER calls `extract_playlist_json`.
   - When a `video_id` is present, it inspects ONLY `single_video_canonical_url` (`https://www.youtube.com/watch?v=<id>`), preserves the original `source_url`, emits `recommended_action = RecommendedInputAction::DownloadCurrentVideo`, marks `capabilities.can_download_current_video_only = true`, and disables global caching (`TTL = 0`) so a dynamic Mix never persists as a finite playlist.
2. **Explicit Ambiguity Preservation (`INP-06`, `YT-08`, `YT-10`):**
   - Under default `PlaylistSelectionMode::AutoSafe`, a URL carrying both `v=<id>` and `list=PL...` NEVER triggers playlist expansion (`playlist_calls == 0` verified in `YT-10`).
   - Both canonical URLs are preserved inside `InputAmbiguity::VideoAndPlaylist`, and `DiscoveryResult.status` is set to `DiscoveryStatus::RequiresDisambiguation` with `RecommendedInputAction::PromptVideoOrPlaylist` so Gate 38.4's UI can let the user explicitly choose single video vs playlist.
3. **Bounded Standard Playlist Preview (`YT-05`, `CMP-01..08`):**
   - Explicit playlist inspection always passes `--flat-playlist --playlist-end <= MAX_PLAYLIST_DISCOVERY_ITEMS (200)` in `resolver/extractor.rs`.
   - `PlaylistContextMetadata` reports `reported_item_count`, `returned_item_count`, `max_items_limit`, and `truncated`, and returns `DiscoveryErrorCode::PlaylistExpansionLimit` when `strict_playlist_limit = true` and requested items exceed `200`.
4. **No DRM Bypass / Credential Harvesting:**
   - DRM formats are flagged `available = false` (`DRM-protected format`) and private/login-gated errors map cleanly to `PrivateContent` / `AuthenticationRequired` without automatically importing browser cookies.
