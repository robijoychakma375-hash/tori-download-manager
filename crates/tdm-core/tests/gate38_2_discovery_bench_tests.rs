//! Gate 38.2 — Phase 17 Reproducible Local Media Discovery Benchmarks
//! Measures all 12 required deterministic metrics without benchmarking live external websites.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use tdm_core::db::{
    AsyncDatabase, CacheV3LookupRequest, CacheV3LookupResult, CacheV3Record, MigrationOptions,
};
use tdm_core::resolver::extractor::spawn_bounded_cancellable_command;
use tdm_core::v2::discovery::{BoxFuture, ExtractorBackend};
use tdm_core::v2::{
    inspect_dash_manifest, inspect_hls_manifest, normalize_ytdlp_single_json,
    read_bounded_response, DiscoveryError, DiscoveryOptions, DownloadInputController,
    MediaDiscoveryCoordinator, ResponseCategory, SourceKind, UrlSecurityPolicy,
};
use tdm_core::Database;

fn percentile_us(samples: &mut [u128], p: f64) -> f64 {
    samples.sort_unstable();
    let idx = (((samples.len().saturating_sub(1)) as f64) * p).round() as usize;
    samples[idx.min(samples.len() - 1)] as f64
}

fn synthetic_150_format_ytdlp_json() -> serde_json::Value {
    let mut formats = Vec::with_capacity(150);
    for i in 0..150u32 {
        let is_video = i % 3 != 0;
        formats.push(serde_json::json!({
            "format_id": format!("{}", 100 + i),
            "ext": if i % 2 == 0 { "mp4" } else { "webm" },
            "vcodec": if is_video { "avc1.640028" } else { "none" },
            "acodec": if is_video { "none" } else { "mp4a.40.2" },
            "width": if is_video { Some(1920u32) } else { None },
            "height": if is_video { Some(1080u32) } else { None },
            "fps": if is_video { Some(60.0) } else { None },
            "tbr": 500.0 + (i as f64) * 25.0,
            "filesize": 1_000_000u64 + (i as u64) * 100_000,
            "language": "en",
            "protocol": "https"
        }));
    }
    serde_json::json!({
        "id": "benchVid123",
        "title": "Synthetic 150-Format Benchmark Video",
        "extractor": "youtube",
        "uploader": "Benchmark Creator",
        "channel": "Benchmark Channel",
        "duration": 600.0,
        "live_status": "not_live",
        "subtitles": { "en": [{ "ext": "vtt", "name": "English" }] },
        "formats": formats
    })
}

struct FastMockExtractor {
    payload: serde_json::Value,
    delay: Duration,
    calls: Arc<AtomicUsize>,
}

impl ExtractorBackend for FastMockExtractor {
    fn extractor_name(&self) -> &'static str {
        "bench-mock"
    }
    fn extractor_version<'a>(
        &'a self,
        _cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Option<String>> {
        Box::pin(async { Some("bench-2026.04.01".to_string()) })
    }
    fn extract_single_json<'a>(
        &'a self,
        _url: &'a str,
        _cancel: &'a CancellationToken,
        _timeout: Duration,
    ) -> BoxFuture<'a, Result<serde_json::Value, DiscoveryError>> {
        let p = self.payload.clone();
        let d = self.delay;
        let c = self.calls.clone();
        Box::pin(async move {
            c.fetch_add(1, Ordering::SeqCst);
            if !d.is_zero() {
                tokio::time::sleep(d).await;
            }
            Ok(p)
        })
    }
    fn extract_playlist_json<'a>(
        &'a self,
        _url: &'a str,
        _limit: usize,
        _cancel: &'a CancellationToken,
        _timeout: Duration,
    ) -> BoxFuture<'a, Result<serde_json::Value, DiscoveryError>> {
        Box::pin(async { Ok(serde_json::json!({ "id": "PL", "entries": [] })) })
    }
}

#[tokio::test]
async fn gate38_2_phase17_local_discovery_benchmarks() {
    // 1. Local URL classification latency (2,000 iterations)
    let mut url_samples = Vec::with_capacity(2000);
    let sample_urls = [
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=RDdQw4w9WgXcQ&start_radio=1",
        "https://youtu.be/9bZkp7q19f0?t=1m30s",
        "https://www.youtube.com/watch?v=abcDEF123_-&list=PL1234567890abcdef",
        "https://cdn.example.org/hls/master.m3u8",
        "https://cdn.example.org/releases/archive.tar.gz",
    ];
    for i in 0..2000usize {
        let u = sample_urls[i % sample_urls.len()];
        let t0 = Instant::now();
        let _ = DownloadInputController::validate_and_classify(u, UrlSecurityPolicy::Production)
            .unwrap();
        url_samples.push(t0.elapsed().as_nanos());
    }
    let url_med_us = percentile_us(&mut url_samples, 0.50) / 1000.0;
    let url_p95_us = percentile_us(&mut url_samples, 0.95) / 1000.0;

    // 2. Metadata extraction & normalization latency (150-format YouTube JSON, 100 iterations)
    let yt_json = synthetic_150_format_ytdlp_json();
    let yt_input = DownloadInputController::validate_and_classify(
        "https://www.youtube.com/watch?v=benchVid123",
        UrlSecurityPolicy::Production,
    )
    .unwrap();
    let mut norm_samples = Vec::with_capacity(100);
    for _ in 0..100 {
        let t0 = Instant::now();
        let meta = normalize_ytdlp_single_json(
            &yt_json,
            &yt_input,
            Some("2026.04.01".to_string()),
            UrlSecurityPolicy::Production,
            false,
        )
        .unwrap();
        assert_eq!(meta.formats.len(), 150);
        norm_samples.push(t0.elapsed().as_micros());
    }
    let norm_med_us = percentile_us(&mut norm_samples, 0.50);
    let norm_p95_us = percentile_us(&mut norm_samples, 0.95);

    // 3. HLS manifest parse latency (500-segment VOD playlist, 100 iterations)
    let mut hls_500 = String::from(
        "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:6\n#EXT-X-PLAYLIST-TYPE:VOD\n",
    );
    for i in 0..500 {
        hls_500.push_str(&format!("#EXTINF:6.0,\nseg_{:04}.ts\n", i));
    }
    hls_500.push_str("#EXT-X-ENDLIST\n");
    let mut hls_samples = Vec::with_capacity(100);
    for _ in 0..100 {
        let t0 = Instant::now();
        let ins = inspect_hls_manifest(
            &hls_500,
            "https://cdn.example.org/hls/vod.m3u8",
            UrlSecurityPolicy::Production,
            0,
        )
        .unwrap();
        assert_eq!(ins.segment_count, 500);
        hls_samples.push(t0.elapsed().as_micros());
    }
    let hls_med_us = percentile_us(&mut hls_samples, 0.50);
    let hls_p95_us = percentile_us(&mut hls_samples, 0.95);

    // 4. DASH MPD parse latency (16 representations across video/audio, 100 iterations)
    let mut dash_xml = String::from(
        r#"<?xml version="1.0"?><MPD type="static" mediaPresentationDuration="PT10M"><Period id="p0"><AdaptationSet id="v" contentType="video" mimeType="video/mp4">"#,
    );
    for i in 0..12 {
        dash_xml.push_str(&format!(
            r#"<Representation id="v{}" bandwidth="{}" width="1920" height="1080" codecs="avc1.640028"><SegmentTemplate timescale="1000" duration="4000" media="v_{}_$Number$.m4s" startNumber="1"/></Representation>"#,
            i,
            500_000 + i * 300_000,
            i
        ));
    }
    dash_xml.push_str(r#"</AdaptationSet><AdaptationSet id="a" contentType="audio" mimeType="audio/mp4" lang="en">"#);
    for i in 0..4 {
        dash_xml.push_str(&format!(
            r#"<Representation id="a{}" bandwidth="{}" codecs="mp4a.40.2"><SegmentList timescale="1000"><SegmentURL media="a_{}_1.m4s"/><SegmentURL media="a_{}_2.m4s"/></SegmentList></Representation>"#,
            i,
            64_000 + i * 64_000,
            i,
            i
        ));
    }
    dash_xml.push_str(r#"</AdaptationSet></Period></MPD>"#);
    let mut dash_samples = Vec::with_capacity(100);
    for _ in 0..100 {
        let t0 = Instant::now();
        let ins = inspect_dash_manifest(
            &dash_xml,
            "https://cdn.example.org/dash/manifest.mpd",
            UrlSecurityPolicy::Production,
        )
        .unwrap();
        assert_eq!(ins.formats.len(), 16);
        dash_samples.push(t0.elapsed().as_micros());
    }
    let dash_med_us = percentile_us(&mut dash_samples, 0.50);
    let dash_p95_us = percentile_us(&mut dash_samples, 0.95);

    // 5 & 6. Cache v3 hit & miss latency (on-disk TempDir SQLite WAL)
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("bench_cache_v3.sqlite");
    let (db, _) = Database::open_with_options(&db_path, &MigrationOptions::default()).unwrap();
    let adb = AsyncDatabase::new(db.clone());
    let sample_json = serde_json::to_string(&yt_json).unwrap();

    let mut cache_miss_samples = Vec::with_capacity(50);
    for i in 0..50usize {
        let t0 = Instant::now();
        let res = adb
            .get_format_cache_v3(CacheV3LookupRequest {
                cache_key: format!("v3:single_video:yt:miss{:04}", i),
                expected_resource_kind: Some("single_video".to_string()),
                expected_extractor_version: Some("2026.04.01".to_string()),
                expected_options_hash: Some("opt".to_string()),
                auth_scope: "public".to_string(),
            })
            .await
            .unwrap();
        assert_eq!(res, CacheV3LookupResult::Miss);
        cache_miss_samples.push(t0.elapsed().as_micros());
    }
    let cache_miss_med_us = percentile_us(&mut cache_miss_samples, 0.50);

    // Insert 1 entry and measure 50 cache hits
    adb.set_format_cache_v3(
        CacheV3Record {
            cache_key: "v3:single_video:yt:hit0001".to_string(),
            platform: "youtube".to_string(),
            video_id: "hit0001".to_string(),
            canonical_url: "https://www.youtube.com/watch?v=hit0001".to_string(),
            metadata_json: sample_json.clone(),
            created_at: 0,
            expires_at: 0,
            last_accessed_at: 0,
            extractor_version: Some("2026.04.01".to_string()),
            resource_kind: Some("single_video".to_string()),
            auth_scope: "public".to_string(),
            discovery_options_hash: Some("opt".to_string()),
        },
        900,
    )
    .await
    .unwrap();

    let mut cache_hit_samples = Vec::with_capacity(50);
    for _ in 0..50usize {
        let t0 = Instant::now();
        let res = adb
            .get_format_cache_v3(CacheV3LookupRequest {
                cache_key: "v3:single_video:yt:hit0001".to_string(),
                expected_resource_kind: Some("single_video".to_string()),
                expected_extractor_version: Some("2026.04.01".to_string()),
                expected_options_hash: Some("opt".to_string()),
                auth_scope: "public".to_string(),
            })
            .await
            .unwrap();
        assert!(matches!(res, CacheV3LookupResult::Hit(_)));
        cache_hit_samples.push(t0.elapsed().as_micros());
    }
    let cache_hit_med_us = percentile_us(&mut cache_hit_samples, 0.50);

    // 7. Concurrent duplicate discovery coalescing (16 concurrent callers -> 1 backend call)
    let coal_calls = Arc::new(AtomicUsize::new(0));
    let coord = Arc::new(MediaDiscoveryCoordinator::with_backend(
        Arc::new(FastMockExtractor {
            payload: yt_json.clone(),
            delay: Duration::from_millis(40),
            calls: coal_calls.clone(),
        }),
        None,
    ));
    let t_coal = Instant::now();
    let mut futs = Vec::new();
    for _ in 0..16 {
        let c = coord.clone();
        futs.push(tokio::spawn(async move {
            c.discover(
                "https://www.youtube.com/watch?v=benchVid123",
                DiscoveryOptions::default(),
            )
            .await
        }));
    }
    for f in futs {
        let _ = f.await.unwrap();
    }
    let coal_ms = t_coal.elapsed().as_secs_f64() * 1000.0;
    let coal_backend_calls = coal_calls.load(Ordering::SeqCst);
    assert_eq!(coal_backend_calls, 1);

    // 8 & 9. Cancellation latency & Timeout subprocess cleanup latency
    let (prog, args) = {
        #[cfg(windows)]
        {
            (
                Path::new(r"C:\Windows\System32\PING.EXE"),
                vec!["-n".to_string(), "20".to_string(), "127.0.0.1".to_string()],
            )
        }
        #[cfg(not(windows))]
        {
            (Path::new("sleep"), vec!["20".to_string()])
        }
    };
    let cancel = CancellationToken::new();
    let cancel_bg = cancel.clone();
    let cancel_fire_time = Arc::new(std::sync::Mutex::new(Instant::now()));
    let fire_slot = cancel_fire_time.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(80)).await;
        *fire_slot.lock().unwrap() = Instant::now();
        cancel_bg.cancel();
    });
    let _ =
        spawn_bounded_cancellable_command(prog, &args, 64 * 1024, &cancel, Duration::from_secs(5))
            .await;
    let cancel_latency_ms = cancel_fire_time.lock().unwrap().elapsed().as_secs_f64() * 1000.0;

    let no_cancel = CancellationToken::new();
    let t_to = Instant::now();
    let _ = spawn_bounded_cancellable_command(
        prog,
        &args,
        64 * 1024,
        &no_cancel,
        Duration::from_millis(120),
    )
    .await;
    let timeout_cleanup_overhead_ms = (t_to.elapsed().as_secs_f64() * 1000.0 - 120.0).max(0.0);

    // 10. Peak memory bound verification on bounded response (exact 64 KiB cap)
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let body_64k = vec![b'B'; 65_536];
    let body_clone = body_64k.clone();
    let srv = tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut req = [0u8; 512];
            let _ = sock.read(&mut req).await;
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body_clone.len()
            );
            let _ = sock.write_all(hdr.as_bytes()).await;
            let _ = sock.write_all(&body_clone).await;
            let _ = sock.shutdown().await;
        }
    });
    let resp = reqwest::Client::new()
        .get(format!("http://127.0.0.1:{}/64k", port))
        .send()
        .await
        .unwrap();
    let bounded = read_bounded_response(
        resp,
        ResponseCategory::Custom(65_536),
        &CancellationToken::new(),
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    let _ = srv.await;
    assert_eq!(bounded.peak_buffer_bytes, 65_536);

    // 11. Cache database storage growth (50 -> 520 inserts bounded at MAX_CACHE_ENTRIES=500)
    let small_payload = r#"{"title":"Sample","formats":[{"id":"137"}]}"#.to_string();
    for i in 0..520usize {
        db.set_format_cache_v3(
            &CacheV3Record {
                cache_key: format!("v3:single_video:yt:grow{:04}", i),
                platform: "youtube".to_string(),
                video_id: format!("grow{:04}", i),
                canonical_url: format!("https://www.youtube.com/watch?v=grow{:07}", i),
                metadata_json: small_payload.clone(),
                created_at: 0,
                expires_at: 0,
                last_accessed_at: 0,
                extractor_version: Some("2026.04.01".to_string()),
                resource_kind: Some("single_video".to_string()),
                auth_scope: "public".to_string(),
                discovery_options_hash: Some("opt".to_string()),
            },
            900,
        )
        .unwrap();
    }
    let final_cache_rows = db.format_cache_count().unwrap();
    assert_eq!(
        final_cache_rows, 500,
        "LRU cap must hold at MAX_CACHE_ENTRIES=500"
    );
    let db_size_bytes = std::fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
    let wal_size_bytes = std::fs::metadata(format!("{}-wal", db_path.display()))
        .map(|m| m.len())
        .unwrap_or(0);

    // 12. Source-classification accuracy corpus (25 deterministic URLs -> 25/25)
    let corpus: [(&str, Option<SourceKind>); 25] = [
        (
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            Some(SourceKind::SingleMedia),
        ),
        (
            "https://youtu.be/dQw4w9WgXcQ",
            Some(SourceKind::SingleMedia),
        ),
        (
            "https://www.youtube.com/shorts/aqz-KE-bpKQ",
            Some(SourceKind::SingleMedia),
        ),
        (
            "https://www.youtube.com/live/jfKfPfyJRdk",
            Some(SourceKind::SingleMedia),
        ),
        (
            "https://m.youtube.com/watch?v=9bZkp7q19f0",
            Some(SourceKind::SingleMedia),
        ),
        (
            "https://www.youtube.com/playlist?list=PL1234567890abcdef",
            Some(SourceKind::Playlist),
        ),
        (
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=RDdQw4w9WgXcQ",
            Some(SourceKind::DynamicMixRadio),
        ),
        (
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=RDAMVMdQw4w9WgXcQ&start_radio=1",
            Some(SourceKind::DynamicMixRadio),
        ),
        (
            "https://www.youtube.com/playlist?list=RDMMdQw4w9WgXcQ",
            Some(SourceKind::DynamicMixRadio),
        ),
        (
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PL1234567890abcdef",
            Some(SourceKind::SingleMedia),
        ),
        (
            "https://cdn.example.org/hls/master.m3u8",
            Some(SourceKind::Hls),
        ),
        (
            "https://cdn.example.org/dash/stream.mpd",
            Some(SourceKind::Dash),
        ),
        (
            "https://cdn.example.org/files/installer.exe",
            Some(SourceKind::DirectHttp),
        ),
        (
            "https://cdn.example.org/files/video.mp4",
            Some(SourceKind::DirectHttp),
        ),
        ("https://vimeo.com/123456789", Some(SourceKind::SingleMedia)),
        (
            "https://x.com/user/status/123456789012345",
            Some(SourceKind::SingleMedia),
        ),
        (
            "https://www.tiktok.com/@user/video/7123456789012345678",
            Some(SourceKind::SingleMedia),
        ),
        ("https://www.youtube.com/watch?v=bad", None),
        ("javascript:alert(1)", None),
        ("file:///C:/Windows/win.ini", None),
        ("data:text/plain,hello", None),
        ("http://127.0.0.1:8080/local", None),
        ("http://169.254.169.254/latest/meta-data/", None),
        ("http://10.0.0.1/private", None),
        ("https://user:pass@example.org/secret.mp4", None),
    ];
    let mut correct = 0usize;
    for (url, expected) in corpus {
        let actual =
            DownloadInputController::validate_and_classify(url, UrlSecurityPolicy::Production)
                .ok()
                .map(|v| v.preliminary_kind);
        if actual == expected {
            correct += 1;
        }
    }
    assert_eq!(correct, 25);

    println!(
        "G38_2_BENCHMARKS:\n\
         1_URL_CLASSIFY_MED_US={:.2} P95_US={:.2}\n\
         2_YTDLP_150FMT_NORM_MED_US={:.1} P95_US={:.1}\n\
         3_HLS_500SEG_PARSE_MED_US={:.1} P95_US={:.1}\n\
         4_DASH_16REP_PARSE_MED_US={:.1} P95_US={:.1}\n\
         5_CACHE_V3_HIT_MED_US={:.1}\n\
         6_CACHE_V3_MISS_MED_US={:.1}\n\
         7_CONCURRENT_DUP_16X_MS={:.2} BACKEND_CALLS={}\n\
         8_SUBPROC_CANCEL_LATENCY_MS={:.2}\n\
         9_SUBPROC_TIMEOUT_CLEANUP_OVERHEAD_MS={:.2}\n\
         10_PEAK_BOUNDED_MEM_BYTES={}\n\
         11_CACHE_500_ROWS={} DB_BYTES={} WAL_BYTES={}\n\
         12_CLASSIFY_ACCURACY={}/25",
        url_med_us,
        url_p95_us,
        norm_med_us,
        norm_p95_us,
        hls_med_us,
        hls_p95_us,
        dash_med_us,
        dash_p95_us,
        cache_hit_med_us,
        cache_miss_med_us,
        coal_ms,
        coal_backend_calls,
        cancel_latency_ms,
        timeout_cleanup_overhead_ms,
        bounded.peak_buffer_bytes,
        final_cache_rows,
        db_size_bytes,
        wal_size_bytes,
        correct,
    );
}
