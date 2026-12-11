use std::hint::black_box;
use std::path::PathBuf;
use std::time::Instant;

use chrono::Utc;
use tdm_core::v2::{
    sort_catalog_entries_deterministic, AudioQualitySelectionEngine, AudioSelectionIntent,
    BestAudioPolicy, CollisionPolicy, DownloadTaskPlanner, ExternalToolRequirement,
    FormatSelectionMode, FormatSelectionPolicy, FormatSelectionRequest, FormatSourceKind,
    LiveStatus, MediaResourceKind, NormalizedFormatCatalog, OutputContainer,
    OutputContainerDecisionEngine, RawFormatInput, ResourceSize, ResumeCapability, RetryPolicy,
    SourceIdentity, StreamPairingEngine, ToolCapabilitiesSnapshot, VideoQualitySelectionEngine,
    VideoSelectionIntent,
};

fn synthetic_formats(count: usize) -> Vec<RawFormatInput> {
    let heights = [144u32, 240, 360, 480, 720, 1080, 1440, 2160];
    let vcodecs = ["avc1.640028", "vp9", "av01.0.08M.08", "hev1.1.6.L120.90"];
    let acodecs = ["mp4a.40.2", "opus", "mp3", "ec-3"];
    let langs = [
        "en", "es", "fr", "de", "ja", "ko", "pt", "bn", "hi", "ar", "it", "ru", "zh", "nl", "tr",
        "vi",
    ];

    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let is_audio = i % 4 == 3;
        if is_audio {
            let ac = acodecs[i % acodecs.len()];
            let ext = match ac {
                "opus" => "webm",
                "mp3" => "mp3",
                _ => "m4a",
            };
            out.push(RawFormatInput {
                format_id: format!("aud_{:04}", i),
                source_kind: FormatSourceKind::YtDlp,
                extractor: "youtube".to_string(),
                has_video: false,
                has_audio: true,
                width: None,
                height: None,
                fps: None,
                vcodec: None,
                acodec: Some(ac.to_string()),
                pixel_format: None,
                dynamic_range: None,
                video_bitrate_kbps: None,
                audio_bitrate_kbps: Some(64.0 + ((i % 6) as f64) * 32.0),
                total_bitrate_kbps: Some(64.0 + ((i % 6) as f64) * 32.0),
                sample_rate_hz: Some(48000),
                channels: Some(if i % 8 == 7 { 6 } else { 2 }),
                channel_layout: None,
                language: Some(langs[i % langs.len()].to_string()),
                is_descriptive_commentary: i % 16 == 15,
                is_default_audio: i == 3,
                container: ext.to_string(),
                protocol: "https".to_string(),
                size: ResourceSize::Exact(2_000_000 + (i as u64) * 10_000),
                audio_group_id: None,
                available: true,
                unavailable_reason: None,
                drm_protected: false,
                auth_required: false,
                expired: false,
                resume_capability: Some(ResumeCapability::SegmentCheckpoint),
                tool_dependencies: vec![ExternalToolRequirement::YtDlp],
                format_note: None,
            });
        } else {
            let h = heights[i % heights.len()];
            let vc = vcodecs[i % vcodecs.len()];
            let ext = if vc == "vp9" { "webm" } else { "mp4" };
            out.push(RawFormatInput {
                format_id: format!("vid_{:04}", i),
                source_kind: FormatSourceKind::YtDlp,
                extractor: "youtube".to_string(),
                has_video: true,
                has_audio: false,
                width: Some((h * 16) / 9),
                height: Some(h),
                fps: Some(if i % 2 == 0 { 60.0 } else { 30.0 }),
                vcodec: Some(vc.to_string()),
                acodec: None,
                pixel_format: None,
                dynamic_range: None,
                video_bitrate_kbps: Some(f64::from(h) * 3.2),
                audio_bitrate_kbps: None,
                total_bitrate_kbps: Some(f64::from(h) * 3.2),
                sample_rate_hz: None,
                channels: None,
                channel_layout: None,
                language: None,
                is_descriptive_commentary: false,
                is_default_audio: false,
                container: ext.to_string(),
                protocol: "https".to_string(),
                size: ResourceSize::Estimated(10_000_000 + (i as u64) * 50_000),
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
            });
        }
    }
    out
}

fn measure_us<F: FnMut()>(label: &str, runs: usize, mut f: F) -> (f64, f64, f64) {
    // Warmup
    for _ in 0..runs.min(10) {
        f();
    }
    let mut samples_ns = Vec::with_capacity(runs);
    for _ in 0..runs {
        let t0 = Instant::now();
        f();
        samples_ns.push(t0.elapsed().as_nanos() as u64);
    }
    samples_ns.sort_unstable();
    let median_us = samples_ns[runs / 2] as f64 / 1_000.0;
    let p95_us = samples_ns[((runs as f64 * 0.95) as usize).min(runs - 1)] as f64 / 1_000.0;
    let max_us = samples_ns[runs - 1] as f64 / 1_000.0;
    println!(
        "BENCH | {:<44} | runs={:<4} | median={:>8.2} us | p95={:>8.2} us | max={:>8.2} us",
        label, runs, median_us, p95_us, max_us
    );
    (median_us, p95_us, max_us)
}

#[test]
fn gate38_3_phase15_all_12_benchmarks() {
    let tools = ToolCapabilitiesSnapshot::verified_bundled_defaults();
    let source = SourceIdentity {
        source_url: "https://www.youtube.com/watch?v=bench383000".to_string(),
        canonical_url: "https://www.youtube.com/watch?v=bench383000".to_string(),
        platform: Some("youtube".to_string()),
        external_id: Some("bench383000".to_string()),
    };
    let policy = FormatSelectionPolicy::default();

    let raw_10 = synthetic_formats(10);
    let raw_150 = synthetic_formats(150);
    let raw_1000 = synthetic_formats(1_000);
    let mut raw_invalid = synthetic_formats(150);
    for (i, item) in raw_invalid.iter_mut().enumerate() {
        item.format_id = if i % 2 == 0 {
            format!("--inject-{}", i)
        } else {
            format!("idx:{}", i)
        };
    }

    // 1. Normalization of 10 formats
    let (m1, _, _) = measure_us("1. Normalize 10 formats", 200, || {
        let c = NormalizedFormatCatalog::build(
            "youtube:bench10".to_string(),
            source.clone(),
            MediaResourceKind::SingleVideo,
            LiveStatus::Vod,
            Some("Bench".to_string()),
            Some(300.0),
            Utc::now(),
            Some("2026.08.31".to_string()),
            false,
            Vec::new(),
            &raw_10,
            &tools,
        )
        .unwrap();
        black_box(c.formats.len());
    });
    assert!(m1 < 5_000.0);

    // 2. Normalization of 150 formats (compared against Gate 38.2 278.0 us reference)
    let (m2, _, _) = measure_us("2. Normalize 150 formats", 100, || {
        let c = NormalizedFormatCatalog::build(
            "youtube:bench150".to_string(),
            source.clone(),
            MediaResourceKind::SingleVideo,
            LiveStatus::Vod,
            Some("Bench".to_string()),
            Some(300.0),
            Utc::now(),
            Some("2026.08.31".to_string()),
            false,
            Vec::new(),
            &raw_150,
            &tools,
        )
        .unwrap();
        black_box(c.formats.len());
    });
    assert!(m2 < 25_000.0);

    // 3. Normalization of 1,000 formats
    let (m3, _, _) = measure_us("3. Normalize 1,000 formats", 40, || {
        let c = NormalizedFormatCatalog::build(
            "youtube:bench1000".to_string(),
            source.clone(),
            MediaResourceKind::SingleVideo,
            LiveStatus::Vod,
            Some("Bench".to_string()),
            Some(300.0),
            Utc::now(),
            Some("2026.08.31".to_string()),
            false,
            Vec::new(),
            &raw_1000,
            &tools,
        )
        .unwrap();
        black_box(c.formats.len());
    });
    assert!(m3 < 100_000.0);

    let cat_150 = NormalizedFormatCatalog::build(
        "youtube:bench150".to_string(),
        source.clone(),
        MediaResourceKind::SingleVideo,
        LiveStatus::Vod,
        Some("Bench 150".to_string()),
        Some(300.0),
        Utc::now(),
        Some("2026.08.31".to_string()),
        false,
        Vec::new(),
        &raw_150,
        &tools,
    )
    .unwrap();
    let cat_1000 = NormalizedFormatCatalog::build(
        "youtube:bench1000".to_string(),
        source.clone(),
        MediaResourceKind::SingleVideo,
        LiveStatus::Vod,
        Some("Bench 1000".to_string()),
        Some(300.0),
        Utc::now(),
        Some("2026.08.31".to_string()),
        false,
        Vec::new(),
        &raw_1000,
        &tools,
    )
    .unwrap();

    // 4. Best Quality selection latency (150-format catalog)
    measure_us("4. Best Quality selection (150 fmts)", 200, || {
        let r = VideoQualitySelectionEngine::select(
            &cat_150,
            &VideoSelectionIntent::BestQuality,
            &policy,
        )
        .unwrap();
        black_box(r);
    });

    // 5. Audio-only selection latency (150-format catalog)
    measure_us("5. Audio-only selection (150 fmts)", 200, || {
        let r = AudioQualitySelectionEngine::select(
            &cat_150,
            &AudioSelectionIntent::BestAudio,
            &policy,
            true,
        )
        .unwrap();
        black_box(r);
    });

    // 6. Stream pairing latency (150-format catalog)
    let top_video = cat_150.video_entries().next().unwrap();
    measure_us("6. Stream pairing (150 fmts)", 100, || {
        let p = StreamPairingEngine::pair_for_video(
            &cat_150,
            top_video,
            &BestAudioPolicy::default(),
            Some(&OutputContainer::Mp4),
            false,
            false,
            &tools,
        )
        .unwrap();
        black_box(p);
    });

    // 7. Output container compatibility lookup
    let top_audio = cat_150.audio_only_entries().next().unwrap();
    measure_us("7. Output container compat lookup", 500, || {
        let d = OutputContainerDecisionEngine::evaluate_video_output(
            top_video,
            Some(top_audio),
            &OutputContainer::Mkv,
            false,
            &tools,
        )
        .unwrap();
        black_box(d);
    });

    // 8. TaskPlan creation latency
    let req = FormatSelectionRequest {
        task_id: "bench-plan-001".to_string(),
        mode: FormatSelectionMode::Video {
            video_intent: VideoSelectionIntent::BestQuality,
            explicit_audio_format_id: None,
            requested_container: Some(OutputContainer::Mkv),
            video_only: false,
            allow_transcode: false,
        },
        policy: policy.clone(),
        destination_root: PathBuf::from(r"F:\TORI\bench_out_virtual"),
        staging_root: PathBuf::from(r"F:\TORI\bench_stage_virtual"),
        preferred_filename: Some("Bench Video.mkv".to_string()),
        collision_policy: CollisionPolicy::AutoRename,
        existing_destination_filenames: Vec::new(),
        max_connections: Some(1),
        retry_policy: RetryPolicy::default(),
        scheduled_at: None,
        allow_current_video_for_mix: false,
    };
    measure_us("8. TaskPlan creation (150 fmts)", 100, || {
        let r = DownloadTaskPlanner::plan(&cat_150, &req, &tools).unwrap();
        black_box(r);
    });

    // 9. Deterministic catalog sorting (1,000 formats)
    measure_us("9. Deterministic catalog sort (1,000 fmts)", 50, || {
        let mut entries = cat_1000.formats.clone();
        entries.reverse();
        sort_catalog_entries_deterministic(&mut entries);
        black_box(entries.len());
    });

    // 10. Memory footprint for large catalogs (1,000 formats + 3,000->2,048 bounded cap)
    let entry_stack_bytes = std::mem::size_of::<tdm_core::v2::CatalogFormatEntry>();
    let catalog_json_1000 = serde_json::to_vec(&cat_1000).unwrap();
    let est_heap_1000_bytes = entry_stack_bytes * cat_1000.formats.len() + catalog_json_1000.len();
    let raw_3000 = synthetic_formats(3_000);
    let cat_bounded = NormalizedFormatCatalog::build(
        "youtube:bench3000".to_string(),
        source.clone(),
        MediaResourceKind::SingleVideo,
        LiveStatus::Vod,
        Some("Bench 3000".to_string()),
        Some(300.0),
        Utc::now(),
        Some("2026.08.31".to_string()),
        false,
        Vec::new(),
        &raw_3000,
        &tools,
    )
    .unwrap();
    let catalog_json_bounded = serde_json::to_vec(&cat_bounded).unwrap();
    let est_heap_bounded_bytes =
        entry_stack_bytes * cat_bounded.formats.len() + catalog_json_bounded.len();
    println!(
        "BENCH | 10. Memory large catalogs                    | entry_size={} B | 1000_json={} KiB | 1000_est_ram={} KiB | 3000_capped_2048_est_ram={} KiB",
        entry_stack_bytes,
        catalog_json_1000.len() / 1024,
        est_heap_1000_bytes / 1024,
        est_heap_bounded_bytes / 1024
    );
    assert!(est_heap_bounded_bytes < 16 * 1024 * 1024);

    // 11. Selection under multiple audio languages (16 languages in 1,000-format catalog)
    let mut lang_policy = policy.clone();
    lang_policy.best_audio.preferred_language = Some("ja".to_string());
    measure_us("11. Multi-language selection (16 langs/1k)", 100, || {
        let r = AudioQualitySelectionEngine::select(
            &cat_1000,
            &AudioSelectionIntent::PreferredLanguage {
                language: "ja".to_string(),
                required: true,
            },
            &lang_policy,
            true,
        )
        .unwrap();
        black_box(r);
    });

    // 12. Invalid format rejection cost (150 malicious/index IDs)
    measure_us("12. Invalid format rejection (150 bad IDs)", 100, || {
        let c = NormalizedFormatCatalog::build(
            "youtube:benchbad".to_string(),
            source.clone(),
            MediaResourceKind::SingleVideo,
            LiveStatus::Vod,
            None,
            None,
            Utc::now(),
            None,
            false,
            Vec::new(),
            &raw_invalid,
            &tools,
        )
        .unwrap();
        assert_eq!(c.formats.len(), 0);
        assert_eq!(c.stats.rejected_malformed_count, 150);
        black_box(c.stats.rejected_malformed_count);
    });
}
