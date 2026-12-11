use sha2::Digest;
use std::collections::HashMap;
use std::time::Duration;
use url::Url;

use crate::error::{EngineError, Result};
use crate::resolver::extractor::{
    execute_yt_dlp_dump, execute_yt_dlp_playlist_dump, DEFAULT_RESOLVER_TIMEOUT,
    GENERIC_RESOLVER_TIMEOUT,
};
use crate::resolver::models::{
    DownloadCapability, FilesizeType, MediaMetadata, PlaylistItem, PlaylistMetadata,
    ResolvedMediaFormat,
};
use crate::resolver::ssrf::validate_safe_media_url;

pub struct MediaResolver {
    client: reqwest::Client,
    db: Option<crate::db::Database>,
}

impl Default for MediaResolver {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaResolver {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .redirect(crate::resolver::ssrf::ssrf_safe_redirect_policy())
            .build()
            .unwrap_or_default();
        Self { client, db: None }
    }

    pub fn with_database(mut self, db: crate::db::Database) -> Self {
        self.db = Some(db);
        self
    }

    pub fn db(&self) -> Option<&crate::db::Database> {
        self.db.as_ref()
    }

    /// Resolves media metadata using multi-strategy discovery orchestrator across platform extractors,
    /// candidate streams, and HTML media extraction fallback.
    pub async fn resolve_with_request(
        &self,
        req: &crate::resolver::models::ResolveRequest,
    ) -> Result<MediaMetadata> {
        let orchestrator = crate::resolver::orchestrator::DiscoveryOrchestrator::new();
        orchestrator.resolve_multi_strategy(self, req).await
    }

    /// Resolves media metadata for any direct URL, streaming manifest, or video platform webpage.
    pub async fn resolve(&self, raw_url: &str) -> Result<MediaMetadata> {
        self.resolve_with_options(raw_url, false).await
    }

    /// Resolves media metadata with optional cache bypass.
    pub async fn resolve_with_options(
        &self,
        raw_url: &str,
        force_refresh: bool,
    ) -> Result<MediaMetadata> {
        self.resolve_with_options_budget(raw_url, force_refresh, None)
            .await
    }

    /// Resolves media metadata with optional cache bypass and an explicit remaining budget.
    pub async fn resolve_with_options_budget(
        &self,
        raw_url: &str,
        force_refresh: bool,
        budget: Option<Duration>,
    ) -> Result<MediaMetadata> {
        let safe_url = validate_safe_media_url(raw_url).await?;
        let url_str = safe_url.as_str();

        // 0. Protected streaming platforms (Plex, Netflix, etc.)
        if url_str.contains("plex.tv") {
            return Err(EngineError::Other(
                "watch.plex.tv content is DRM-protected and not licensed for offline download."
                    .to_string(),
            ));
        }

        // 1. Direct Media Resource Probe (.mp4, .webm, .mp3, etc.)
        if is_direct_media_extension(url_str) {
            if let Ok(direct_meta) = self.probe_direct_media(url_str).await {
                return Ok(direct_meta);
            }
        }

        // 2. Direct HLS Manifest Probe (.m3u8)
        if url_str.contains(".m3u8") {
            if let Ok(hls_meta) = self.probe_direct_hls(url_str).await {
                return Ok(hls_meta);
            }
        }

        // 3. Direct DASH Manifest Probe (.mpd)
        if url_str.contains(".mpd") {
            if let Ok(dash_meta) = self.probe_direct_dash(url_str).await {
                return Ok(dash_meta);
            }
        }

        // 4. Normalize platform media URLs for universal extractor (e.g. Facebook /reels/<id> -> /reel/<id>)
        let target_url = normalize_platform_media_url(url_str)?;
        let redacted_target = crate::resolver::orchestrator::redact_url_for_log(&target_url);

        // Cache Check: If caching is available and force_refresh is false, check SQLite cache first
        let cache_id = crate::resolver::cache::normalize_cache_key(&target_url);
        if !force_refresh {
            if let (Some(ref db), Some(ref cid)) = (&self.db, &cache_id) {
                if let Ok(Some(cached_meta)) = db.get_format_cache(&cid.cache_key) {
                    if crate::resolver::cache::is_valid_cached_metadata(&cached_meta) {
                        tracing::info!(
                            "[FormatCache] Hit for {} (key: {})",
                            redacted_target,
                            cid.cache_key
                        );
                        return Ok(cached_meta);
                    }
                    tracing::warn!(
                        "[FormatCache] Evicting incomplete/incompatible entry for {} (key: {})",
                        redacted_target,
                        cid.cache_key
                    );
                    let _ = db.invalidate_format_cache(&cid.cache_key);
                }
            }
        }

        // 5. Universal Platform Extraction via yt-dlp with adaptive and bounded timeouts
        let is_platform = is_known_platform_domain(&target_url);
        let default_timeout = if is_platform {
            DEFAULT_RESOLVER_TIMEOUT
        } else {
            GENERIC_RESOLVER_TIMEOUT
        };
        let timeout = match budget {
            Some(b) if b.is_zero() => {
                return Err(EngineError::Other(
                    "Media resolution timed out before extractor could run.".to_string(),
                ));
            }
            Some(b) => default_timeout.min(b),
            None => default_timeout,
        };

        match execute_yt_dlp_dump(&target_url, Some(timeout)).await {
            Ok(json_val) => {
                let parsed = self.parse_ytdlp_metadata(&target_url, &json_val)?;
                // Cache Store: If eligible, persist sanitized metadata with standard TTL
                if let (Some(ref db), Some(ref cid)) = (&self.db, &cache_id) {
                    if crate::resolver::cache::is_cacheable(&parsed)
                        && crate::resolver::cache::is_valid_cached_metadata(&parsed)
                    {
                        let _ = db.set_format_cache(
                            &cid.cache_key,
                            &cid.platform,
                            &cid.video_id,
                            &cid.canonical_url,
                            &parsed,
                            crate::resolver::cache::DEFAULT_CACHE_TTL_SECS,
                        );
                        tracing::info!(
                            "[FormatCache] Stored {} (key: {})",
                            redacted_target,
                            cid.cache_key
                        );
                    }
                }
                Ok(parsed)
            }
            Err(e) => {
                // Preserve platform extractor errors instead of masking them with HTML probe errors
                if is_platform
                    && crate::resolver::orchestrator::is_definitive_platform_error(&e.to_string())
                {
                    return Err(e);
                }
                // Fallback for generic URLs or direct media hosted cleanly: try probing as direct stream
                if let Ok(direct_meta) = self.probe_direct_media(url_str).await {
                    return Ok(direct_meta);
                }
                Err(e)
            }
        }
    }

    /// Resolves metadata and item list for a media playlist (e.g. YouTube playlist, channel).
    pub async fn resolve_playlist(
        &self,
        raw_url: &str,
        limit: Option<usize>,
    ) -> Result<PlaylistMetadata> {
        let safe_url = validate_safe_media_url(raw_url).await?;
        let url_str = safe_url.as_str();

        // Reject YouTube Mix / Radio collections as unsupported
        let lower = url_str.to_lowercase();
        if (lower.contains("list=rd")
            || lower.contains("list=ul")
            || lower.contains("start_radio=1"))
            && !lower.contains("list=pl")
            && !lower.contains("list=olak")
        {
            return Err(EngineError::Other(
                "YouTube Mix/Radio queues are auto-generated dynamic collections and cannot be downloaded as a fixed batch.".to_string(),
            ));
        }

        let json_val = execute_yt_dlp_playlist_dump(url_str, limit, None).await?;
        parse_ytdlp_playlist_metadata(url_str, &json_val)
    }

    /// Probes direct media URLs via HTTP HEAD/GET.
    pub async fn probe_direct_media(&self, url: &str) -> Result<MediaMetadata> {
        let resp = match self
            .client
            .head(url)
            .header(
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) TORI/2.0",
            )
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => r,
            _ => self
                .client
                .get(url)
                .header(
                    "User-Agent",
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) TORI/2.0",
                )
                .header(reqwest::header::RANGE, "bytes=0-1024")
                .send()
                .await
                .map_err(EngineError::Http)?,
        };

        let status = resp.status();
        if !status.is_success() {
            return Err(EngineError::InvalidUrl(format!(
                "Target returned non-success HTTP status {}",
                status
            )));
        }
        let headers = resp.headers().clone();

        let content_type = headers
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_lowercase();

        // Route streaming manifests if indicated by Content-Type header or URL
        if content_type.contains("mpegurl") || url.contains(".m3u8") {
            return self.probe_direct_hls(url).await;
        }
        if content_type.contains("dash+xml") || url.contains(".mpd") {
            return self.probe_direct_dash(url).await;
        }

        // Reject HTML responses
        if content_type.starts_with("text/html") {
            return Err(EngineError::InvalidUrl(
                "Target returned HTML webpage".to_string(),
            ));
        }

        // Reject non-media MIME types: text documents, subtitles, pdfs, images, archives, application binaries
        if content_type.starts_with("text/")
            || content_type.starts_with("image/")
            || content_type.contains("pdf")
            || content_type.contains("zip")
            || content_type.contains("json")
            || content_type.contains("xml")
        {
            return Err(EngineError::InvalidUrl(
                "Target is not a valid audio or video resource (rejected non-media MIME type)"
                    .to_string(),
            ));
        }

        let content_length = headers
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .or_else(|| {
                headers
                    .get(reqwest::header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.rsplit('/').next())
                    .and_then(|v| v.parse::<u64>().ok())
            });

        let filename = extract_filename(url, &headers);
        let ext = filename.rsplit('.').next().unwrap_or("").to_lowercase();

        let is_video_mime = content_type.starts_with("video/");
        let is_audio_mime = content_type.starts_with("audio/");

        let is_video_ext = matches!(
            ext.as_str(),
            "mp4" | "m4v" | "webm" | "mkv" | "mov" | "avi" | "flv" | "wmv" | "ts" | "3gp" | "ogv"
        );
        let is_audio_ext = matches!(
            ext.as_str(),
            "mp3" | "m4a" | "aac" | "flac" | "wav" | "ogg" | "opus" | "weba" | "wma"
        );

        if !is_video_mime && !is_audio_mime && !is_video_ext && !is_audio_ext {
            return Err(EngineError::InvalidUrl(
                "Target is not a valid audio or video resource".to_string(),
            ));
        }

        let is_audio = is_audio_mime || is_audio_ext;
        let container = if !ext.is_empty() && (is_video_ext || is_audio_ext) {
            ext
        } else if is_audio {
            "mp3".to_string()
        } else {
            "mp4".to_string()
        };

        let format = ResolvedMediaFormat {
            format_id: "direct".to_string(),
            format_note: Some(
                if is_audio {
                    "Direct Audio"
                } else {
                    "Direct Video"
                }
                .to_string(),
            ),
            width: None,
            height: None,
            resolution_label: if is_audio { "Audio" } else { "Original" }.to_string(),
            fps: None,
            vcodec: if is_audio {
                None
            } else {
                Some("Original".to_string())
            },
            acodec: Some("Original".to_string()),
            container,
            protocol: "https".to_string(),
            bitrate_kbps: None,
            has_video: !is_audio,
            has_audio: true,
            filesize: content_length,
            filesize_approx: None,
            filesize_type: if content_length.is_some() {
                FilesizeType::Exact
            } else {
                FilesizeType::Unknown
            },
            requires_merge: false,
            merge_audio_format_id: None,
            audio_channels: None,
            sample_rate: None,
            download_capability: DownloadCapability::NativeHttp,
            unavailable_reason: None,
            direct_stream_url: Some(url.to_string()),
            http_headers: None,
        };

        Ok(MediaMetadata {
            source_url: url.to_string(),
            webpage_url: url.to_string(),
            site_name: "Direct Download".to_string(),
            title: filename,
            media_id: format!("{:x}", sha2::Sha256::digest(url.as_bytes())),
            duration_seconds: None,
            thumbnail_url: None,
            extractor: "direct_http".to_string(),
            formats: vec![format],
            is_direct_media: true,
            is_cached: None,
        })
    }

    /// Probes direct HLS master or media playlists.
    pub(crate) async fn probe_direct_hls(&self, url: &str) -> Result<MediaMetadata> {
        let resp = self
            .client
            .get(url)
            .header(
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) TORI/2.0",
            )
            .send()
            .await
            .map_err(EngineError::Http)?;

        if !resp.status().is_success() {
            return Err(EngineError::InvalidUrl(format!(
                "HLS probe returned HTTP status {}",
                resp.status()
            )));
        }
        let read_cancel = tokio_util::sync::CancellationToken::new();
        let body = crate::v2::bounded_http::read_bounded_response_text(
            resp,
            crate::v2::bounded_http::ResponseCategory::HlsManifest,
            &read_cancel,
            crate::v2::bounded_http::DEFAULT_BOUNDED_READ_TIMEOUT,
        )
        .await
        .map_err(|e| EngineError::InvalidUrl(format!("HLS manifest read rejected: {}", e)))?;
        if !body.contains("#EXTM3U") {
            return Err(EngineError::InvalidUrl(
                "Not a valid HLS playlist".to_string(),
            ));
        }

        let mut formats = Vec::new();

        if let Ok(master) = crate::hls::parser::parse_master_playlist(&body, url) {
            for (idx, v) in master.variants.into_iter().enumerate() {
                let res_label = if let Some((_w, h)) = v.resolution {
                    format!("{}p", h)
                } else {
                    format!("Variant {}", idx + 1)
                };

                formats.push(ResolvedMediaFormat {
                    format_id: format!("hls_{}", idx + 1),
                    format_note: Some(format!("HLS {}", res_label)),
                    width: v.resolution.map(|(w, _)| w),
                    height: v.resolution.map(|(_, h)| h),
                    resolution_label: res_label,
                    fps: None,
                    vcodec: v.codecs.clone(),
                    acodec: Some("aac".to_string()),
                    container: "mp4".to_string(),
                    protocol: "m3u8".to_string(),
                    bitrate_kbps: Some(v.bandwidth as f64 / 1000.0),
                    has_video: true,
                    has_audio: true,
                    filesize: None,
                    filesize_approx: None,
                    filesize_type: FilesizeType::Unknown,
                    requires_merge: false,
                    merge_audio_format_id: None,
                    audio_channels: None,
                    sample_rate: None,
                    download_capability: DownloadCapability::NativeHls,
                    unavailable_reason: None,
                    direct_stream_url: Some(v.uri),
                    http_headers: None,
                });
            }
        }

        if formats.is_empty() {
            formats.push(ResolvedMediaFormat {
                format_id: "hls_stream".to_string(),
                format_note: Some("HLS VOD Stream".to_string()),
                width: None,
                height: None,
                resolution_label: "Auto".to_string(),
                fps: None,
                vcodec: None,
                acodec: None,
                container: "mp4".to_string(),
                protocol: "m3u8".to_string(),
                bitrate_kbps: None,
                has_video: true,
                has_audio: true,
                filesize: None,
                filesize_approx: None,
                filesize_type: FilesizeType::Unknown,
                requires_merge: false,
                merge_audio_format_id: None,
                audio_channels: None,
                sample_rate: None,
                download_capability: DownloadCapability::NativeHls,
                unavailable_reason: None,
                direct_stream_url: Some(url.to_string()),
                http_headers: None,
            });
        }

        Ok(MediaMetadata {
            source_url: url.to_string(),
            webpage_url: url.to_string(),
            site_name: "HLS Stream".to_string(),
            title: extract_filename(url, &reqwest::header::HeaderMap::new()),
            media_id: format!("{:x}", sha2::Sha256::digest(url.as_bytes())),
            duration_seconds: None,
            thumbnail_url: None,
            extractor: "hls".to_string(),
            formats,
            is_direct_media: true,
            is_cached: None,
        })
    }

    /// Probes direct DASH MPD manifests.
    pub(crate) async fn probe_direct_dash(&self, url: &str) -> Result<MediaMetadata> {
        let resp = self
            .client
            .get(url)
            .header(
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) TORI/2.0",
            )
            .send()
            .await
            .map_err(EngineError::Http)?;

        if !resp.status().is_success() {
            return Err(EngineError::InvalidUrl(format!(
                "DASH probe returned HTTP status {}",
                resp.status()
            )));
        }
        let read_cancel = tokio_util::sync::CancellationToken::new();
        let body = crate::v2::bounded_http::read_bounded_response_text(
            resp,
            crate::v2::bounded_http::ResponseCategory::DashManifest,
            &read_cancel,
            crate::v2::bounded_http::DEFAULT_BOUNDED_READ_TIMEOUT,
        )
        .await
        .map_err(|e| EngineError::InvalidUrl(format!("DASH manifest read rejected: {}", e)))?;
        let mpd = crate::dash::parser::parse_mpd_manifest(&body, url)?;

        let mut formats = Vec::new();
        for period in &mpd.periods {
            for adapt in &period.adaptation_sets {
                let is_video = adapt.content_type.as_deref() == Some("video")
                    || adapt
                        .mime_type
                        .as_deref()
                        .map(|m| m.starts_with("video/"))
                        .unwrap_or(false);
                if !is_video {
                    continue;
                }
                for rep in &adapt.representations {
                    let res_label = if let Some(h) = rep.height {
                        format!("{}p", h)
                    } else {
                        format!("DASH {}", rep.id)
                    };

                    formats.push(ResolvedMediaFormat {
                        format_id: format!("dash_{}", rep.id),
                        format_note: Some(format!("DASH {}", res_label)),
                        width: rep.width,
                        height: rep.height,
                        resolution_label: res_label,
                        fps: None,
                        vcodec: rep.codecs.clone(),
                        acodec: Some("aac".to_string()),
                        container: "mp4".to_string(),
                        protocol: "mpd".to_string(),
                        bitrate_kbps: Some(rep.bandwidth as f64 / 1000.0),
                        has_video: true,
                        has_audio: true,
                        filesize: None,
                        filesize_approx: None,
                        filesize_type: FilesizeType::Unknown,
                        requires_merge: false,
                        merge_audio_format_id: None,
                        audio_channels: None,
                        sample_rate: None,
                        download_capability: DownloadCapability::NativeDash,
                        unavailable_reason: None,
                        direct_stream_url: Some(url.to_string()),
                        http_headers: None,
                    });
                }
            }
        }

        if formats.is_empty() {
            formats.push(ResolvedMediaFormat {
                format_id: "dash_stream".to_string(),
                format_note: Some("DASH VOD Stream".to_string()),
                width: None,
                height: None,
                resolution_label: "Auto".to_string(),
                fps: None,
                vcodec: None,
                acodec: None,
                container: "mp4".to_string(),
                protocol: "mpd".to_string(),
                bitrate_kbps: None,
                has_video: true,
                has_audio: true,
                filesize: None,
                filesize_approx: None,
                filesize_type: FilesizeType::Unknown,
                requires_merge: false,
                merge_audio_format_id: None,
                audio_channels: None,
                sample_rate: None,
                download_capability: DownloadCapability::NativeDash,
                unavailable_reason: None,
                direct_stream_url: Some(url.to_string()),
                http_headers: None,
            });
        }

        Ok(MediaMetadata {
            source_url: url.to_string(),
            webpage_url: url.to_string(),
            site_name: "DASH Stream".to_string(),
            title: extract_filename(url, &reqwest::header::HeaderMap::new()),
            media_id: format!("{:x}", sha2::Sha256::digest(url.as_bytes())),
            duration_seconds: mpd.media_presentation_duration,
            thumbnail_url: None,
            extractor: "dash".to_string(),
            formats,
            is_direct_media: true,
            is_cached: None,
        })
    }

    /// Parses yt-dlp machine-readable single JSON output into a structured metadata model.
    pub fn parse_ytdlp_metadata(
        &self,
        original_url: &str,
        json: &serde_json::Value,
    ) -> Result<MediaMetadata> {
        let title = json
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("Untitled Media")
            .to_string();

        let media_id = json
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let webpage_url = json
            .get("webpage_url")
            .and_then(|v| v.as_str())
            .unwrap_or(original_url)
            .to_string();

        let site_name = json
            .get("extractor_key")
            .or_else(|| json.get("extractor"))
            .and_then(|v| v.as_str())
            .unwrap_or("Web Media")
            .to_string();

        let duration_seconds = json.get("duration").and_then(|v| v.as_f64());
        let thumbnail_url = json
            .get("thumbnail")
            .and_then(|v| v.as_str())
            .map(String::from);
        let extractor = json
            .get("extractor")
            .and_then(|v| v.as_str())
            .unwrap_or("yt-dlp")
            .to_string();

        let raw_formats = json
            .get("formats")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        // 1. Separate audio tracks and find the best audio track for merging
        let mut audio_tracks: Vec<ParsedRawFormat> = Vec::new();
        let mut video_tracks: Vec<ParsedRawFormat> = Vec::new();
        let mut progressive_tracks: Vec<ParsedRawFormat> = Vec::new();

        for f in &raw_formats {
            if let Some(parsed) = parse_single_format(f, duration_seconds) {
                if parsed.is_storyboard {
                    continue;
                }
                if parsed.has_video && parsed.has_audio {
                    progressive_tracks.push(parsed);
                } else if parsed.has_video {
                    video_tracks.push(parsed);
                } else if parsed.has_audio {
                    audio_tracks.push(parsed);
                }
            }
        }

        let mut final_formats: Vec<ResolvedMediaFormat> = Vec::new();

        // 2. Add video-only formats paired with compatible audio (or marked requires_merge)
        // Group by resolution height and container to avoid duplicate formats with same resolution
        let mut seen_heights = std::collections::HashSet::new();

        // Sort video tracks descending by height and bitrate
        let mut sorted_videos = video_tracks;
        sorted_videos.sort_by(|a, b| {
            let h_a = a.height.unwrap_or(0);
            let h_b = b.height.unwrap_or(0);
            if h_a != h_b {
                return h_b.cmp(&h_a);
            }
            let br_a = a.bitrate_kbps.unwrap_or(0.0) as u64;
            let br_b = b.bitrate_kbps.unwrap_or(0.0) as u64;
            br_b.cmp(&br_a)
        });

        for v in sorted_videos {
            let h = v.height.unwrap_or(0);
            let w = v.width.unwrap_or(0);
            let key = (w, h, v.container.clone());
            if seen_heights.contains(&key) && h > 0 {
                continue;
            }
            seen_heights.insert(key);

            let res_label = if let (Some(w), Some(h)) = (v.width, v.height) {
                if h > w && w > 0 {
                    format!("{} × {} · Portrait", w, h)
                } else {
                    format!("{}p", h)
                }
            } else if let Some(h) = v.height {
                format!("{}p", h)
            } else {
                v.resolution_label.clone()
            };

            // Select compatible audio and strictly standards-compliant container
            let (chosen_audio, output_container) =
                select_compatible_audio_and_container(&v, &audio_tracks);

            // Calculate combined filesize if paired with chosen audio
            let (combo_size, combo_approx, size_type, merge_id) = if let Some(ref a) = chosen_audio
            {
                let merge_id = Some(a.format_id.clone());
                match (v.filesize, a.filesize) {
                    (Some(v_sz), Some(a_sz)) => {
                        (Some(v_sz + a_sz), None, FilesizeType::Exact, merge_id)
                    }
                    _ => {
                        let v_eff = v.filesize.or(v.filesize_approx);
                        let a_eff = a.filesize.or(a.filesize_approx);
                        match (v_eff, a_eff) {
                            (Some(v_e), Some(a_e)) => {
                                (None, Some(v_e + a_e), FilesizeType::Estimated, merge_id)
                            }
                            _ => (None, None, FilesizeType::Unknown, merge_id),
                        }
                    }
                }
            } else {
                (v.filesize, v.filesize_approx, v.filesize_type, None)
            };

            let format_id_spec = if let Some(ref a) = chosen_audio {
                format!("{}+{}", v.format_id, a.format_id)
            } else {
                v.format_id.clone()
            };

            let final_note = if chosen_audio.is_some() {
                v.format_note
                    .as_deref()
                    .map(|n| {
                        if n.to_lowercase().contains("dash") {
                            "DASH video (merges audio)".to_string()
                        } else {
                            format!("{} · Merges audio", n)
                        }
                    })
                    .or(Some("DASH video (merges audio)".to_string()))
            } else if !v.has_audio {
                Some("Video only (no audio)".to_string())
            } else {
                v.format_note.clone()
            };

            final_formats.push(ResolvedMediaFormat {
                format_id: format_id_spec,
                format_note: final_note,
                width: v.width,
                height: v.height,
                resolution_label: res_label,
                fps: v.fps,
                vcodec: v.vcodec.clone(),
                acodec: chosen_audio.as_ref().and_then(|a| a.acodec.clone()),
                container: output_container,
                protocol: v.protocol.clone(),
                bitrate_kbps: v.bitrate_kbps,
                has_video: true,
                has_audio: chosen_audio.is_some(),
                filesize: combo_size,
                filesize_approx: combo_approx,
                filesize_type: size_type,
                requires_merge: chosen_audio.is_some(),
                merge_audio_format_id: merge_id,
                audio_channels: chosen_audio.as_ref().and_then(|a| a.audio_channels),
                sample_rate: chosen_audio.as_ref().and_then(|a| a.sample_rate),
                download_capability: DownloadCapability::ManagedExtractor,
                unavailable_reason: None,
                direct_stream_url: v.direct_url.clone(),
                http_headers: v.http_headers.clone(),
            });
        }

        // 3. Add progressive tracks (video + audio in single stream) if not redundant
        for p in progressive_tracks {
            let res_label = if let (Some(w), Some(h)) = (p.width, p.height) {
                if h > w && w > 0 {
                    format!("{} × {} · Portrait", w, h)
                } else {
                    format!("{}p", h)
                }
            } else if let Some(h) = p.height {
                format!("{}p", h)
            } else {
                p.resolution_label.clone()
            };

            let prog_note = p
                .format_note
                .as_deref()
                .map(|n| {
                    if !n.is_empty() {
                        format!("{} (progressive)", n)
                    } else {
                        "Video with audio (progressive)".to_string()
                    }
                })
                .or(Some("Video with audio (progressive)".to_string()));

            final_formats.push(ResolvedMediaFormat {
                format_id: p.format_id.clone(),
                format_note: prog_note,
                width: p.width,
                height: p.height,
                resolution_label: res_label,
                fps: p.fps,
                vcodec: p.vcodec.clone(),
                acodec: p.acodec.clone(),
                container: p.container.clone(),
                protocol: p.protocol.clone(),
                bitrate_kbps: p.bitrate_kbps,
                has_video: true,
                has_audio: true,
                filesize: p.filesize,
                filesize_approx: p.filesize_approx,
                filesize_type: p.filesize_type,
                requires_merge: false,
                merge_audio_format_id: None,
                audio_channels: p.audio_channels,
                sample_rate: p.sample_rate,
                download_capability: DownloadCapability::ManagedExtractor,
                unavailable_reason: None,
                direct_stream_url: p.direct_url.clone(),
                http_headers: p.http_headers.clone(),
            });
        }

        // 4. Add audio-only formats
        for a in audio_tracks {
            let label = if let Some(br) = a.bitrate_kbps {
                if br > 0.0 {
                    format!("{:.0}k", br)
                } else {
                    "Audio".to_string()
                }
            } else if let Some(ref note) = a.format_note {
                let clean = note.trim();
                if !clean.is_empty() && clean.len() <= 10 {
                    clean.to_string()
                } else {
                    "Audio".to_string()
                }
            } else {
                "Audio".to_string()
            };

            final_formats.push(ResolvedMediaFormat {
                format_id: a.format_id.clone(),
                format_note: a.format_note.clone(),
                width: None,
                height: None,
                resolution_label: label,
                fps: None,
                vcodec: None,
                acodec: a.acodec.clone(),
                container: a.container.clone(),
                protocol: a.protocol.clone(),
                bitrate_kbps: a.bitrate_kbps,
                has_video: false,
                has_audio: true,
                filesize: a.filesize,
                filesize_approx: a.filesize_approx,
                filesize_type: a.filesize_type,
                requires_merge: false,
                merge_audio_format_id: None,
                audio_channels: a.audio_channels,
                sample_rate: a.sample_rate,
                download_capability: DownloadCapability::ManagedExtractor,
                unavailable_reason: None,
                direct_stream_url: a.direct_url.clone(),
                http_headers: a.http_headers.clone(),
            });
        }

        if final_formats.is_empty() {
            return Err(EngineError::Other(
                "No downloadable media formats could be extracted for this URL.".to_string(),
            ));
        }

        Ok(MediaMetadata {
            source_url: original_url.to_string(),
            webpage_url,
            site_name,
            title,
            media_id,
            duration_seconds,
            thumbnail_url,
            extractor,
            formats: final_formats,
            is_direct_media: false,
            is_cached: Some(false),
        })
    }
}

#[derive(Clone, Debug)]
pub struct ParsedRawFormat {
    pub format_id: String,
    pub format_note: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub resolution_label: String,
    pub fps: Option<f64>,
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
    pub container: String,
    pub protocol: String,
    pub bitrate_kbps: Option<f64>,
    pub has_video: bool,
    pub has_audio: bool,
    pub filesize: Option<u64>,
    pub filesize_approx: Option<u64>,
    pub filesize_type: FilesizeType,
    pub is_storyboard: bool,
    pub audio_channels: Option<u32>,
    pub sample_rate: Option<u32>,
    pub direct_url: Option<String>,
    pub http_headers: Option<HashMap<String, String>>,
}

/// Determines the most compatible audio track and standard-compliant container format for a video stream.
/// Ensures:
/// - H.264 + AAC: MP4
/// - VP9 + Opus: WebM
/// - VP9 + AAC: Matroska/MKV (never mislabeled as WebM)
/// - H.264 + Opus: Matroska/MKV
pub fn select_compatible_audio_and_container(
    v: &ParsedRawFormat,
    audio_tracks: &[ParsedRawFormat],
) -> (Option<ParsedRawFormat>, String) {
    if audio_tracks.is_empty() {
        return (None, v.container.clone());
    }

    let is_vp9_or_webm = v.container == "webm"
        || v.vcodec.as_deref().unwrap_or("").contains("vp9")
        || v.vcodec.as_deref().unwrap_or("").contains("vp09")
        || v.vcodec.as_deref().unwrap_or("").contains("vp8");

    let is_mp4_or_h264 = v.container == "mp4"
        || v.vcodec.as_deref().unwrap_or("").contains("avc")
        || v.vcodec.as_deref().unwrap_or("").contains("h264")
        || v.vcodec.as_deref().unwrap_or("").contains("hevc")
        || v.vcodec.as_deref().unwrap_or("").contains("h265");

    if is_vp9_or_webm {
        // Look for Opus or Vorbis audio for strictly compliant WebM
        let opus_track = audio_tracks
            .iter()
            .filter(|a| {
                a.container == "webm"
                    || a.container == "opus"
                    || a.acodec
                        .as_deref()
                        .map(|c| c.contains("opus") || c.contains("vorbis"))
                        .unwrap_or(false)
            })
            .max_by_key(|a| a.bitrate_kbps.unwrap_or(0.0) as i64);

        if let Some(opus) = opus_track {
            (Some(opus.clone()), "webm".to_string())
        } else {
            // Only AAC / non-WebM audio available with VP9:
            // Standard WebM container prohibits AAC. Must use Matroska (MKV).
            let best_other = audio_tracks
                .iter()
                .max_by_key(|a| a.bitrate_kbps.unwrap_or(0.0) as i64);
            (best_other.cloned(), "mkv".to_string())
        }
    } else if is_mp4_or_h264 {
        // Look for AAC/M4A audio for strictly compliant MP4
        let aac_track = audio_tracks
            .iter()
            .filter(|a| {
                a.container == "m4a"
                    || a.container == "mp4"
                    || a.acodec
                        .as_deref()
                        .map(|c| c.contains("mp4a") || c.contains("aac"))
                        .unwrap_or(false)
            })
            .max_by_key(|a| a.bitrate_kbps.unwrap_or(0.0) as i64);

        if let Some(aac) = aac_track {
            (Some(aac.clone()), "mp4".to_string())
        } else {
            // Non-AAC audio paired with H.264
            let best_other = audio_tracks
                .iter()
                .max_by_key(|a| a.bitrate_kbps.unwrap_or(0.0) as i64);
            (best_other.cloned(), "mkv".to_string())
        }
    } else {
        // Other video codecs (e.g. AV1)
        let best_audio = audio_tracks
            .iter()
            .max_by_key(|a| a.bitrate_kbps.unwrap_or(0.0) as i64);
        let container = if v.container == "webm" {
            let is_opus = best_audio
                .as_ref()
                .and_then(|a| a.acodec.as_deref())
                .map(|c| c.contains("opus") || c.contains("vorbis"))
                .unwrap_or(false);
            if is_opus {
                "webm".to_string()
            } else {
                "mkv".to_string()
            }
        } else if v.container == "mp4" {
            let is_aac = best_audio
                .as_ref()
                .and_then(|a| a.acodec.as_deref())
                .map(|c| c.contains("mp4a") || c.contains("aac"))
                .unwrap_or(false);
            if is_aac {
                "mp4".to_string()
            } else {
                "mkv".to_string()
            }
        } else {
            v.container.clone()
        };
        (best_audio.cloned(), container)
    }
}

pub fn extract_bitrate_kbps_from_url(url: &str) -> Option<f64> {
    if let Some(pos) = url.find("bitrate=") {
        let after = &url[pos + 8..];
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(b) = digits.parse::<f64>() {
            if b > 0.0 {
                return Some(if b > 5000.0 { b / 1000.0 } else { b });
            }
        }
    }
    None
}

pub fn parse_single_format(
    f: &serde_json::Value,
    duration_seconds: Option<f64>,
) -> Option<ParsedRawFormat> {
    let format_id = f.get("format_id")?.as_str()?.to_string();
    let format_note = f
        .get("format_note")
        .and_then(|v| v.as_str())
        .map(String::from);
    let protocol = f
        .get("protocol")
        .and_then(|v| v.as_str())
        .unwrap_or("https")
        .to_string();

    let container = f
        .get("ext")
        .and_then(|v| v.as_str())
        .unwrap_or("mp4")
        .to_string();

    let vcodec = f.get("vcodec").and_then(|v| v.as_str()).map(String::from);
    let acodec = f.get("acodec").and_then(|v| v.as_str()).map(String::from);

    let is_storyboard = format_note.as_deref() == Some("storyboard")
        || protocol == "mhtml"
        || container == "mhtml"
        || container == "jpg"
        || container == "jpeg"
        || (vcodec.as_deref() == Some("none") && acodec.as_deref() == Some("none"));

    let has_video = match vcodec.as_deref() {
        Some("none") => false,
        Some(_) => true,
        None => !matches!(
            container.as_str(),
            "m4a" | "mp3" | "opus" | "aac" | "flac" | "wav" | "ogg"
        ),
    };

    let has_audio = match acodec.as_deref() {
        Some("none") => false,
        Some(_) => true,
        None => true,
    };

    let width = f.get("width").and_then(|v| v.as_u64()).map(|w| w as u32);
    let height = f.get("height").and_then(|v| v.as_u64()).map(|h| h as u32);

    let resolution_label = if let (Some(w), Some(h)) = (width, height) {
        if h > w && w > 0 {
            format!("{} × {} · Portrait", w, h)
        } else {
            format!("{}p", h)
        }
    } else if let Some(h) = height {
        format!("{}p", h)
    } else if has_audio && !has_video {
        "Audio Only".to_string()
    } else if let Some(res_str) = f.get("resolution").and_then(|v| v.as_str()) {
        if let Some((w_s, h_s)) = res_str.split_once('x') {
            if let (Ok(w), Ok(h)) = (w_s.trim().parse::<u32>(), h_s.trim().parse::<u32>()) {
                if h > w && w > 0 {
                    format!("{} × {} · Portrait", w, h)
                } else {
                    format!("{}p", h)
                }
            } else {
                res_str.to_string()
            }
        } else {
            res_str.to_string()
        }
    } else if let Some(note) = format_note.as_deref() {
        if !note.is_empty() {
            note.to_uppercase()
        } else {
            "Media".to_string()
        }
    } else {
        "Media".to_string()
    };

    let fps = f.get("fps").and_then(|v| v.as_f64());

    let direct_url = f.get("url").and_then(|v| v.as_str()).map(String::from);

    let tbr = f.get("tbr").and_then(|v| v.as_f64()).filter(|&b| b > 0.0);
    let vbr = f.get("vbr").and_then(|v| v.as_f64()).filter(|&b| b > 0.0);
    let abr = f.get("abr").and_then(|v| v.as_f64()).filter(|&b| b > 0.0);
    let raw_bitrate = f
        .get("bitrate")
        .and_then(|v| v.as_f64())
        .filter(|&b| b > 0.0)
        .map(|b| if b > 5000.0 { b / 1000.0 } else { b });
    let url_bitrate = direct_url
        .as_deref()
        .and_then(extract_bitrate_kbps_from_url);

    let bitrate_kbps = tbr
        .or_else(|| {
            if vbr.is_some() || abr.is_some() {
                Some(vbr.unwrap_or(0.0) + abr.unwrap_or(0.0))
            } else {
                None
            }
        })
        .or(raw_bitrate)
        .or(url_bitrate)
        .or_else(|| {
            format_note.as_deref().and_then(|note| {
                let trimmed = note.trim().trim_end_matches("bps").trim_end_matches('k');
                trimmed.parse::<f64>().ok().filter(|&b| b > 0.0)
            })
        });

    let raw_filesize = f
        .get("filesize")
        .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|n| n as u64)))
        .filter(|&sz| sz > 0);
    let raw_filesize_approx = f
        .get("filesize_approx")
        .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|n| n as u64)))
        .filter(|&sz| sz > 0);

    let fmt_duration = f
        .get("duration")
        .and_then(|v| v.as_f64())
        .filter(|&d| d > 0.0)
        .or(duration_seconds);

    // Gate 12.5.2 Size Reporting Priority:
    // 1. Use exact filesize when reliably available.
    // 2. Otherwise use filesize_approx.
    // 3. Otherwise, where reliable duration and bitrate exist, estimate:
    //    estimated_bytes = duration_seconds × bitrate_kbps × 1000 / 8
    // 4. Otherwise display "Size unknown".
    let (filesize, filesize_approx, filesize_type) = if let Some(sz) = raw_filesize {
        (Some(sz), None, FilesizeType::Exact)
    } else if let Some(approx) = raw_filesize_approx {
        (None, Some(approx), FilesizeType::Estimated)
    } else if let (Some(dur), Some(br)) = (fmt_duration, bitrate_kbps) {
        if dur > 0.0 && br > 0.0 {
            let est_bytes = (dur * br * 1000.0 / 8.0).round() as u64;
            if est_bytes > 0 {
                (None, Some(est_bytes), FilesizeType::Estimated)
            } else {
                (None, None, FilesizeType::Unknown)
            }
        } else {
            (None, None, FilesizeType::Unknown)
        }
    } else {
        (None, None, FilesizeType::Unknown)
    };

    let audio_channels = f
        .get("audio_channels")
        .and_then(|v| v.as_u64())
        .map(|c| c as u32);
    let sample_rate = f.get("asr").and_then(|v| v.as_u64()).map(|r| r as u32);

    let http_headers = f
        .get("http_headers")
        .and_then(|v| v.as_object())
        .map(|obj| {
            let mut map = HashMap::new();
            for (k, v) in obj {
                if let Some(s) = v.as_str() {
                    map.insert(k.clone(), s.to_string());
                }
            }
            map
        });

    Some(ParsedRawFormat {
        format_id,
        format_note,
        width,
        height,
        resolution_label,
        fps,
        vcodec,
        acodec,
        container,
        protocol,
        bitrate_kbps,
        has_video,
        has_audio,
        filesize,
        filesize_approx,
        filesize_type,
        is_storyboard,
        audio_channels,
        sample_rate,
        direct_url,
        http_headers,
    })
}

fn is_direct_media_extension(url: &str) -> bool {
    let lower = url.to_lowercase();
    let clean = lower.split('?').next().unwrap_or(&lower);
    clean.ends_with(".mp4")
        || clean.ends_with(".webm")
        || clean.ends_with(".mkv")
        || clean.ends_with(".mov")
        || clean.ends_with(".avi")
        || clean.ends_with(".mp3")
        || clean.ends_with(".m4a")
        || clean.ends_with(".aac")
        || clean.ends_with(".flac")
        || clean.ends_with(".ogg")
        || clean.ends_with(".opus")
        || clean.ends_with(".wav")
}

fn extract_filename(url: &str, headers: &reqwest::header::HeaderMap) -> String {
    if let Some(cd) = headers.get(reqwest::header::CONTENT_DISPOSITION) {
        if let Ok(cd_str) = cd.to_str() {
            if let Some(filename) = crate::engine::probe::parse_content_disposition_filename(cd_str)
            {
                return filename;
            }
        }
    }

    if let Ok(parsed) = Url::parse(url) {
        if let Some(mut segments) = parsed.path_segments() {
            if let Some(last) = segments.next_back() {
                let decoded = url_decode_str(last);
                let trimmed = decoded.trim();
                if !trimmed.is_empty() && trimmed != "/" {
                    return trimmed.to_string();
                }
            }
        }
    }

    "media_download".to_string()
}

fn url_decode_str(s: &str) -> String {
    url::form_urlencoded::parse(s.as_bytes())
        .next()
        .map(|(k, _)| k.to_string())
        .unwrap_or_else(|| s.to_string())
}

/// Parses yt-dlp flat-playlist JSON into structured PlaylistMetadata.
pub fn parse_ytdlp_playlist_metadata(
    url_str: &str,
    json_val: &serde_json::Value,
) -> Result<PlaylistMetadata> {
    let id = json_val
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown")
        .to_string();

    let title = json_val
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("Untitled Playlist")
        .to_string();

    let webpage_url = json_val
        .get("webpage_url")
        .and_then(|v| v.as_str())
        .unwrap_or(url_str)
        .to_string();

    let extractor = json_val
        .get("extractor")
        .and_then(|v| v.as_str())
        .unwrap_or("generic")
        .to_string();

    let channel = json_val
        .get("channel")
        .or_else(|| json_val.get("uploader"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let thumbnail_url = if let Some(thumb) = json_val.get("thumbnail").and_then(|v| v.as_str()) {
        Some(thumb.to_string())
    } else if let Some(thumbs) = json_val.get("thumbnails").and_then(|v| v.as_array()) {
        thumbs
            .last()
            .and_then(|t| t.get("url").and_then(|u| u.as_str()))
            .map(|s| s.to_string())
    } else {
        None
    };

    let mut items = Vec::new();

    if let Some(entries) = json_val.get("entries").and_then(|v| v.as_array()) {
        for (i, entry) in entries.iter().enumerate() {
            if entry.is_null() {
                continue;
            }
            let item_id = entry
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();

            let item_title = entry
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("Untitled Video")
                .to_string();

            let item_url = if let Some(u) = entry.get("url").and_then(|v| v.as_str()) {
                if let Ok(valid) = crate::resolver::ssrf::validate_http_url_syntax(u) {
                    valid.to_string()
                } else if !item_id.is_empty()
                    && item_id
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                {
                    format!("https://www.youtube.com/watch?v={}", item_id)
                } else {
                    continue;
                }
            } else if !item_id.is_empty()
                && item_id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                format!("https://www.youtube.com/watch?v={}", item_id)
            } else if let Ok(valid) = crate::resolver::ssrf::validate_http_url_syntax(url_str) {
                valid.to_string()
            } else {
                continue;
            };

            let duration_seconds = entry
                .get("duration")
                .and_then(|v| v.as_f64().or_else(|| v.as_u64().map(|u| u as f64)));

            let item_thumb = if let Some(t) = entry.get("thumbnail").and_then(|v| v.as_str()) {
                Some(t.to_string())
            } else if let Some(thumbs) = entry.get("thumbnails").and_then(|v| v.as_array()) {
                thumbs
                    .last()
                    .and_then(|t| t.get("url").and_then(|u| u.as_str()))
                    .map(|s| s.to_string())
            } else {
                None
            };

            let item_channel = entry
                .get("channel")
                .or_else(|| entry.get("uploader"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());

            let is_unavailable = item_title.contains("[Private video]")
                || item_title.contains("[Deleted video]")
                || item_title.contains("[Unavailable]")
                || entry.get("availability").and_then(|v| v.as_str()) == Some("private")
                || item_id.is_empty();

            items.push(PlaylistItem {
                id: item_id,
                title: item_title,
                url: item_url,
                duration_seconds,
                thumbnail_url: item_thumb,
                channel: item_channel,
                index: i + 1,
                is_available: Some(!is_unavailable),
            });
        }
    } else {
        // Single video fallback treated as 1-item playlist
        let item_id = json_val
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string();

        let item_url = json_val
            .get("webpage_url")
            .and_then(|v| v.as_str())
            .unwrap_or(url_str)
            .to_string();

        let duration_seconds = json_val
            .get("duration")
            .and_then(|v| v.as_f64().or_else(|| v.as_u64().map(|u| u as f64)));

        items.push(PlaylistItem {
            id: item_id,
            title: title.clone(),
            url: item_url,
            duration_seconds,
            thumbnail_url: thumbnail_url.clone(),
            channel: channel.clone(),
            index: 1,
            is_available: Some(true),
        });
    }

    let item_count = items.len();

    Ok(PlaylistMetadata {
        id,
        title,
        webpage_url,
        thumbnail_url,
        extractor,
        channel,
        item_count,
        items,
    })
}

/// Normalizes media URLs for external extractors (e.g. converting Facebook `/reels/<id>` to `/reel/<id>`,
/// preserving query params on watch URLs, and rejecting generic homepage/feed URLs missing an item ID).
pub fn normalize_platform_media_url(raw_url: &str) -> Result<String> {
    let parsed = url::Url::parse(raw_url).map_err(|e| EngineError::InvalidUrl(e.to_string()))?;
    let host = parsed.host_str().unwrap_or("").to_lowercase();

    if host.contains("facebook.com") || host.contains("fb.watch") {
        let path = parsed.path();

        // 1. Check for watch URL with query param ?v=<id>
        if let Some((_, v_val)) = parsed.query_pairs().find(|(k, _)| k == "v") {
            if !v_val.is_empty() {
                return Ok(format!("https://www.facebook.com/watch/?v={}", v_val));
            }
        }

        // 2. Reject generic Facebook home or feed URLs without a specific video or reel ID
        if path == "/"
            || path.is_empty()
            || path == "/reel"
            || path == "/reel/"
            || path == "/reels"
            || path == "/reels/"
            || path == "/watch"
            || path == "/watch/"
        {
            return Err(EngineError::InvalidUrl(
                "Facebook feed or homepage does not contain a specific Reel ID. Please provide a direct Reel or Video URL (e.g. facebook.com/reel/<id>).".to_string(),
            ));
        }

        // 3. Match /reel/<id> or /reels/<id> (plural reels -> canonical reel)
        // e.g. /reel/10153231379946729 or /reels/10153231379946729
        let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
        for (idx, seg) in segments.iter().enumerate() {
            if (*seg == "reel" || *seg == "reels") && idx + 1 < segments.len() {
                let id = segments[idx + 1];
                if id != "audio" && !id.is_empty() {
                    return Ok(format!("https://www.facebook.com/reel/{}", id));
                }
            }
            if *seg == "r" && idx > 0 && segments[idx - 1] == "share" && idx + 1 < segments.len() {
                let id = segments[idx + 1];
                if !id.is_empty() {
                    return Ok(format!("https://www.facebook.com/reel/{}", id));
                }
            }
            if *seg == "v" && idx > 0 && segments[idx - 1] == "share" && idx + 1 < segments.len() {
                let id = segments[idx + 1];
                if !id.is_empty() {
                    return Ok(format!("https://www.facebook.com/watch/?v={}", id));
                }
            }
            if (*seg == "videos" || *seg == "watch" || *seg == "p") && idx + 1 < segments.len() {
                let id = segments[idx + 1];
                if !id.is_empty() {
                    return Ok(format!("https://www.facebook.com/watch/?v={}", id));
                }
            }
        }

        // Handle fb.watch/<id>
        if host.contains("fb.watch") && !segments.is_empty() {
            let id = segments[0];
            if !id.is_empty() {
                return Ok(format!("https://fb.watch/{}", id));
            }
        }
    } else if host.contains("instagram.com") {
        let path = parsed.path();
        let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
        for (idx, seg) in segments.iter().enumerate() {
            if *seg == "reels" && idx + 1 < segments.len() {
                let id = segments[idx + 1];
                if !id.is_empty() {
                    return Ok(format!("https://www.instagram.com/reel/{}/", id));
                }
            }
        }
    } else if host.contains("vimeo.com") && !host.contains("player.vimeo.com") {
        let path = parsed.path().trim_matches('/');
        if let Some(last_seg) = path.split('/').next_back() {
            if !last_seg.is_empty() && last_seg.chars().all(|c| c.is_ascii_digit()) {
                return Ok(format!("https://player.vimeo.com/video/{}", last_seg));
            }
        }
    }

    Ok(raw_url.to_string())
}

fn host_matches_domain(host: &str, domain: &str) -> bool {
    host == domain || host.ends_with(&format!(".{}", domain))
}

/// Identifies whether a URL belongs to a dedicated video platform extractor vs an arbitrary webpage.
pub fn is_known_platform_domain(url_str: &str) -> bool {
    const KNOWN_DOMAINS: &[&str] = &[
        "youtube.com",
        "youtu.be",
        "youtube-nocookie.com",
        "facebook.com",
        "fb.watch",
        "instagram.com",
        "tiktok.com",
        "twitter.com",
        "x.com",
        "reddit.com",
        "vimeo.com",
        "dailymotion.com",
        "twitch.tv",
        "soundcloud.com",
        "bilibili.com",
        "rumble.com",
        "streamable.com",
    ];

    if let Ok(parsed) = url::Url::parse(url_str.trim()) {
        if let Some(host) = parsed.host_str() {
            let h = host.to_lowercase();
            let h = h.trim_end_matches('.');
            return KNOWN_DOMAINS.iter().any(|d| host_matches_domain(h, d));
        }
    }
    false
}
