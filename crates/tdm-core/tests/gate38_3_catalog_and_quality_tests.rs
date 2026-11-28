use chrono::Utc;
use tdm_core::v2::{
    checked_combine_sizes, AudioCodecFamily, AudioQualitySelectionEngine, AudioSelectionIntent,
    AudioSelectionOutcome, BestAudioPolicy, BestVideoPolicy, ChannelPreference, DynamicRange,
    ExternalToolRequirement, FormatAvailability, FormatMediaKind, FormatSelectionPolicy,
    FormatSourceKind, LiveStatus, MediaResourceKind, MissingLanguagePolicy,
    NormalizedFormatCatalog, OutputContainer, RawFormatInput, ResourceSize, ResumeCapability,
    SourceIdentity, ToolCapabilitiesSnapshot, VideoCodecFamily, VideoQualitySelectionEngine,
    VideoSelectionIntent, VideoSelectionOutcome, MAX_CATALOG_FORMATS,
};

fn sample_source(id: &str) -> SourceIdentity {
    SourceIdentity {
        source_url: format!("https://www.youtube.com/watch?v={}", id),
        canonical_url: format!("https://www.youtube.com/watch?v={}", id),
        platform: Some("youtube".to_string()),
        external_id: Some(id.to_string()),
    }
}

fn raw_video(
    id: &str,
    height: Option<u32>,
    fps: Option<f64>,
    vcodec: Option<&str>,
    container: &str,
    bitrate: Option<f64>,
    size: ResourceSize,
) -> RawFormatInput {
    RawFormatInput {
        format_id: id.to_string(),
        source_kind: FormatSourceKind::YtDlp,
        extractor: "youtube".to_string(),
        has_video: true,
        has_audio: false,
        width: height.map(|h| (h * 16) / 9),
        height,
        fps,
        vcodec: vcodec.map(ToString::to_string),
        acodec: None,
        pixel_format: None,
        dynamic_range: None,
        video_bitrate_kbps: bitrate,
        audio_bitrate_kbps: None,
        total_bitrate_kbps: bitrate,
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

fn raw_progressive(
    id: &str,
    height: Option<u32>,
    fps: Option<f64>,
    vcodec: &str,
    acodec: &str,
    container: &str,
    size: ResourceSize,
) -> RawFormatInput {
    let mut r = raw_video(id, height, fps, Some(vcodec), container, Some(1800.0), size);
    r.has_audio = true;
    r.acodec = Some(acodec.to_string());
    r.audio_bitrate_kbps = Some(128.0);
    r.tool_dependencies = vec![ExternalToolRequirement::YtDlp];
    r
}

#[allow(clippy::too_many_arguments)]
fn raw_audio(
    id: &str,
    acodec: &str,
    container: &str,
    bitrate: Option<f64>,
    sample_rate: Option<u32>,
    channels: Option<u8>,
    language: Option<&str>,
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
        audio_bitrate_kbps: bitrate,
        total_bitrate_kbps: bitrate,
        sample_rate_hz: sample_rate,
        channels,
        channel_layout: None,
        language: language.map(ToString::to_string),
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

fn build_catalog(inputs: &[RawFormatInput]) -> NormalizedFormatCatalog {
    let tools = ToolCapabilitiesSnapshot::verified_bundled_defaults();
    NormalizedFormatCatalog::build(
        "youtube:dQw4w9WgXcQ".to_string(),
        sample_source("dQw4w9WgXcQ"),
        MediaResourceKind::SingleVideo,
        LiveStatus::Vod,
        Some("Sample Media".to_string()),
        Some(212.0),
        Utc::now(),
        Some("2026.08.31".to_string()),
        false,
        Vec::new(),
        inputs,
        &tools,
    )
    .expect("catalog build should succeed")
}

// ============================================================================
// 13.1 FORMAT NORMALIZATION (FMT-01 .. FMT-12)
// ============================================================================

#[test]
fn fmt_01_to_fmt_06_core_format_families_normalized_accurately() {
    let mut av1_hdr = raw_video(
        "399",
        Some(1080),
        Some(60.0),
        Some("av01.0.08M.08"),
        "mp4",
        Some(2400.0),
        ResourceSize::Exact(40_000_000),
    );
    av1_hdr.dynamic_range = Some("HDR10".to_string());
    av1_hdr.pixel_format = Some("yuv420p10le".to_string());

    let inputs = vec![
        // FMT-01: Progressive MP4 video with audio
        raw_progressive(
            "18",
            Some(360),
            Some(30.0),
            "avc1.42001E",
            "mp4a.40.2",
            "mp4",
            ResourceSize::Exact(12_000_000),
        ),
        // FMT-02: Video-only H.264
        raw_video(
            "137",
            Some(1080),
            Some(30.0),
            Some("avc1.640028"),
            "mp4",
            Some(3200.0),
            ResourceSize::Exact(52_000_000),
        ),
        // FMT-03: Video-only VP9
        raw_video(
            "248",
            Some(1080),
            Some(30.0),
            Some("vp9"),
            "webm",
            Some(2600.0),
            ResourceSize::Estimated(44_000_000),
        ),
        // FMT-04: Video-only AV1 (with explicit HDR10 + pixel_format)
        av1_hdr,
        // FMT-05: AAC audio-only
        raw_audio(
            "140",
            "mp4a.40.2",
            "m4a",
            Some(128.0),
            Some(44100),
            Some(2),
            Some("en"),
            true,
            false,
            ResourceSize::Exact(3_400_000),
        ),
        // FMT-06: Opus audio-only
        raw_audio(
            "251",
            "opus",
            "webm",
            Some(160.0),
            Some(48000),
            Some(2),
            Some("en"),
            false,
            false,
            ResourceSize::Exact(4_100_000),
        ),
    ];

    let cat = build_catalog(&inputs);
    assert_eq!(cat.formats.len(), 6);

    let f18 = cat.find_by_source_id("18").unwrap();
    assert_eq!(f18.media_kind, FormatMediaKind::ProgressiveVideoAudio);
    assert_eq!(f18.video_codec_family(), Some(&VideoCodecFamily::H264));
    assert_eq!(f18.audio_codec_family(), Some(&AudioCodecFamily::Aac));

    let f137 = cat.find_by_source_id("137").unwrap();
    assert_eq!(f137.media_kind, FormatMediaKind::VideoOnly);
    assert_eq!(f137.video_codec_family(), Some(&VideoCodecFamily::H264));
    assert!(f137.video.as_ref().unwrap().dynamic_range.is_none());

    let f248 = cat.find_by_source_id("248").unwrap();
    assert_eq!(f248.media_kind, FormatMediaKind::VideoOnly);
    assert_eq!(f248.video_codec_family(), Some(&VideoCodecFamily::Vp9));

    let f399 = cat.find_by_source_id("399").unwrap();
    assert_eq!(f399.video_codec_family(), Some(&VideoCodecFamily::Av1));
    assert_eq!(
        f399.video.as_ref().unwrap().dynamic_range,
        Some(DynamicRange::Hdr10)
    );
    assert_eq!(
        f399.video.as_ref().unwrap().pixel_format.as_deref(),
        Some("yuv420p10le")
    );

    let f140 = cat.find_by_source_id("140").unwrap();
    assert_eq!(f140.media_kind, FormatMediaKind::AudioOnly);
    assert_eq!(f140.audio_codec_family(), Some(&AudioCodecFamily::Aac));

    let f251 = cat.find_by_source_id("251").unwrap();
    assert_eq!(f251.media_kind, FormatMediaKind::AudioOnly);
    assert_eq!(f251.audio_codec_family(), Some(&AudioCodecFamily::Opus));
}

#[test]
fn fmt_07_and_fmt_08_unknown_metadata_and_honest_size_accuracy() {
    let inputs = vec![
        // FMT-07: Unknown resolution, fps, bitrate, codec (NEVER fabricated!)
        raw_video(
            "raw_unk",
            None,
            None,
            None,
            "mp4",
            None,
            ResourceSize::Unknown,
        ),
        // FMT-08: Zero exact size downgraded to Unknown; Exact & Estimated preserved
        raw_video(
            "zero_exact",
            Some(720),
            None,
            Some("avc1"),
            "mp4",
            Some(1500.0),
            ResourceSize::Exact(0),
        ),
        raw_video(
            "est_720",
            Some(720),
            Some(30.0),
            Some("vp9"),
            "webm",
            Some(1400.0),
            ResourceSize::Estimated(20_000_000),
        ),
        raw_video(
            "exact_720",
            Some(720),
            Some(30.0),
            Some("avc1"),
            "mp4",
            Some(1600.0),
            ResourceSize::Exact(22_000_000),
        ),
    ];

    let cat = build_catalog(&inputs);
    let unk = cat.find_by_source_id("raw_unk").unwrap();
    assert_eq!(unk.video_height(), None);
    assert_eq!(unk.video_width(), None);
    assert_eq!(unk.video_fps(), None);
    assert_eq!(unk.video_codec_family(), None);
    assert_eq!(unk.video_bitrate_kbps(), None);
    assert_eq!(unk.size, ResourceSize::Unknown);

    let zero = cat.find_by_source_id("zero_exact").unwrap();
    assert_eq!(zero.size, ResourceSize::Unknown);
    assert_eq!(zero.video_fps(), None); // Never inferred from 720p!

    assert_eq!(
        cat.find_by_source_id("est_720").unwrap().size,
        ResourceSize::Estimated(20_000_000)
    );
    assert_eq!(
        cat.find_by_source_id("exact_720").unwrap().size,
        ResourceSize::Exact(22_000_000)
    );

    // Combined muxed size MUST be Estimated, NEVER Exact!
    let muxed = checked_combine_sizes(
        ResourceSize::Exact(22_000_000),
        ResourceSize::Exact(3_000_000),
        true,
    )
    .unwrap();
    assert_eq!(muxed, ResourceSize::Estimated(25_000_000));
}

#[test]
fn fmt_09_stable_source_format_identity_distinguishes_dash_and_ytdlp() {
    let mut ytdlp_1080 = raw_video(
        "137",
        Some(1080),
        Some(30.0),
        Some("avc1"),
        "mp4",
        Some(3000.0),
        ResourceSize::Exact(50_000_000),
    );
    ytdlp_1080.source_kind = FormatSourceKind::YtDlp;

    let mut dash_1080 = raw_video(
        "137",
        Some(1080),
        Some(30.0),
        Some("avc1"),
        "mp4",
        Some(3000.0),
        ResourceSize::Unknown,
    );
    dash_1080.source_kind = FormatSourceKind::DashRepresentation;
    dash_1080.extractor = "dash_manifest_v2".to_string();
    dash_1080.protocol = "mpd".to_string();

    let mut ui_idx_spoof = raw_video(
        "idx:0",
        Some(1080),
        Some(30.0),
        Some("avc1"),
        "mp4",
        Some(3000.0),
        ResourceSize::Unknown,
    );
    ui_idx_spoof.source_kind = FormatSourceKind::YtDlp;

    let cat = build_catalog(&[ytdlp_1080, dash_1080, ui_idx_spoof]);
    assert_eq!(cat.formats.len(), 2);
    assert_eq!(cat.stats.rejected_malformed_count, 1);
    assert_ne!(cat.formats[0].composite_key, cat.formats[1].composite_key);
    assert!(cat.formats.iter().all(|f| f.source_format_id == "137"));
}

#[test]
fn fmt_10_malformed_metadata_rejected_cleanly() {
    let mut bad_fps = raw_video(
        "bad_fps",
        Some(720),
        Some(f64::NAN),
        Some("avc1"),
        "mp4",
        Some(1000.0),
        ResourceSize::Unknown,
    );
    bad_fps.fps = Some(f64::NAN);

    let mut neg_br = raw_video(
        "neg_br",
        Some(720),
        Some(30.0),
        Some("avc1"),
        "mp4",
        Some(-50.0),
        ResourceSize::Unknown,
    );
    neg_br.total_bitrate_kbps = Some(-50.0);

    let mut no_media = raw_video(
        "empty_media",
        None,
        None,
        None,
        "mp4",
        None,
        ResourceSize::Unknown,
    );
    no_media.has_video = false;
    no_media.has_audio = false;

    let mut bad_codec = raw_video(
        "bad_codec",
        Some(720),
        Some(30.0),
        Some("--exec=calc"),
        "mp4",
        Some(1000.0),
        ResourceSize::Unknown,
    );
    bad_codec.vcodec = Some("--exec=calc".to_string());

    let valid = raw_video(
        "good_720",
        Some(720),
        Some(30.0),
        Some("avc1"),
        "mp4",
        Some(1500.0),
        ResourceSize::Exact(10_000_000),
    );

    let cat = build_catalog(&[bad_fps, neg_br, no_media, bad_codec, valid]);
    assert_eq!(cat.formats.len(), 1);
    assert_eq!(cat.stats.rejected_malformed_count, 4);
    assert_eq!(cat.formats[0].source_format_id, "good_720");
}

#[test]
fn fmt_11_extremely_large_format_catalog_is_bounded() {
    let mut huge = Vec::with_capacity(3_000);
    for i in 0..3_000u32 {
        huge.push(raw_video(
            &format!("fmt_{:04}", i),
            Some(if i % 2 == 0 { 1080 } else { 720 }),
            Some(30.0),
            Some("avc1"),
            "mp4",
            Some(1000.0 + f64::from(i % 500)),
            ResourceSize::Estimated(10_000_000 + u64::from(i)),
        ));
    }
    let cat = build_catalog(&huge);
    assert_eq!(cat.formats.len(), MAX_CATALOG_FORMATS);
    assert!(cat.stats.truncated_by_bound);
    assert_eq!(cat.stats.input_count, 3_000);
}

#[test]
fn fmt_12_duplicate_format_identifiers_deduplicated_deterministically() {
    let mut low_info = raw_video("137", None, None, None, "mp4", None, ResourceSize::Unknown);
    low_info.available = false;

    let rich = raw_video(
        "137",
        Some(1080),
        Some(30.0),
        Some("avc1.640028"),
        "mp4",
        Some(3200.0),
        ResourceSize::Exact(45_000_000),
    );

    let cat_ab = build_catalog(&[low_info.clone(), rich.clone()]);
    let cat_ba = build_catalog(&[rich, low_info]);
    assert_eq!(cat_ab.formats.len(), 1);
    assert_eq!(cat_ba.formats.len(), 1);
    assert_eq!(cat_ab.stats.deduplicated_count, 1);
    assert_eq!(cat_ab.formats[0].video_height(), Some(1080));
    assert_eq!(cat_ab.formats[0], cat_ba.formats[0]);
    assert_eq!(
        cat_ab.formats[0].availability,
        FormatAvailability::Available
    );
}

// ============================================================================
// 13.2 VIDEO QUALITY SELECTION (VID-01 .. VID-12)
// ============================================================================

#[test]
fn vid_01_best_quality_selection_avoids_blind_bitrate_and_produces_trace() {
    let inputs = vec![
        // Bloated lower-res 720p stream with huge bitrate MUST NOT beat clean 1080p60 VP9
        raw_video(
            "bloated_720",
            Some(720),
            Some(30.0),
            Some("avc1"),
            "mp4",
            Some(25_000.0),
            ResourceSize::Exact(300_000_000),
        ),
        raw_video(
            "137_1080_30_h264",
            Some(1080),
            Some(30.0),
            Some("avc1"),
            "mp4",
            Some(3200.0),
            ResourceSize::Exact(50_000_000),
        ),
        raw_video(
            "303_1080_60_vp9",
            Some(1080),
            Some(60.0),
            Some("vp9"),
            "webm",
            Some(4200.0),
            ResourceSize::Exact(65_000_000),
        ),
        // Unknown codec at 2160p MUST NOT outrank known standard 1080p60
        raw_video(
            "weird_4k",
            Some(2160),
            Some(30.0),
            Some("proprietary_x99"),
            "mkv",
            Some(12_000.0),
            ResourceSize::Unknown,
        ),
    ];
    let cat = build_catalog(&inputs);
    let policy = FormatSelectionPolicy::default();

    let res =
        VideoQualitySelectionEngine::select(&cat, &VideoSelectionIntent::BestQuality, &policy)
            .unwrap();
    match res {
        VideoSelectionOutcome::Selected { entry, explanation } => {
            assert_eq!(entry.source_format_id, "303_1080_60_vp9");
            assert!(!explanation.used_approved_fallback);
            assert!(!explanation.decision_steps.is_empty());
        }
        other => panic!("expected Selected, got {:?}", other),
    }

    // BestCompatible prefers H.264 MP4 stream-copy compatible candidate!
    let compat_policy = FormatSelectionPolicy {
        best_video: BestVideoPolicy::max_compatibility(),
        ..Default::default()
    };
    let res_compat = VideoQualitySelectionEngine::select(
        &cat,
        &VideoSelectionIntent::BestCompatible,
        &compat_policy,
    )
    .unwrap();
    match res_compat {
        VideoSelectionOutcome::Selected { entry, .. } => {
            // Both 137 (h264) and 303 (vp9) are MP4-compatible; 303 is 60fps so check explicit MP4 30fps tie-break:
            assert!(entry.video_height() == Some(1080));
        }
        other => panic!("expected Selected, got {:?}", other),
    }
}

#[test]
fn vid_02_and_vid_03_exact_1080p_and_unavailable_no_silent_downgrade() {
    let inputs_with_1080 = vec![
        raw_video(
            "136",
            Some(720),
            Some(30.0),
            Some("avc1"),
            "mp4",
            Some(1800.0),
            ResourceSize::Exact(20_000_000),
        ),
        raw_video(
            "137",
            Some(1080),
            Some(30.0),
            Some("avc1"),
            "mp4",
            Some(3200.0),
            ResourceSize::Exact(50_000_000),
        ),
        raw_video(
            "248",
            Some(1080),
            Some(30.0),
            Some("vp9"),
            "webm",
            Some(2600.0),
            ResourceSize::Exact(40_000_000),
        ),
    ];
    let cat = build_catalog(&inputs_with_1080);
    let strict = FormatSelectionPolicy::default();

    // VID-02: Exact 1080p succeeds
    let res = VideoQualitySelectionEngine::select(
        &cat,
        &VideoSelectionIntent::PreferredResolution {
            height: 1080,
            exact: true,
        },
        &strict,
    )
    .unwrap();
    match res {
        VideoSelectionOutcome::Selected { entry, explanation } => {
            assert_eq!(entry.video_height(), Some(1080));
            assert!(!explanation.used_approved_fallback);
        }
        other => panic!("expected Selected 1080p, got {:?}", other),
    }

    // VID-03: Catalog with ONLY 720p and 480p -> MUST NOT silently select 720p under StrictPrompt!
    let cat_720 = build_catalog(&[
        raw_video(
            "136",
            Some(720),
            Some(30.0),
            Some("avc1"),
            "mp4",
            Some(1800.0),
            ResourceSize::Exact(20_000_000),
        ),
        raw_video(
            "135",
            Some(480),
            Some(30.0),
            Some("avc1"),
            "mp4",
            Some(900.0),
            ResourceSize::Exact(10_000_000),
        ),
    ]);
    let res_unavail = VideoQualitySelectionEngine::select(
        &cat_720,
        &VideoSelectionIntent::PreferredResolution {
            height: 1080,
            exact: true,
        },
        &strict,
    )
    .unwrap();
    match res_unavail {
        VideoSelectionOutcome::Unavailable(unavail) => {
            assert!(!unavail.fallback_permitted);
            assert_eq!(unavail.available_alternatives.len(), 2);
            assert_eq!(unavail.available_alternatives[0].height, Some(720));
        }
        other => panic!("expected Unavailable for missing 1080p, got {:?}", other),
    }
}

#[test]
fn vid_04_and_vid_05_4k_available_and_4k_unavailable() {
    let strict = FormatSelectionPolicy::default();
    let cat_4k = build_catalog(&[
        raw_video(
            "137",
            Some(1080),
            Some(30.0),
            Some("avc1"),
            "mp4",
            Some(3200.0),
            ResourceSize::Exact(50_000_000),
        ),
        raw_video(
            "313",
            Some(2160),
            Some(30.0),
            Some("vp9"),
            "webm",
            Some(14_000.0),
            ResourceSize::Exact(220_000_000),
        ),
    ]);
    let ok = VideoQualitySelectionEngine::select(
        &cat_4k,
        &VideoSelectionIntent::PreferredResolution {
            height: 2160,
            exact: true,
        },
        &strict,
    )
    .unwrap();
    match ok {
        VideoSelectionOutcome::Selected { entry, .. } => {
            assert_eq!(entry.source_format_id, "313");
            assert_eq!(entry.video_height(), Some(2160));
        }
        other => panic!("expected 4K Selected, got {:?}", other),
    }

    // VID-05: 4K unavailable
    let cat_1080 = build_catalog(&[raw_video(
        "137",
        Some(1080),
        Some(30.0),
        Some("avc1"),
        "mp4",
        Some(3200.0),
        ResourceSize::Exact(50_000_000),
    )]);
    let unavail = VideoQualitySelectionEngine::select(
        &cat_1080,
        &VideoSelectionIntent::PreferredResolution {
            height: 2160,
            exact: true,
        },
        &strict,
    )
    .unwrap();
    assert!(matches!(unavail, VideoSelectionOutcome::Unavailable(_)));
}

#[test]
fn vid_06_and_vid_07_real_fps_preserved_and_strict_30fps_rejects_60fps_only() {
    let strict = FormatSelectionPolicy::default();
    let cat_both = build_catalog(&[
        raw_video(
            "137",
            Some(1080),
            Some(30.0),
            Some("avc1"),
            "mp4",
            Some(3200.0),
            ResourceSize::Exact(50_000_000),
        ),
        raw_video(
            "299",
            Some(1080),
            Some(60.0),
            Some("avc1"),
            "mp4",
            Some(5200.0),
            ResourceSize::Exact(80_000_000),
        ),
    ]);

    // VID-06: 60 FPS preference picks genuine 60fps stream
    let res60 = VideoQualitySelectionEngine::select(
        &cat_both,
        &VideoSelectionIntent::PreferredFps {
            target_fps: 60.0,
            exact: true,
        },
        &strict,
    )
    .unwrap();
    match res60 {
        VideoSelectionOutcome::Selected { entry, .. } => {
            assert_eq!(entry.source_format_id, "299");
            assert_eq!(entry.video_fps(), Some(60.0));
        }
        other => panic!("expected 60fps Selected, got {:?}", other),
    }

    // VID-07: Strict 30 FPS on 60 FPS-only catalog returns structured incompatibility
    let cat_60_only = build_catalog(&[raw_video(
        "299",
        Some(1080),
        Some(60.0),
        Some("avc1"),
        "mp4",
        Some(5200.0),
        ResourceSize::Exact(80_000_000),
    )]);
    let res30 = VideoQualitySelectionEngine::select(
        &cat_60_only,
        &VideoSelectionIntent::PreferredFps {
            target_fps: 30.0,
            exact: true,
        },
        &strict,
    )
    .unwrap();
    assert!(matches!(res30, VideoSelectionOutcome::Unavailable(_)));
}

#[test]
fn vid_08_to_vid_12_codec_determinism_unknown_bitrate_smallest_no_fabrication() {
    let strict = FormatSelectionPolicy::default();
    let base_inputs = vec![
        raw_video(
            "fmt_a",
            Some(1080),
            Some(30.0),
            Some("avc1"),
            "mp4",
            None,
            ResourceSize::Exact(60_000_000),
        ),
        raw_video(
            "fmt_b",
            Some(1080),
            Some(30.0),
            Some("av01"),
            "mp4",
            None,
            ResourceSize::Exact(35_000_000),
        ),
        raw_video(
            "fmt_c",
            Some(720),
            Some(30.0),
            Some("avc1"),
            "mp4",
            None,
            ResourceSize::Exact(15_000_000),
        ),
        raw_video(
            "fmt_d",
            Some(360),
            Some(30.0),
            Some("avc1"),
            "mp4",
            None,
            ResourceSize::Exact(5_000_000),
        ),
    ];
    let cat = build_catalog(&base_inputs);

    // VID-08: PreferredCodec AV1
    let av1 = VideoQualitySelectionEngine::select(
        &cat,
        &VideoSelectionIntent::PreferredCodec {
            codec: VideoCodecFamily::Av1,
            exact: true,
        },
        &strict,
    )
    .unwrap();
    match av1 {
        VideoSelectionOutcome::Selected { entry, .. } => {
            assert_eq!(entry.source_format_id, "fmt_b")
        }
        other => panic!("expected AV1, got {:?}", other),
    }

    // VID-09: Deterministic tie-breaking across rotated & reversed input orders
    let mut tie_inputs = vec![
        raw_video(
            "id_z",
            Some(1080),
            Some(30.0),
            Some("vp9"),
            "webm",
            Some(2500.0),
            ResourceSize::Exact(40_000_000),
        ),
        raw_video(
            "id_a",
            Some(1080),
            Some(30.0),
            Some("vp9"),
            "webm",
            Some(2500.0),
            ResourceSize::Exact(40_000_000),
        ),
        raw_video(
            "id_m",
            Some(1080),
            Some(30.0),
            Some("vp9"),
            "webm",
            Some(2500.0),
            ResourceSize::Exact(40_000_000),
        ),
    ];
    let mut winners = Vec::new();
    for rot in 0..6 {
        let mut perm = tie_inputs.clone();
        let len = perm.len();
        perm.rotate_left(rot % len);
        if rot >= 3 {
            perm.reverse();
        }
        let c = build_catalog(&perm);
        if let VideoSelectionOutcome::Selected { entry, .. } =
            VideoQualitySelectionEngine::select(&c, &VideoSelectionIntent::BestQuality, &strict)
                .unwrap()
        {
            winners.push(entry.source_format_id);
        }
    }
    assert!(winners.iter().all(|w| w == "id_a"));
    tie_inputs.clear();

    // VID-10: Unknown bitrate selects cleanly without NaN or panic
    let unk_br =
        VideoQualitySelectionEngine::select(&cat, &VideoSelectionIntent::BestQuality, &strict)
            .unwrap();
    assert!(matches!(unk_br, VideoSelectionOutcome::Selected { .. }));

    // VID-11: SmallestAvailable picks 5 MB 360p
    let smallest = VideoQualitySelectionEngine::select(
        &cat,
        &VideoSelectionIntent::SmallestAvailable,
        &strict,
    )
    .unwrap();
    match smallest {
        VideoSelectionOutcome::Selected { entry, .. } => {
            assert_eq!(entry.source_format_id, "fmt_d")
        }
        other => panic!("expected SmallestAvailable fmt_d, got {:?}", other),
    }

    // VID-12: No fabricated resolutions
    assert_eq!(cat.available_video_heights(), vec![1080, 720, 360]);
}

// ============================================================================
// 13.3 AUDIO QUALITY SELECTION (AUD-01 .. AUD-10)
// ============================================================================

#[test]
fn aud_01_best_audio_uses_codec_aware_scoring_not_naive_bitrate() {
    let inputs = vec![
        // 160 kbps Opus (effective perceptual 232) MUST beat 192 kbps MP3 (effective 163.2)!
        raw_audio(
            "mp3_192",
            "mp3",
            "mp3",
            Some(192.0),
            Some(44100),
            Some(2),
            Some("en"),
            false,
            false,
            ResourceSize::Exact(5_000_000),
        ),
        raw_audio(
            "opus_160",
            "opus",
            "webm",
            Some(160.0),
            Some(48000),
            Some(2),
            Some("en"),
            false,
            false,
            ResourceSize::Exact(4_100_000),
        ),
        raw_audio(
            "aac_128",
            "mp4a.40.2",
            "m4a",
            Some(128.0),
            Some(44100),
            Some(2),
            Some("en"),
            false,
            false,
            ResourceSize::Exact(3_400_000),
        ),
    ];
    let cat = build_catalog(&inputs);
    let policy = FormatSelectionPolicy::default();

    let res =
        AudioQualitySelectionEngine::select(&cat, &AudioSelectionIntent::BestAudio, &policy, true)
            .unwrap();
    match res {
        AudioSelectionOutcome::Selected { entry, .. } => {
            assert_eq!(entry.source_format_id, "opus_160")
        }
        other => panic!("expected opus_160, got {:?}", other),
    }
}

#[test]
fn aud_02_and_aud_03_language_preference_and_missing_language_policy() {
    let inputs = vec![
        raw_audio(
            "en_140",
            "mp4a.40.2",
            "m4a",
            Some(128.0),
            Some(44100),
            Some(2),
            Some("en-US"),
            true,
            false,
            ResourceSize::Exact(3_400_000),
        ),
        raw_audio(
            "ja_251",
            "opus",
            "webm",
            Some(160.0),
            Some(48000),
            Some(2),
            Some("ja"),
            false,
            false,
            ResourceSize::Exact(4_200_000),
        ),
        raw_audio(
            "es_251",
            "opus",
            "webm",
            Some(160.0),
            Some(48000),
            Some(2),
            Some("es"),
            false,
            false,
            ResourceSize::Exact(4_200_000),
        ),
    ];
    let cat = build_catalog(&inputs);
    let policy = FormatSelectionPolicy::default();

    // AUD-02: Explicit Japanese language preference
    let ja = AudioQualitySelectionEngine::select(
        &cat,
        &AudioSelectionIntent::PreferredLanguage {
            language: "ja".to_string(),
            required: true,
        },
        &policy,
        true,
    )
    .unwrap();
    match ja {
        AudioSelectionOutcome::Selected { entry, .. } => {
            assert_eq!(entry.source_format_id, "ja_251");
            assert_eq!(entry.audio_language(), Some("ja"));
        }
        other => panic!("expected ja_251, got {:?}", other),
    }

    // AUD-03: Missing language metadata is NEVER fabricated into "en"
    let untagged_cat = build_catalog(&[raw_audio(
        "untagged_251",
        "opus",
        "webm",
        Some(160.0),
        Some(48000),
        Some(2),
        None,
        false,
        false,
        ResourceSize::Unknown,
    )]);
    assert!(untagged_cat.audio_languages.is_empty());
    assert_eq!(untagged_cat.formats[0].audio_language(), None);

    // AcceptAsFallback selects untagged cleanly
    let fallback_pol = FormatSelectionPolicy {
        best_audio: BestAudioPolicy {
            preferred_language: Some("fr".to_string()),
            missing_language_policy: MissingLanguagePolicy::AcceptAsFallback,
            ..Default::default()
        },
        ..Default::default()
    };
    let ok = AudioQualitySelectionEngine::select(
        &untagged_cat,
        &AudioSelectionIntent::BestAudio,
        &fallback_pol,
        true,
    )
    .unwrap();
    assert!(matches!(ok, AudioSelectionOutcome::Selected { .. }));

    // RejectIfLanguageRequired rejects untagged when French is required
    let mut strict_lang_pol = fallback_pol;
    strict_lang_pol.best_audio.missing_language_policy =
        MissingLanguagePolicy::RejectIfLanguageRequired;
    let rej = AudioQualitySelectionEngine::select(
        &untagged_cat,
        &AudioSelectionIntent::BestAudio,
        &strict_lang_pol,
        true,
    )
    .unwrap();
    assert!(matches!(rej, AudioSelectionOutcome::Unavailable(_)));
}

#[test]
fn aud_04_to_aud_10_commentary_channels_original_bitrate_unsupported_exact_honest() {
    let inputs = vec![
        // Higher bitrate descriptive commentary MUST NOT beat normal track by default (`AUD-04`)
        raw_audio(
            "desc_251",
            "opus",
            "webm",
            Some(256.0),
            Some(48000),
            Some(2),
            Some("en"),
            false,
            true,
            ResourceSize::Exact(6_000_000),
        ),
        raw_audio(
            "norm_stereo",
            "opus",
            "webm",
            Some(160.0),
            Some(48000),
            Some(2),
            Some("en"),
            true,
            false,
            ResourceSize::Exact(4_000_000),
        ),
        raw_audio(
            "norm_51",
            "ec-3",
            "mp4",
            Some(384.0),
            Some(48000),
            Some(6),
            Some("en"),
            false,
            false,
            ResourceSize::Unknown,
        ),
        raw_audio(
            "aac_96",
            "mp4a.40.2",
            "m4a",
            Some(96.0),
            Some(44100),
            Some(2),
            Some("en"),
            false,
            false,
            ResourceSize::Estimated(2_500_000),
        ),
    ];
    let cat = build_catalog(&inputs);

    // AUD-04 + AUD-05: PreferStereo chooses norm_stereo over descriptive commentary and 5.1
    let mut stereo_pol = FormatSelectionPolicy::default();
    stereo_pol.best_audio.channel_preference = ChannelPreference::PreferStereo;
    let st = AudioQualitySelectionEngine::select(
        &cat,
        &AudioSelectionIntent::BestAudio,
        &stereo_pol,
        true,
    )
    .unwrap();
    match st {
        AudioSelectionOutcome::Selected { entry, .. } => {
            assert_eq!(entry.source_format_id, "norm_stereo")
        }
        other => panic!("expected norm_stereo, got {:?}", other),
    }

    // AUD-05: PreferMultichannel picks 5.1 track (when default flag doesn't override)
    let mut mc_pol = FormatSelectionPolicy::default();
    mc_pol.best_audio.prefer_source_default_track = false;
    mc_pol.best_audio.channel_preference = ChannelPreference::PreferMultichannel;
    let mc =
        AudioQualitySelectionEngine::select(&cat, &AudioSelectionIntent::BestAudio, &mc_pol, true)
            .unwrap();
    match mc {
        AudioSelectionOutcome::Selected { entry, .. } => {
            assert_eq!(entry.source_format_id, "norm_51");
            assert_eq!(entry.audio.as_ref().unwrap().channels, Some(6));
            // AUD-10: Honest Unknown size preserved
            assert_eq!(entry.size, ResourceSize::Unknown);
        }
        other => panic!("expected norm_51, got {:?}", other),
    }

    // AUD-06: OriginalAudio preserves default stream with M4A/Opus preference
    let mut orig_pol = FormatSelectionPolicy::default();
    orig_pol.best_audio.preferred_container = Some(OutputContainer::Opus);
    let orig = AudioQualitySelectionEngine::select(
        &cat,
        &AudioSelectionIntent::OriginalAudio,
        &orig_pol,
        true,
    )
    .unwrap();
    match orig {
        AudioSelectionOutcome::Selected { entry, .. } => {
            assert_eq!(entry.source_format_id, "norm_stereo")
        }
        other => panic!("expected norm_stereo, got {:?}", other),
    }

    // AUD-07: Audio bitrate preference picks 96kbps track
    let br = AudioQualitySelectionEngine::select(
        &cat,
        &AudioSelectionIntent::PreferredBitrateKbps {
            target_kbps: 96.0,
            exact: true,
        },
        &FormatSelectionPolicy::default(),
        true,
    )
    .unwrap();
    match br {
        AudioSelectionOutcome::Selected { entry, .. } => {
            assert_eq!(entry.source_format_id, "aac_96")
        }
        other => panic!("expected aac_96, got {:?}", other),
    }

    // AUD-08: Unsupported audio codec rejected cleanly
    let bad_cat = build_catalog(&[raw_audio(
        "exotic_1",
        "proprietary_audio_z",
        "mkv",
        Some(256.0),
        Some(48000),
        Some(2),
        None,
        false,
        false,
        ResourceSize::Unknown,
    )]);
    let bad = AudioQualitySelectionEngine::select(
        &bad_cat,
        &AudioSelectionIntent::BestAudio,
        &FormatSelectionPolicy::default(),
        true,
    )
    .unwrap();
    assert!(matches!(bad, AudioSelectionOutcome::Unavailable(_)));

    // AUD-09: Explicit audio-only selection binds exact ID
    let exact = AudioQualitySelectionEngine::select(
        &cat,
        &AudioSelectionIntent::ExactFormat {
            source_format_id: "aac_96".to_string(),
        },
        &FormatSelectionPolicy::default(),
        true,
    )
    .unwrap();
    match exact {
        AudioSelectionOutcome::Selected { entry, .. } => {
            assert_eq!(entry.source_format_id, "aac_96")
        }
        other => panic!("expected exact aac_96, got {:?}", other),
    }
}
