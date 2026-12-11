use std::path::PathBuf;

use chrono::Utc;
use tdm_core::v2::{
    inspect_dash_manifest, inspect_hls_manifest, parse_ffmpeg_table_names, AudioCodecFamily,
    AudioExtractionProfile, BestAudioPolicy, CollisionPolicy, DiscoveryCapabilities,
    DiscoveryMetadata, DiscoveryResult, DiscoveryStatus, ExternalToolRequirement, FormatSourceKind,
    InputAmbiguity, LiveStatus, MediaResourceKind, NormalizedFormatCatalog, OutputContainer,
    OutputContainerDecisionEngine, PairCompatibilityStatus, ProcessingDecisionKind, RawFormatInput,
    RecommendedInputAction, ResourceSize, ResumeCapability, SourceIdentity, StreamPairingEngine,
    ToolCapabilitiesSnapshot, UrlSecurityPolicy,
};

fn source_for(id: &str) -> SourceIdentity {
    SourceIdentity {
        source_url: format!("https://example.com/watch?v={}", id),
        canonical_url: format!("https://example.com/watch?v={}", id),
        platform: Some("example".to_string()),
        external_id: Some(id.to_string()),
    }
}

fn make_video(id: &str, vcodec: &str, container: &str, size: ResourceSize) -> RawFormatInput {
    RawFormatInput {
        format_id: id.to_string(),
        source_kind: FormatSourceKind::YtDlp,
        extractor: "youtube".to_string(),
        has_video: true,
        has_audio: false,
        width: Some(1920),
        height: Some(1080),
        fps: Some(30.0),
        vcodec: Some(vcodec.to_string()),
        acodec: None,
        pixel_format: None,
        dynamic_range: None,
        video_bitrate_kbps: Some(3200.0),
        audio_bitrate_kbps: None,
        total_bitrate_kbps: Some(3200.0),
        sample_rate_hz: None,
        channels: None,
        channel_layout: None,
        language: None,
        is_descriptive_commentary: false,
        is_default_audio: false,
        container: container.to_string(),
        protocol: "https".to_string(),
        size,
        audio_group_id: None,
        available: true,
        unavailable_reason: None,
        drm_protected: false,
        auth_required: false,
        expired: false,
        resume_capability: Some(ResumeCapability::SegmentCheckpoint),
        tool_dependencies: vec![
            ExternalToolRequirement::YtDlp,
            ExternalToolRequirement::Ffmpeg,
        ],
        format_note: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn make_audio(
    id: &str,
    acodec: &str,
    container: &str,
    bitrate: f64,
    lang: Option<&str>,
    is_default: bool,
    is_commentary: bool,
    size: ResourceSize,
) -> RawFormatInput {
    RawFormatInput {
        format_id: id.to_string(),
        source_kind: FormatSourceKind::YtDlp,
        extractor: "youtube".to_string(),
        has_video: false,
        has_audio: true,
        width: None,
        height: None,
        fps: None,
        vcodec: None,
        acodec: Some(acodec.to_string()),
        pixel_format: None,
        dynamic_range: None,
        video_bitrate_kbps: None,
        audio_bitrate_kbps: Some(bitrate),
        total_bitrate_kbps: Some(bitrate),
        sample_rate_hz: Some(48000),
        channels: Some(2),
        channel_layout: Some("stereo".to_string()),
        language: lang.map(ToString::to_string),
        is_descriptive_commentary: is_commentary,
        is_default_audio: is_default,
        container: container.to_string(),
        protocol: "https".to_string(),
        size,
        audio_group_id: None,
        available: true,
        unavailable_reason: None,
        drm_protected: false,
        auth_required: false,
        expired: false,
        resume_capability: Some(ResumeCapability::SegmentCheckpoint),
        tool_dependencies: vec![ExternalToolRequirement::YtDlp],
        format_note: None,
    }
}

fn build_cat(
    id: &str,
    inputs: &[RawFormatInput],
    tools: &ToolCapabilitiesSnapshot,
) -> NormalizedFormatCatalog {
    NormalizedFormatCatalog::build(
        format!("example:{}", id),
        source_for(id),
        MediaResourceKind::SingleVideo,
        LiveStatus::Vod,
        Some("Sample Title".to_string()),
        Some(180.0),
        Utc::now(),
        Some("2026.08.31".to_string()),
        false,
        Vec::new(),
        inputs,
        tools,
    )
    .unwrap()
}

// ============================================================================
// 13.4 STREAM PAIRING (PAIR-01 .. PAIR-12)
// ============================================================================

#[test]
fn pair_01_to_pair_07_progressive_separate_multiaudio_incompatible_crossresource_missing_videoonly()
{
    let tools = ToolCapabilitiesSnapshot::verified_bundled_defaults();

    // PAIR-01: Progressive audio/video
    let mut prog = make_video("18", "avc1.42001E", "mp4", ResourceSize::Exact(14_000_000));
    prog.has_audio = true;
    prog.acodec = Some("mp4a.40.2".to_string());
    prog.tool_dependencies = vec![ExternalToolRequirement::YtDlp];

    let cat_prog = build_cat("vidA", &[prog], &tools);
    let pair1 = StreamPairingEngine::pair_for_video(
        &cat_prog,
        &cat_prog.formats[0],
        &BestAudioPolicy::default(),
        Some(&OutputContainer::Mp4),
        false,
        false,
        &tools,
    )
    .unwrap();
    assert!(pair1.is_progressive_source);
    assert!(!pair1.requires_mux);
    assert_eq!(
        pair1.processing_decision,
        ProcessingDecisionKind::DirectCopy
    );
    assert_eq!(pair1.combined_size, ResourceSize::Exact(14_000_000));

    // PAIR-02 & PAIR-03: Separate video + multiple audio streams (avoids commentary!)
    let cat_sep = build_cat(
        "vidB",
        &[
            make_video("137", "avc1.640028", "mp4", ResourceSize::Exact(50_000_000)),
            make_video("248", "vp9", "webm", ResourceSize::Exact(42_000_000)),
            make_audio(
                "140_desc",
                "mp4a.40.2",
                "m4a",
                256.0,
                Some("en"),
                false,
                true,
                ResourceSize::Exact(5_000_000),
            ),
            make_audio(
                "140_en",
                "mp4a.40.2",
                "m4a",
                128.0,
                Some("en"),
                true,
                false,
                ResourceSize::Exact(3_000_000),
            ),
            make_audio(
                "251_en",
                "opus",
                "webm",
                160.0,
                Some("en"),
                false,
                false,
                ResourceSize::Exact(3_800_000),
            ),
        ],
        &tools,
    );
    let v137 = cat_sep.find_by_source_id("137").unwrap();
    let pair2 = StreamPairingEngine::pair_for_video(
        &cat_sep,
        v137,
        &BestAudioPolicy::default(),
        Some(&OutputContainer::Mp4),
        false,
        false,
        &tools,
    )
    .unwrap();
    assert_eq!(pair2.video_format_id, "137");
    assert_eq!(pair2.audio_format_id.as_deref(), Some("140_en")); // Normal track chosen over commentary & compatible with MP4!
    assert!(pair2.requires_mux);
    assert_eq!(pair2.combined_size, ResourceSize::Estimated(53_000_000)); // NEVER Exact when muxing!

    // PAIR-04: Incompatible codecs rejected without transcode (VP9 + AAC into WebM)
    let err_incompat = StreamPairingEngine::pair_explicit_ids(
        &cat_sep,
        "248",
        Some("140_en"),
        Some(&OutputContainer::Webm),
        false,
        &tools,
    );
    assert!(err_incompat.is_err());

    // PAIR-05: Unrelated resource identities rejected (`SEC3-05`)
    let cat_other = build_cat(
        "vidOTHER",
        &[make_audio(
            "140_other",
            "mp4a.40.2",
            "m4a",
            128.0,
            Some("en"),
            true,
            false,
            ResourceSize::Exact(3_000_000),
        )],
        &tools,
    );
    let cross_err = StreamPairingEngine::pair_explicit_entries(
        v137,
        Some(&cat_other.formats[0]),
        Some(&OutputContainer::Mp4),
        false,
        &tools,
    );
    assert!(cross_err.is_err());

    // PAIR-06: Missing selected audio stream rejected
    let missing_err = StreamPairingEngine::pair_explicit_ids(
        &cat_sep,
        "137",
        Some("999_does_not_exist"),
        Some(&OutputContainer::Mp4),
        false,
        &tools,
    );
    assert!(missing_err.is_err());

    // PAIR-07: Explicit video-only allowed; silent audio drop forbidden when video_only=false
    let cat_vo_only = build_cat(
        "vidVO",
        &[make_video(
            "137",
            "avc1",
            "mp4",
            ResourceSize::Exact(50_000_000),
        )],
        &tools,
    );
    let silent_drop_err = StreamPairingEngine::pair_for_video(
        &cat_vo_only,
        &cat_vo_only.formats[0],
        &BestAudioPolicy::default(),
        Some(&OutputContainer::Mp4),
        false,
        false,
        &tools,
    );
    assert!(silent_drop_err.is_err());

    let explicit_vo = StreamPairingEngine::pair_for_video(
        &cat_vo_only,
        &cat_vo_only.formats[0],
        &BestAudioPolicy::default(),
        Some(&OutputContainer::Mp4),
        true,
        false,
        &tools,
    )
    .unwrap();
    assert_eq!(
        explicit_vo.compatibility_status,
        PairCompatibilityStatus::VideoOnlyExplicit
    );
    assert!(explicit_vo.audio_format_id.is_none());
}

#[test]
fn pair_08_hls_rendition_group_matching_and_mismatch_rejected() {
    let tools = ToolCapabilitiesSnapshot::verified_bundled_defaults();
    let m3u8 = r#"#EXTM3U
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="audio-high",LANGUAGE="en",NAME="English",DEFAULT=YES,URI="https://cdn.example.com/audio_en.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="audio-alt",LANGUAGE="fr",NAME="French",DEFAULT=NO,URI="https://cdn.example.com/audio_fr.m3u8"
#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080,CODECS="avc1.640028",AUDIO="audio-high"
https://cdn.example.com/v1080.m3u8
"#;
    let insp = inspect_hls_manifest(
        m3u8,
        "https://cdn.example.com/master.m3u8",
        UrlSecurityPolicy::Production,
        0,
    )
    .unwrap();

    let disc = DiscoveryResult {
        request_id: "r1".to_string(),
        generation_id: 1,
        session_key: None,
        is_stale: false,
        status: DiscoveryStatus::Ready,
        source: SourceIdentity {
            source_url: "https://cdn.example.com/master.m3u8".to_string(),
            canonical_url: "https://cdn.example.com/master.m3u8".to_string(),
            platform: Some("hls".to_string()),
            external_id: Some("hls_demo".to_string()),
        },
        resource_kind: MediaResourceKind::HlsStream,
        recommended_action: RecommendedInputAction::DownloadDirectly,
        ambiguity: InputAmbiguity::None,
        metadata: Some(DiscoveryMetadata {
            title: Some("HLS Demo".to_string()),
            media_id: Some("hls_demo".to_string()),
            source_url: "https://cdn.example.com/master.m3u8".to_string(),
            canonical_url: "https://cdn.example.com/master.m3u8".to_string(),
            source_platform: Some("hls".to_string()),
            extractor_identity: Some("hls_manifest_v2".to_string()),
            creator_uploader: None,
            channel: None,
            thumbnail_url: None,
            duration_secs: None,
            resource_kind: MediaResourceKind::HlsStream,
            live_status: LiveStatus::Vod,
            live_recording_available: Some(true),
            playlist_context: None,
            playlist_item_count: None,
            formats: insp.formats.clone(),
            subtitles: insp.subtitles,
            audio_languages: vec!["en".to_string(), "fr".to_string()],
            estimated_size: ResourceSize::Unknown,
            extracted_at: Utc::now(),
            extractor_version: Some("hls_parser_v2".to_string()),
            direct_probe: None,
        }),
        formats: insp.formats,
        playlist_context: None,
        live_status: LiveStatus::Vod,
        cache_status: tdm_core::v2::DiscoveryCacheStatus::Bypassed,
        capabilities: DiscoveryCapabilities {
            resume_capability: ResumeCapability::SegmentCheckpoint,
            supports_format_selection: true,
            requires_external_tools: vec![ExternalToolRequirement::Ffmpeg],
            can_download_directly: true,
            can_download_current_video_only: false,
            requires_user_disambiguation: false,
            drm_protected: false,
        },
        error: None,
        stages_completed: Vec::new(),
        elapsed_ms: 1,
    };

    let cat = NormalizedFormatCatalog::from_discovery_result(&disc, &tools).unwrap();
    let v = cat.video_entries().next().unwrap();
    // Auto pairing MUST select matching group `audio-high` (en), NEVER mismatched `audio-alt` (fr)!
    let pair = StreamPairingEngine::pair_for_video(
        &cat,
        v,
        &BestAudioPolicy::default(),
        Some(&OutputContainer::Mp4),
        false,
        false,
        &tools,
    )
    .unwrap();
    assert_eq!(pair.audio_language.as_deref(), Some("en"));
    assert!(pair.video_format_id.starts_with("hls_1920x1080_"));

    // Explicit pairing against mismatched HLS rendition group MUST fail!
    let mismatched_audio = cat
        .audio_only_entries()
        .find(|a| a.audio_group_id.as_deref() == Some("audio-alt"))
        .unwrap();
    let mismatch_res = StreamPairingEngine::pair_explicit_entries(
        v,
        Some(mismatched_audio),
        Some(&OutputContainer::Mp4),
        false,
        &tools,
    );
    assert!(mismatch_res.is_err());
}

#[test]
fn pair_09_to_pair_12_dash_determinism_drm_and_unsupported_combo() {
    let tools = ToolCapabilitiesSnapshot::verified_bundled_defaults();
    let mpd = r#"<?xml version="1.0" encoding="UTF-8"?>
<MPD type="static" mediaPresentationDuration="PT120S">
  <Period>
    <AdaptationSet id="vset" contentType="video" mimeType="video/mp4">
      <Representation id="v1080" width="1920" height="1080" bandwidth="4500000" codecs="avc1.640028">
        <SegmentBase><Initialization sourceURL="init-v.m4s"/></SegmentBase>
      </Representation>
    </AdaptationSet>
    <AdaptationSet id="aset_en" contentType="audio" mimeType="audio/mp4" lang="en">
      <Representation id="a128_en" bandwidth="128000" codecs="mp4a.40.2">
        <SegmentBase><Initialization sourceURL="init-a-en.m4s"/></SegmentBase>
      </Representation>
    </AdaptationSet>
    <AdaptationSet id="aset_es" contentType="audio" mimeType="audio/mp4" lang="es">
      <Representation id="a128_es" bandwidth="128000" codecs="mp4a.40.2">
        <SegmentBase><Initialization sourceURL="init-a-es.m4s"/></SegmentBase>
      </Representation>
    </AdaptationSet>
  </Period>
</MPD>"#;

    let dash = inspect_dash_manifest(
        mpd,
        "https://cdn.example.com/stream.mpd",
        UrlSecurityPolicy::Production,
    )
    .unwrap();
    let raw_dash: Vec<RawFormatInput> = dash
        .formats
        .iter()
        .map(|f| RawFormatInput {
            format_id: f.format_id.clone(),
            source_kind: FormatSourceKind::DashRepresentation,
            extractor: "dash_manifest_v2".to_string(),
            has_video: f.has_video,
            has_audio: f.has_audio,
            width: f.width,
            height: f.height,
            fps: f.fps,
            vcodec: f.vcodec.clone(),
            acodec: f.acodec.clone(),
            pixel_format: None,
            dynamic_range: None,
            video_bitrate_kbps: f.bitrate_kbps,
            audio_bitrate_kbps: f.bitrate_kbps,
            total_bitrate_kbps: f.bitrate_kbps,
            sample_rate_hz: None,
            channels: None,
            channel_layout: None,
            language: f.audio_language.clone(),
            is_descriptive_commentary: false,
            is_default_audio: false,
            container: f.container.clone(),
            protocol: f.protocol.clone(),
            size: f.size,
            audio_group_id: f.audio_group_id.clone(),
            available: f.available,
            unavailable_reason: f.unavailable_reason.clone(),
            drm_protected: false,
            auth_required: false,
            expired: false,
            resume_capability: Some(ResumeCapability::SegmentCheckpoint),
            tool_dependencies: vec![ExternalToolRequirement::Ffmpeg],
            format_note: f.format_note.clone(),
        })
        .collect();

    // PAIR-09 & PAIR-10: DASH pairing & deterministic order-independence
    let mut rev_dash = raw_dash.clone();
    rev_dash.reverse();
    let cat1 = build_cat("dash1", &raw_dash, &tools);
    let cat2 = build_cat("dash1", &rev_dash, &tools);

    let ap = BestAudioPolicy {
        preferred_language: Some("es".to_string()),
        ..Default::default()
    };
    let p1 = StreamPairingEngine::pair_for_video(
        &cat1,
        cat1.video_entries().next().unwrap(),
        &ap,
        Some(&OutputContainer::Mp4),
        false,
        false,
        &tools,
    )
    .unwrap();
    let p2 = StreamPairingEngine::pair_for_video(
        &cat2,
        cat2.video_entries().next().unwrap(),
        &ap,
        Some(&OutputContainer::Mp4),
        false,
        false,
        &tools,
    )
    .unwrap();
    assert_eq!(p1.video_format_id, "dash_rep_v1080");
    assert_eq!(p1.audio_format_id.as_deref(), Some("dash_rep_a128_es"));
    assert_eq!(p1, p2);

    // PAIR-11: DRM rejection
    let mut drm_v = make_video("drm_v", "avc1", "mp4", ResourceSize::Unknown);
    drm_v.drm_protected = true;
    let drm_cat = build_cat("drm1", &[drm_v], &tools);
    assert!(StreamPairingEngine::pair_explicit_entries(
        &drm_cat.formats[0],
        None,
        Some(&OutputContainer::Mp4),
        true,
        &tools,
    )
    .is_err());

    // PAIR-12: Unsupported combination (HLS video + DASH audio rejected)
    let mut hls_v = make_video("hls_v1", "avc1", "mp4", ResourceSize::Unknown);
    hls_v.source_kind = FormatSourceKind::HlsVariant;
    let mut dash_a = make_audio(
        "dash_a1",
        "mp4a.40.2",
        "m4a",
        128.0,
        Some("en"),
        true,
        false,
        ResourceSize::Unknown,
    );
    dash_a.source_kind = FormatSourceKind::DashRepresentation;
    let mixed_cat = build_cat("mixproto", &[hls_v, dash_a], &tools);
    let hv = mixed_cat.find_by_source_id("hls_v1").unwrap();
    let da = mixed_cat.find_by_source_id("dash_a1").unwrap();
    assert!(StreamPairingEngine::pair_explicit_entries(
        hv,
        Some(da),
        Some(&OutputContainer::Mp4),
        true,
        &tools
    )
    .is_err());
}

// ============================================================================
// 13.5 OUTPUT CONTAINERS (OUT-01 .. OUT-12)
// ============================================================================

#[test]
fn out_01_to_out_07_container_compatibility_remux_transcode_and_no_unnecessary_transcode() {
    let tools = ToolCapabilitiesSnapshot::verified_bundled_defaults();
    let cat = build_cat(
        "outvid",
        &[
            make_video(
                "h264_mp4",
                "avc1.640028",
                "mp4",
                ResourceSize::Exact(40_000_000),
            ),
            make_video(
                "h264_ts",
                "avc1.640028",
                "ts",
                ResourceSize::Exact(40_000_000),
            ),
            make_video("vp9_webm", "vp9", "webm", ResourceSize::Exact(35_000_000)),
            make_audio(
                "aac_m4a",
                "mp4a.40.2",
                "m4a",
                128.0,
                Some("en"),
                true,
                false,
                ResourceSize::Exact(3_000_000),
            ),
            make_audio(
                "opus_webm",
                "opus",
                "webm",
                160.0,
                Some("en"),
                true,
                false,
                ResourceSize::Exact(3_800_000),
            ),
        ],
        &tools,
    );

    let h264 = cat.find_by_source_id("h264_mp4").unwrap();
    let h264_ts = cat.find_by_source_id("h264_ts").unwrap();
    let vp9 = cat.find_by_source_id("vp9_webm").unwrap();
    let aac = cat.find_by_source_id("aac_m4a").unwrap();
    let opus = cat.find_by_source_id("opus_webm").unwrap();

    // OUT-01: MP4 stream copy mux
    let d1 = OutputContainerDecisionEngine::evaluate_video_output(
        h264,
        Some(aac),
        &OutputContainer::Mp4,
        true,
        &tools,
    )
    .unwrap();
    assert_eq!(d1.decision, ProcessingDecisionKind::MuxStreamCopy);
    assert!(!d1.requires_transcode); // OUT-07: no unnecessary transcode even when allow_transcode=true!
    assert!(d1
        .processing_plan
        .ffmpeg_arg_template
        .contains(&"+faststart".to_string()));

    // OUT-02: MKV stream copy mux for VP9+AAC and H264+Opus
    let d2 = OutputContainerDecisionEngine::evaluate_video_output(
        vp9,
        Some(aac),
        &OutputContainer::Mkv,
        false,
        &tools,
    )
    .unwrap();
    assert_eq!(d2.decision, ProcessingDecisionKind::MuxStreamCopy);
    assert_eq!(
        d2.processing_plan.required_muxer.as_deref(),
        Some("matroska")
    );

    // OUT-03: WebM stream copy mux for VP9+Opus
    let d3 = OutputContainerDecisionEngine::evaluate_video_output(
        vp9,
        Some(opus),
        &OutputContainer::Webm,
        false,
        &tools,
    )
    .unwrap();
    assert_eq!(d3.decision, ProcessingDecisionKind::MuxStreamCopy);
    assert_eq!(d3.processing_plan.required_muxer.as_deref(), Some("webm"));

    // OUT-04: Container mismatch (H.264 + AAC -> WebM without transcode -> Unsupported, never silently switches container!)
    let d4 = OutputContainerDecisionEngine::evaluate_video_output(
        h264,
        Some(aac),
        &OutputContainer::Webm,
        false,
        &tools,
    )
    .unwrap();
    assert_eq!(d4.decision, ProcessingDecisionKind::Unsupported);
    assert_eq!(d4.final_container, OutputContainer::Webm);

    // OUT-05: Remux required (H.264 in .ts -> .mp4 stream copy remux)
    let d5 = OutputContainerDecisionEngine::evaluate_video_output(
        h264_ts,
        None,
        &OutputContainer::Mp4,
        false,
        &tools,
    )
    .unwrap();
    assert_eq!(d5.decision, ProcessingDecisionKind::RemuxStreamCopy);
    assert!(!d5.requires_transcode);

    // OUT-06: Transcode required (H.264 + AAC -> WebM with allow_transcode=true)
    let d6 = OutputContainerDecisionEngine::evaluate_video_output(
        h264,
        Some(aac),
        &OutputContainer::Webm,
        true,
        &tools,
    )
    .unwrap();
    assert_eq!(d6.decision, ProcessingDecisionKind::TranscodeRequired);
    assert!(d6.requires_transcode);
    assert_eq!(
        d6.processing_plan.required_video_encoder.as_deref(),
        Some("libvpx-vp9")
    );
    assert_eq!(
        d6.processing_plan.required_audio_encoder.as_deref(),
        Some("libopus")
    );
    assert_eq!(d6.expected_size, ResourceSize::Unknown);
}

#[test]
fn out_08_to_out_12_filenames_collision_missing_ffmpeg_and_capability_validation() {
    // OUT-08: Correct output extension strips mismatched .mp4
    let f_mp3 = OutputContainerDecisionEngine::build_safe_output_filename(
        Some("Favorite Track.mp4"),
        None,
        &OutputContainer::Mp3,
    )
    .unwrap();
    assert_eq!(f_mp3, "Favorite Track.mp3");

    // OUT-09: Invalid filenames rejected cleanly
    for bad in [
        "../escape.mp4",
        "CON.mp4",
        "evil:stream.mp4",
        "bad\u{202E}gpj.mp4",
        "trailing.",
    ] {
        assert!(
            OutputContainerDecisionEngine::build_safe_output_filename(
                Some(bad),
                None,
                &OutputContainer::Mp4
            )
            .is_err(),
            "expected '{}' to be rejected",
            bad
        );
    }

    // OUT-10: Collision policies
    let root = PathBuf::from(r"F:\TORI\nonexistent_virtual_test_dir");
    let existing = vec!["clip.mp4".to_string(), "clip (1).mp4".to_string()];
    let (renamed, _, ov1) = OutputContainerDecisionEngine::resolve_output_path_with_collision(
        &root,
        "clip.mp4",
        CollisionPolicy::AutoRename,
        &existing,
    )
    .unwrap();
    assert_eq!(renamed, "clip (2).mp4");
    assert!(!ov1);

    let (same, _, ov2) = OutputContainerDecisionEngine::resolve_output_path_with_collision(
        &root,
        "clip.mp4",
        CollisionPolicy::Overwrite,
        &existing,
    )
    .unwrap();
    assert_eq!(same, "clip.mp4");
    assert!(ov2);

    assert!(
        OutputContainerDecisionEngine::resolve_output_path_with_collision(
            &root,
            "clip.mp4",
            CollisionPolicy::Fail,
            &existing,
        )
        .is_err()
    );

    // OUT-11: Missing FFmpeg rejects mux cleanly while direct copy stays available
    let no_ff = ToolCapabilitiesSnapshot::without_ffmpeg();
    let cat_no_ff = build_cat(
        "noff",
        &[
            make_video("137", "avc1", "mp4", ResourceSize::Exact(30_000_000)),
            make_audio(
                "140",
                "mp4a.40.2",
                "m4a",
                128.0,
                Some("en"),
                true,
                false,
                ResourceSize::Exact(3_000_000),
            ),
        ],
        &no_ff,
    );
    let d_noff = OutputContainerDecisionEngine::evaluate_video_output(
        cat_no_ff.find_by_source_id("137").unwrap(),
        Some(cat_no_ff.find_by_source_id("140").unwrap()),
        &OutputContainer::Mp4,
        true,
        &no_ff,
    )
    .unwrap();
    assert_eq!(d_noff.decision, ProcessingDecisionKind::Unsupported);
    assert!(!d_noff.processing_plan.executable_with_current_tools);

    // OUT-12: Missing specific muxer / encoder rejected + FFmpeg output parser verified
    let mut partial_tools = ToolCapabilitiesSnapshot::verified_bundled_defaults();
    partial_tools.muxers.remove("webm");
    let cat_ok = build_cat(
        "partial",
        &[
            make_video("248", "vp9", "webm", ResourceSize::Exact(20_000_000)),
            make_audio(
                "251",
                "opus",
                "webm",
                160.0,
                Some("en"),
                true,
                false,
                ResourceSize::Exact(3_000_000),
            ),
        ],
        &partial_tools,
    );
    let d_nomux = OutputContainerDecisionEngine::evaluate_video_output(
        cat_ok.find_by_source_id("248").unwrap(),
        Some(cat_ok.find_by_source_id("251").unwrap()),
        &OutputContainer::Webm,
        true,
        &partial_tools,
    )
    .unwrap();
    assert_eq!(d_nomux.decision, ProcessingDecisionKind::Unsupported);

    let parsed = parse_ffmpeg_table_names(
        "File formats:\n D. = Demuxing\n .E = Muxing\n --\n  E mp4             MP4\n  E matroska        Matroska\n  E ipod            iPod H.264 MP4\n",
    );
    assert!(parsed.contains("mp4"));
    assert!(parsed.contains("matroska"));
    assert!(parsed.contains("ipod"));
}

// ============================================================================
// 13.6 AUDIO EXTRACTION PROFILES (EXT-01 .. EXT-10)
// ============================================================================

#[test]
fn ext_01_to_ext_10_all_audio_extraction_profiles_honesty_and_extensions() {
    let tools = ToolCapabilitiesSnapshot::verified_bundled_defaults();
    let mut prog_mp4 = make_video("18", "avc1", "mp4", ResourceSize::Exact(20_000_000));
    prog_mp4.has_audio = true;
    prog_mp4.acodec = Some("mp4a.40.2".to_string());
    prog_mp4.audio_bitrate_kbps = Some(128.0);
    prog_mp4.tool_dependencies = vec![ExternalToolRequirement::YtDlp];

    let cat = build_cat(
        "audext",
        &[
            prog_mp4,
            make_audio(
                "140_aac",
                "mp4a.40.2",
                "m4a",
                128.0,
                Some("en"),
                true,
                false,
                ResourceSize::Exact(3_200_000),
            ),
            make_audio(
                "251_opus",
                "opus",
                "webm",
                160.0,
                Some("en"),
                false,
                false,
                ResourceSize::Exact(4_000_000),
            ),
            make_audio(
                "raw_opus",
                "opus",
                "opus",
                160.0,
                Some("en"),
                false,
                false,
                ResourceSize::Exact(4_000_000),
            ),
            make_audio(
                "src_flac",
                "flac",
                "flac",
                900.0,
                Some("en"),
                false,
                false,
                ResourceSize::Exact(25_000_000),
            ),
            make_audio(
                "src_unk",
                "unknown_x",
                "mkv",
                128.0,
                None,
                false,
                false,
                ResourceSize::Unknown,
            ),
        ],
        &tools,
    );

    let aac = cat.find_by_source_id("140_aac").unwrap();
    let opus_webm = cat.find_by_source_id("251_opus").unwrap();
    let opus_native = cat.find_by_source_id("raw_opus").unwrap();
    let flac = cat.find_by_source_id("src_flac").unwrap();
    let prog = cat.find_by_source_id("18").unwrap();
    let unk = cat.find_by_source_id("src_unk").unwrap();

    // EXT-01: Original audio copy (DirectCopy for native .opus; ExtractAudio `-vn -c:a copy` for progressive .mp4)
    let orig_direct = OutputContainerDecisionEngine::evaluate_audio_extraction(
        opus_native,
        &AudioExtractionProfile::OriginalAudio,
        Some(180.0),
        false,
        &tools,
    )
    .unwrap();
    assert_eq!(orig_direct.decision, ProcessingDecisionKind::DirectCopy);
    assert_eq!(orig_direct.output_extension, "opus");

    let orig_extract = OutputContainerDecisionEngine::evaluate_audio_extraction(
        prog,
        &AudioExtractionProfile::OriginalAudio,
        Some(180.0),
        false,
        &tools,
    )
    .unwrap();
    assert_eq!(orig_extract.decision, ProcessingDecisionKind::ExtractAudio);
    assert_eq!(orig_extract.output_extension, "m4a");
    assert!(orig_extract
        .processing_plan
        .ffmpeg_arg_template
        .contains(&"copy".to_string()));

    // EXT-02: AAC -> M4A stream copy; Opus -> M4A MUST NOT stream copy!
    let aac_m4a = OutputContainerDecisionEngine::evaluate_audio_extraction(
        aac,
        &AudioExtractionProfile::M4a {
            target_bitrate_kbps: None,
        },
        Some(180.0),
        false,
        &tools,
    )
    .unwrap();
    assert_eq!(aac_m4a.decision, ProcessingDecisionKind::DirectCopy);
    assert_eq!(aac_m4a.output_extension, "m4a");

    let opus_m4a_no_tx = OutputContainerDecisionEngine::evaluate_audio_extraction(
        opus_webm,
        &AudioExtractionProfile::M4a {
            target_bitrate_kbps: Some(192),
        },
        Some(180.0),
        false,
        &tools,
    )
    .unwrap();
    assert_eq!(opus_m4a_no_tx.decision, ProcessingDecisionKind::Unsupported);

    let opus_m4a_tx = OutputContainerDecisionEngine::evaluate_audio_extraction(
        opus_webm,
        &AudioExtractionProfile::M4a {
            target_bitrate_kbps: Some(192),
        },
        Some(180.0),
        true,
        &tools,
    )
    .unwrap();
    assert_eq!(
        opus_m4a_tx.decision,
        ProcessingDecisionKind::TranscodeRequired
    );
    assert_eq!(
        opus_m4a_tx
            .processing_plan
            .required_audio_encoder
            .as_deref(),
        Some("aac")
    );

    // EXT-03 & EXT-08 & EXT-09: MP3 conversion plan (real libmp3lame args, .mp3 ext, Estimated/Unknown size NEVER source Exact!)
    let mp3_plan = OutputContainerDecisionEngine::evaluate_audio_extraction(
        aac,
        &AudioExtractionProfile::Mp3 {
            target_bitrate_kbps: 320,
        },
        None, // Unknown duration => Unknown output size (NEVER falsely uses source 3.2MB Exact!)
        true,
        &tools,
    )
    .unwrap();
    assert_eq!(mp3_plan.decision, ProcessingDecisionKind::TranscodeRequired);
    assert_eq!(mp3_plan.output_extension, "mp3");
    assert_eq!(
        mp3_plan.processing_plan.required_audio_encoder.as_deref(),
        Some("libmp3lame")
    );
    assert!(mp3_plan
        .processing_plan
        .ffmpeg_arg_template
        .contains(&"libmp3lame".to_string()));
    assert!(mp3_plan
        .processing_plan
        .ffmpeg_arg_template
        .contains(&"320k".to_string()));
    assert_eq!(mp3_plan.estimated_output_size, ResourceSize::Unknown);

    // EXT-04: Opus output plan (WebM Opus remux stream copy vs AAC -> Opus transcode)
    let opus_remux = OutputContainerDecisionEngine::evaluate_audio_extraction(
        opus_webm,
        &AudioExtractionProfile::opus_default(),
        Some(180.0),
        false,
        &tools,
    )
    .unwrap();
    assert_eq!(opus_remux.decision, ProcessingDecisionKind::RemuxStreamCopy);
    assert_eq!(opus_remux.output_extension, "opus");

    let aac_to_opus = OutputContainerDecisionEngine::evaluate_audio_extraction(
        aac,
        &AudioExtractionProfile::opus_default(),
        Some(180.0),
        true,
        &tools,
    )
    .unwrap();
    assert_eq!(
        aac_to_opus.decision,
        ProcessingDecisionKind::TranscodeRequired
    );
    assert_eq!(
        aac_to_opus
            .processing_plan
            .required_audio_encoder
            .as_deref(),
        Some("libopus")
    );

    // EXT-05 & EXT-06: FLAC output plan + Lossy-to-FLAC honesty!
    let lossy_to_flac = OutputContainerDecisionEngine::evaluate_audio_extraction(
        opus_webm,
        &AudioExtractionProfile::Flac,
        Some(180.0),
        true,
        &tools,
    )
    .unwrap();
    assert_eq!(
        lossy_to_flac.decision,
        ProcessingDecisionKind::TranscodeRequired
    );
    assert_eq!(lossy_to_flac.output_extension, "flac");
    assert!(lossy_to_flac.source_was_lossy);
    assert!(!lossy_to_flac.claims_lossless_source_quality);
    assert!(lossy_to_flac
        .lossy_to_lossless_warning
        .as_deref()
        .unwrap_or("")
        .contains("does NOT restore"));
    assert_eq!(lossy_to_flac.estimated_output_size, ResourceSize::Unknown);

    let lossless_flac = OutputContainerDecisionEngine::evaluate_audio_extraction(
        flac,
        &AudioExtractionProfile::Flac,
        Some(180.0),
        false,
        &tools,
    )
    .unwrap();
    assert_eq!(lossless_flac.decision, ProcessingDecisionKind::DirectCopy);
    assert!(!lossless_flac.source_was_lossy);
    assert!(lossless_flac.claims_lossless_source_quality);
    assert!(lossless_flac.lossy_to_lossless_warning.is_none());

    // EXT-07: Unsupported conversion rejected
    let unk_plan = OutputContainerDecisionEngine::evaluate_audio_extraction(
        unk,
        &AudioExtractionProfile::mp3_default(),
        Some(180.0),
        true,
        &tools,
    )
    .unwrap();
    assert_eq!(unk_plan.decision, ProcessingDecisionKind::Unsupported);
    assert_eq!(
        unk_plan.source_codec,
        Some(AudioCodecFamily::Unknown("unknown_x".to_string()))
    );

    // EXT-10: Missing required encoder marks conversion Unsupported
    let mut no_lame = ToolCapabilitiesSnapshot::verified_bundled_defaults();
    no_lame.encoders.remove("libmp3lame");
    let no_lame_plan = OutputContainerDecisionEngine::evaluate_audio_extraction(
        aac,
        &AudioExtractionProfile::mp3_default(),
        Some(180.0),
        true,
        &no_lame,
    )
    .unwrap();
    assert_eq!(no_lame_plan.decision, ProcessingDecisionKind::Unsupported);
    assert!(!no_lame_plan.processing_plan.executable_with_current_tools);
}
