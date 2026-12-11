//! Gate 38.2 — HLS/DASH Manifest Detection & Live-Stream Classification Test Suite
//! Covers STR-01..STR-10 and LIVE-01..LIVE-06 using isolated synthetic fixtures and loopback servers.

use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use tdm_core::v2::discovery::{BoxFuture, ExtractorBackend};
use tdm_core::v2::{
    classify_ytdlp_live_status, inspect_dash_manifest, inspect_hls_manifest, DashPresentationKind,
    DashSegmentationMode, DiscoveryError, DiscoveryErrorCode, DiscoveryOptions, DiscoveryStatus,
    HlsPlaylistKind, LiveStatus, ManifestInspectError, MediaDiscoveryCoordinator,
    MediaResourceKind, ResumeCapability, UrlSecurityPolicy, MAX_HLS_MANIFEST_BYTES,
    MAX_MANIFEST_NESTED_DEPTH,
};

async fn spawn_static_http_server(
    routes: Vec<(String, String, Vec<u8>)>,
) -> (u16, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let routes = Arc::new(routes);
    let handle = tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let routes = routes.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                if let Some((_, ct, body)) = routes.iter().find(|(p, _, _)| p == path) {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        ct,
                        body.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(body).await;
                } else {
                    let _ = sock
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                }
                let _ = sock.shutdown().await;
            });
        }
    });
    (port, handle)
}

// ============================================================================
// STR-01 .. STR-10
// ============================================================================

#[test]
fn str_01_hls_master_manifest_variants_audio_and_subtitles() {
    let manifest = r#"#EXTM3U
#EXT-X-VERSION:6
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud-aac",NAME="English",LANGUAGE="en",DEFAULT=YES,URI="audio/en.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud-aac",NAME="Japanese",LANGUAGE="ja",DEFAULT=NO,URI="audio/ja.m3u8"
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="subs",NAME="English CC",LANGUAGE="en",DEFAULT=YES,URI="subs/en.m3u8"
#EXT-X-STREAM-INF:BANDWIDTH=1200000,RESOLUTION=1280x720,CODECS="avc1.4d401f,mp4a.40.2",AUDIO="aud-aac",SUBTITLES="subs"
v720/index.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=4500000,RESOLUTION=1920x1080,CODECS="avc1.640028,mp4a.40.2",AUDIO="aud-aac",SUBTITLES="subs"
v1080/index.m3u8
"#;

    let res = inspect_hls_manifest(
        manifest,
        "https://cdn.example.org/hls/master.m3u8",
        UrlSecurityPolicy::Production,
        0,
    )
    .unwrap();
    assert_eq!(res.kind, HlsPlaylistKind::Master);
    assert_eq!(res.variant_count, 2);
    assert_eq!(res.audio_rendition_count, 2);
    assert_eq!(res.subtitle_rendition_count, 1);
    assert_eq!(res.subtitles[0].language, "en");
    assert_eq!(res.formats.len(), 4); // 2 video variants + 2 audio renditions
                                      // Stable format IDs (NOT fragile `hls_1` / `hls_2`)
    assert!(res.formats[0]
        .format_id
        .starts_with("hls_1280x720_bw1200000_"));
    assert!(res.formats[1]
        .format_id
        .starts_with("hls_1920x1080_bw4500000_"));
    assert!(res
        .formats
        .iter()
        .any(|f| !f.has_video && f.has_audio && f.audio_language.as_deref() == Some("ja")));
}

#[test]
fn str_02_hls_media_playlist_vod() {
    let manifest = r#"#EXTM3U
#EXT-X-VERSION:3
#EXT-X-TARGETDURATION:6
#EXT-X-PLAYLIST-TYPE:VOD
#EXT-X-KEY:METHOD=AES-128,URI="https://cdn.example.org/hls/key.bin"
#EXTINF:6.0,
seg0.ts
#EXTINF:5.5,
seg1.ts
#EXT-X-ENDLIST
"#;

    let res = inspect_hls_manifest(
        manifest,
        "https://cdn.example.org/hls/vod.m3u8",
        UrlSecurityPolicy::Production,
        0,
    )
    .unwrap();
    assert_eq!(res.kind, HlsPlaylistKind::MediaVod);
    assert_eq!(res.live_status, LiveStatus::Vod);
    assert_eq!(res.resume_capability, ResumeCapability::SegmentCheckpoint);
    assert_eq!(res.segment_count, 2);
    assert!(res.encrypted_aes128);
    assert!((res.total_duration_secs.unwrap() - 11.5).abs() < 0.01);
}

#[test]
fn str_03_hls_live_and_event_playlists() {
    let event_manifest = r#"#EXTM3U
#EXT-X-TARGETDURATION:4
#EXT-X-PLAYLIST-TYPE:EVENT
#EXTINF:4.0,
ev0.ts
#EXTINF:4.0,
ev1.ts
"#;
    let ev = inspect_hls_manifest(
        event_manifest,
        "https://cdn.example.org/hls/event.m3u8",
        UrlSecurityPolicy::Production,
        0,
    )
    .unwrap();
    assert_eq!(ev.kind, HlsPlaylistKind::MediaEvent);
    assert_eq!(ev.live_status, LiveStatus::LiveNow);
    assert_eq!(ev.resume_capability, ResumeCapability::RestartOnly);
    assert!(ev.total_duration_secs.is_none());

    let live_manifest = r#"#EXTM3U
#EXT-X-TARGETDURATION:4
#EXT-X-MEDIA-SEQUENCE:9821
#EXTINF:4.0,
live_9821.ts
#EXTINF:4.0,
live_9822.ts
"#;
    let live = inspect_hls_manifest(
        live_manifest,
        "https://cdn.example.org/hls/live.m3u8",
        UrlSecurityPolicy::Production,
        0,
    )
    .unwrap();
    assert_eq!(live.kind, HlsPlaylistKind::MediaLive);
    assert_eq!(live.live_status, LiveStatus::LiveNow);
    assert_eq!(live.resume_capability, ResumeCapability::NotSupported);
}

#[test]
fn str_04_and_str_06_dash_static_mpd_with_video_audio_and_subtitles() {
    let mpd = r#"<?xml version="1.0" encoding="UTF-8"?>
<MPD type="static" mediaPresentationDuration="PT2M30S" minBufferTime="PT2S">
  <Period id="p0">
    <AdaptationSet id="v0" contentType="video" mimeType="video/mp4">
      <Representation id="137" bandwidth="3500000" width="1920" height="1080" codecs="avc1.640028">
        <SegmentTemplate timescale="1000" duration="4000" initialization="v_$RepresentationID$_init.m4s" media="v_$RepresentationID$_$Number$.m4s" startNumber="1"/>
      </Representation>
    </AdaptationSet>
    <AdaptationSet id="a0" contentType="audio" mimeType="audio/mp4" lang="en">
      <Representation id="140" bandwidth="128000" codecs="mp4a.40.2">
        <SegmentList timescale="1000">
          <Initialization sourceURL="a_init.m4s"/>
          <SegmentURL media="a_1.m4s"/>
          <SegmentURL media="a_2.m4s"/>
        </SegmentList>
      </Representation>
    </AdaptationSet>
    <AdaptationSet id="t0" contentType="text" mimeType="text/vtt" lang="en"/>
  </Period>
</MPD>"#;

    let res = inspect_dash_manifest(
        mpd,
        "https://cdn.example.org/dash/manifest.mpd",
        UrlSecurityPolicy::Production,
    )
    .unwrap();
    assert_eq!(res.kind, DashPresentationKind::Static);
    assert_eq!(res.live_status, LiveStatus::Vod);
    assert_eq!(res.resume_capability, ResumeCapability::SegmentCheckpoint);
    assert_eq!(res.video_representation_count, 1);
    assert_eq!(res.audio_representation_count, 1);
    assert_eq!(res.subtitles.len(), 1);
    assert!(res
        .segmentation_modes
        .contains(&DashSegmentationMode::SegmentTemplate));
    assert!(res
        .segmentation_modes
        .contains(&DashSegmentationMode::SegmentList));
    assert!((res.duration_secs.unwrap() - 150.0).abs() < 0.01);

    let video_fmt = res.formats.iter().find(|f| f.has_video).unwrap();
    let audio_fmt = res.formats.iter().find(|f| f.has_audio).unwrap();
    assert_eq!(video_fmt.format_id, "dash_rep_137");
    assert!(video_fmt.requires_mux);
    assert_eq!(audio_fmt.format_id, "dash_rep_140");
    assert_eq!(audio_fmt.audio_language.as_deref(), Some("en"));
}

#[test]
fn str_05_dash_dynamic_mpd() {
    let mpd = r#"<?xml version="1.0" encoding="UTF-8"?>
<MPD type="dynamic" minBufferTime="PT2S">
  <Period id="live-p">
    <AdaptationSet id="v-live" contentType="video" mimeType="video/mp4">
      <Representation id="live_720" bandwidth="2500000" width="1280" height="720" codecs="avc1.4d401f">
        <SegmentTemplate timescale="1000" duration="2000" media="seg_$Number$.m4s" startNumber="100"/>
      </Representation>
    </AdaptationSet>
  </Period>
</MPD>"#;

    let res = inspect_dash_manifest(
        mpd,
        "https://cdn.example.org/dash/live.mpd",
        UrlSecurityPolicy::Production,
    )
    .unwrap();
    assert_eq!(res.kind, DashPresentationKind::Dynamic);
    assert_eq!(res.live_status, LiveStatus::LiveNow);
    assert_eq!(res.resume_capability, ResumeCapability::NotSupported);
}

#[test]
fn str_07_malformed_and_xxe_and_drm_manifest_rejection() {
    // 1. Not an HLS manifest despite `.m3u8` URL
    assert!(matches!(
        inspect_hls_manifest(
            "<html>not a playlist</html>",
            "https://cdn.example.org/fake.m3u8",
            UrlSecurityPolicy::Production,
            0
        ),
        Err(ManifestInspectError::Malformed(_))
    ));

    // 2. HLS SAMPLE-AES DRM rejected
    let drm_hls = "#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://drm.example.org/k\"\n#EXTINF:4,\nseg.ts\n";
    assert!(matches!(
        inspect_hls_manifest(
            drm_hls,
            "https://cdn.example.org/drm.m3u8",
            UrlSecurityPolicy::Production,
            0
        ),
        Err(ManifestInspectError::DrmProtected(_))
    ));

    // 3. DASH XML External Entity (XXE / DOCTYPE) rejected immediately
    let xxe_mpd = r#"<?xml version="1.0"?>
<!DOCTYPE foo [ <!ENTITY xxe SYSTEM "file:///C:/Windows/win.ini"> ]>
<MPD type="static"><Period><BaseURL>&xxe;</BaseURL></Period></MPD>"#;
    assert_eq!(
        inspect_dash_manifest(
            xxe_mpd,
            "https://cdn.example.org/xxe.mpd",
            UrlSecurityPolicy::Production
        ),
        Err(ManifestInspectError::XmlEntityAttackRejected)
    );

    // 4. Truncated / broken XML
    assert!(matches!(
        inspect_dash_manifest(
            "<MPD type=\"static\"><Period><AdaptationSet>",
            "https://cdn.example.org/broken.mpd",
            UrlSecurityPolicy::Production
        ),
        Err(ManifestInspectError::Malformed(_))
    ));
}

#[tokio::test]
async fn str_08_oversized_manifest_rejection() {
    let mut oversized = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:4\n");
    while oversized.len() <= MAX_HLS_MANIFEST_BYTES + 1024 {
        oversized.push_str("#EXTINF:4.0,\nsegment_padding_filename_0123456789.ts\n");
    }
    let (port, srv) = spawn_static_http_server(vec![(
        "/huge.m3u8".to_string(),
        "application/vnd.apple.mpegurl".to_string(),
        oversized.into_bytes(),
    )])
    .await;

    let coord = MediaDiscoveryCoordinator::new(None);
    let res = coord
        .discover(
            &format!("http://127.0.0.1:{}/huge.m3u8", port),
            DiscoveryOptions {
                policy: UrlSecurityPolicy::IsolatedLoopbackTest,
                allow_cache: false,
                ..Default::default()
            },
        )
        .await;
    srv.abort();

    assert_eq!(res.status, DiscoveryStatus::Failed);
    assert_eq!(
        res.error.as_ref().unwrap().code,
        DiscoveryErrorCode::ManifestOversized
    );
}

#[test]
fn str_09_unsafe_external_uri_rejection() {
    // 1. HLS variant pointing to AWS cloud metadata endpoint
    let ssrf_hls = r#"#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=1000000,RESOLUTION=640x360
http://169.254.169.254/latest/meta-data/
"#;
    assert!(matches!(
        inspect_hls_manifest(
            ssrf_hls,
            "https://cdn.example.org/master.m3u8",
            UrlSecurityPolicy::Production,
            0
        ),
        Err(ManifestInspectError::UnsafeExternalUri(_))
    ));

    // 2. HLS key URI pointing to file://
    let file_key_hls = r#"#EXTM3U
#EXT-X-TARGETDURATION:6
#EXT-X-KEY:METHOD=AES-128,URI="file:///C:/secret.key"
#EXTINF:6.0,
seg0.ts
#EXT-X-ENDLIST
"#;
    assert!(matches!(
        inspect_hls_manifest(
            file_key_hls,
            "https://cdn.example.org/vod.m3u8",
            UrlSecurityPolicy::Production,
            0
        ),
        Err(ManifestInspectError::UnsafeExternalUri(_))
    ));

    // 3. DASH BaseURL pointing to RFC 1918 private network
    let ssrf_dash = r#"<?xml version="1.0"?>
<MPD type="static">
  <BaseURL>http://10.0.0.1/internal/</BaseURL>
  <Period>
    <AdaptationSet contentType="video" mimeType="video/mp4">
      <Representation id="1" bandwidth="500000" width="640" height="360">
        <SegmentList><SegmentURL media="seg.m4s"/></SegmentList>
      </Representation>
    </AdaptationSet>
  </Period>
</MPD>"#;
    assert!(matches!(
        inspect_dash_manifest(
            ssrf_dash,
            "https://cdn.example.org/manifest.mpd",
            UrlSecurityPolicy::Production
        ),
        Err(ManifestInspectError::UnsafeExternalUri(_))
    ));
}

#[tokio::test]
async fn str_10_nested_manifest_depth_limit() {
    // Direct unit check on depth boundary
    let sample = "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\ns.ts\n#EXT-X-ENDLIST\n";
    assert_eq!(
        inspect_hls_manifest(
            sample,
            "https://cdn.example.org/deep.m3u8",
            UrlSecurityPolicy::Production,
            MAX_MANIFEST_NESTED_DEPTH + 1
        ),
        Err(ManifestInspectError::NestedDepthExceeded {
            depth: MAX_MANIFEST_NESTED_DEPTH + 1,
            max_depth: MAX_MANIFEST_NESTED_DEPTH,
        })
    );

    // Master -> Master loop over local HTTP server rejected cleanly
    let master_a = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=800000\n/master_b.m3u8\n";
    let master_b = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=800000\n/master_a.m3u8\n";
    let (port, srv) = spawn_static_http_server(vec![
        (
            "/master_a.m3u8".to_string(),
            "application/vnd.apple.mpegurl".to_string(),
            master_a.as_bytes().to_vec(),
        ),
        (
            "/master_b.m3u8".to_string(),
            "application/vnd.apple.mpegurl".to_string(),
            master_b.as_bytes().to_vec(),
        ),
    ])
    .await;

    let coord = MediaDiscoveryCoordinator::new(None);
    let res = coord
        .discover(
            &format!("http://127.0.0.1:{}/master_a.m3u8", port),
            DiscoveryOptions {
                policy: UrlSecurityPolicy::IsolatedLoopbackTest,
                allow_cache: false,
                max_nested_manifest_depth: 1,
                ..Default::default()
            },
        )
        .await;
    srv.abort();

    assert_eq!(res.status, DiscoveryStatus::Failed);
    assert_eq!(
        res.error.as_ref().unwrap().code,
        DiscoveryErrorCode::MalformedManifest
    );
}

// ============================================================================
// LIVE-01 .. LIVE-06
// ============================================================================

struct FixedJsonExtractor(serde_json::Value);

impl ExtractorBackend for FixedJsonExtractor {
    fn extractor_name(&self) -> &'static str {
        "mock-live-extractor"
    }

    fn extractor_version<'a>(
        &'a self,
        _cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Option<String>> {
        Box::pin(async { Some("mock-live-1.0".to_string()) })
    }

    fn extract_single_json<'a>(
        &'a self,
        _url: &'a str,
        _cancel: &'a CancellationToken,
        _timeout: Duration,
    ) -> BoxFuture<'a, Result<serde_json::Value, DiscoveryError>> {
        let val = self.0.clone();
        Box::pin(async move { Ok(val) })
    }

    fn extract_playlist_json<'a>(
        &'a self,
        _url: &'a str,
        _limit: usize,
        _cancel: &'a CancellationToken,
        _timeout: Duration,
    ) -> BoxFuture<'a, Result<serde_json::Value, DiscoveryError>> {
        let val = self.0.clone();
        Box::pin(async move { Ok(val) })
    }
}

#[tokio::test]
async fn live_01_to_live_06_all_states_and_resume_honesty() {
    // LIVE-01: LIVE_NOW
    let live_now_json = serde_json::json!({
        "id": "jfKfPfyJRdk",
        "title": "Live Radio Stream",
        "extractor": "youtube",
        "live_status": "is_live",
        "is_live": true,
        "formats": [{ "format_id": "96", "ext": "mp4", "vcodec": "avc1", "acodec": "mp4a", "height": 1080, "protocol": "m3u8_native" }]
    });
    let coord_live = MediaDiscoveryCoordinator::with_backend(
        Arc::new(FixedJsonExtractor(live_now_json.clone())),
        None,
    );
    let r_live = coord_live
        .discover(
            "https://www.youtube.com/live/jfKfPfyJRdk",
            DiscoveryOptions::default(),
        )
        .await;
    assert_eq!(r_live.status, DiscoveryStatus::Ready);
    assert_eq!(r_live.resource_kind, MediaResourceKind::LiveStream);
    assert_eq!(r_live.live_status, LiveStatus::LiveNow);
    // LIVE-06: NEVER promise ByteExactRange for live streams!
    assert_ne!(
        r_live.capabilities.resume_capability,
        ResumeCapability::ByteExactRange
    );
    assert_eq!(
        r_live.capabilities.resume_capability,
        ResumeCapability::NotSupported
    );

    // LIVE-02: UPCOMING (scheduled broadcast — never auto-starts recording!)
    let upcoming_json = serde_json::json!({
        "id": "upComIng123",
        "title": "Scheduled Keynote",
        "extractor": "youtube",
        "live_status": "is_upcoming",
        "release_timestamp": 1900000000,
        "formats": []
    });
    let coord_up =
        MediaDiscoveryCoordinator::with_backend(Arc::new(FixedJsonExtractor(upcoming_json)), None);
    let r_up = coord_up
        .discover(
            "https://www.youtube.com/live/upComIng123",
            DiscoveryOptions::default(),
        )
        .await;
    assert_eq!(r_up.live_status, LiveStatus::Upcoming);
    assert_eq!(r_up.resource_kind, MediaResourceKind::LiveStream);
    assert!(!r_up.capabilities.can_download_directly);
    assert_eq!(
        r_up.capabilities.resume_capability,
        ResumeCapability::NotSupported
    );

    // LIVE-03: ENDED (with recording available AND without recording available)
    let ended_with_vod = classify_ytdlp_live_status(&serde_json::json!({
        "live_status": "was_live",
        "was_live": true,
        "formats": [{ "format_id": "22" }]
    }));
    assert_eq!(ended_with_vod.status, LiveStatus::Ended);
    assert_eq!(ended_with_vod.recording_available, Some(true));
    assert_eq!(
        ended_with_vod.resume_capability,
        ResumeCapability::SegmentCheckpoint
    );

    let ended_no_vod = classify_ytdlp_live_status(&serde_json::json!({
        "live_status": "was_live",
        "was_live": true,
        "formats": []
    }));
    assert_eq!(ended_no_vod.status, LiveStatus::Ended);
    assert_eq!(ended_no_vod.recording_available, Some(false));
    assert_eq!(
        ended_no_vod.resume_capability,
        ResumeCapability::NotSupported
    );

    // LIVE-04: VOD (even when accessed via `/live/<id>` URL after broadcast finished!)
    let vod_json = serde_json::json!({
        "id": "jfKfPfyJRdk",
        "title": "Archived VOD",
        "extractor": "youtube",
        "live_status": "not_live",
        "is_live": false,
        "formats": [{ "format_id": "137", "ext": "mp4", "vcodec": "avc1", "acodec": "none", "height": 1080 }]
    });
    let coord_vod =
        MediaDiscoveryCoordinator::with_backend(Arc::new(FixedJsonExtractor(vod_json)), None);
    let r_vod = coord_vod
        .discover(
            "https://www.youtube.com/live/jfKfPfyJRdk",
            DiscoveryOptions::default(),
        )
        .await;
    assert_eq!(r_vod.live_status, LiveStatus::Vod);
    assert_eq!(r_vod.resource_kind, MediaResourceKind::SingleVideo);
    assert!(r_vod.capabilities.can_download_directly);

    // LIVE-05: UNKNOWN (absent live metadata must preserve Unknown, never guess LiveNow!)
    let unknown = classify_ytdlp_live_status(&serde_json::json!({
        "id": "unknown1234",
        "title": "Generic Clip"
    }));
    assert_eq!(unknown.status, LiveStatus::Unknown);
    assert_eq!(unknown.resume_capability, ResumeCapability::RestartOnly);
    assert_ne!(unknown.resume_capability, ResumeCapability::ByteExactRange);
}
