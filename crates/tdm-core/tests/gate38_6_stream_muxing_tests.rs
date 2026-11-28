//! Gate 38.6 Stream Remuxing Test Matrix (MUX-01..12).
//!
//! Tests strict shell-free FFmpeg stream copy and remuxing into MP4, WebM, MKV, TS,
//! video-only streams, and error handling for missing inputs or cancellation.

mod support;

use std::fs;
use std::time::Duration;
use tempfile::tempdir;
use tokio_util::sync::CancellationToken;

use support::media_fixtures::*;
use tdm_core::v2::format::OutputContainer;
use tdm_core::v2::processing::mux::{RemuxSpec, StreamMuxer};
use tdm_core::v2::processing::probe::FFprobeVerifier;

#[tokio::test]
async fn test_mux_01_remux_h264_aac_to_mp4_faststart() {
    let dir = tempdir().expect("tempdir failed");
    let video = create_synthetic_h264_video(dir.path(), "v_h264.mp4");
    let audio = create_synthetic_aac_audio(dir.path(), "a_aac.m4a");
    let out = dir.path().join("muxed_faststart.mp4");

    let muxer = StreamMuxer::new(find_bundled_ffmpeg());
    let spec = RemuxSpec {
        video_path: video,
        audio_path: Some(audio),
        output_container: OutputContainer::Mp4,
        output_path: out.clone(),
        video_only: false,
    };

    let cancel = CancellationToken::new();
    let res = muxer.remux(&spec, &cancel, None, |_| {}).await;
    assert!(res.is_ok(), "Remuxing to MP4 should succeed: {:?}", res);
    assert!(out.exists());
    assert!(fs::metadata(&out).unwrap().len() > 1024);

    // Verify with FFprobe
    let verifier = FFprobeVerifier::new(find_bundled_ffprobe());
    let probe = verifier
        .probe(&out, &cancel, None)
        .await
        .expect("Probe failed");
    assert!(probe.has_video_stream(), "Must contain video stream");
    assert!(probe.has_audio_stream(), "Must contain audio stream");
    assert!(probe.verify_container(&OutputContainer::Mp4).is_ok());
}

#[tokio::test]
async fn test_mux_02_remux_vp9_opus_to_webm() {
    let dir = tempdir().expect("tempdir failed");
    let video = create_synthetic_vp9_video(dir.path(), "v_vp9.webm");
    let audio = create_synthetic_opus_audio(dir.path(), "a_opus.opus");
    let out = dir.path().join("muxed.webm");

    let muxer = StreamMuxer::new(find_bundled_ffmpeg());
    let spec = RemuxSpec {
        video_path: video,
        audio_path: Some(audio),
        output_container: OutputContainer::Webm,
        output_path: out.clone(),
        video_only: false,
    };

    let cancel = CancellationToken::new();
    let res = muxer.remux(&spec, &cancel, None, |_| {}).await;
    assert!(res.is_ok(), "Remuxing to WebM should succeed: {:?}", res);
    assert!(out.exists());

    let verifier = FFprobeVerifier::new(find_bundled_ffprobe());
    let probe = verifier
        .probe(&out, &cancel, None)
        .await
        .expect("Probe failed");
    assert!(probe.has_video_stream());
    assert!(probe.has_audio_stream());
    assert!(probe.verify_container(&OutputContainer::Webm).is_ok());
}

#[tokio::test]
async fn test_mux_03_remux_h264_opus_to_mkv() {
    let dir = tempdir().expect("tempdir failed");
    let video = create_synthetic_h264_video(dir.path(), "v_h264.mp4");
    let audio = create_synthetic_opus_audio(dir.path(), "a_opus.opus");
    let out = dir.path().join("muxed.mkv");

    let muxer = StreamMuxer::new(find_bundled_ffmpeg());
    let spec = RemuxSpec {
        video_path: video,
        audio_path: Some(audio),
        output_container: OutputContainer::Mkv,
        output_path: out.clone(),
        video_only: false,
    };

    let cancel = CancellationToken::new();
    let res = muxer.remux(&spec, &cancel, None, |_| {}).await;
    assert!(res.is_ok(), "Remuxing to MKV should succeed: {:?}", res);
    assert!(out.exists());

    let verifier = FFprobeVerifier::new(find_bundled_ffprobe());
    let probe = verifier
        .probe(&out, &cancel, None)
        .await
        .expect("Probe failed");
    assert!(probe.has_video_stream());
    assert!(probe.has_audio_stream());
    assert!(probe.verify_container(&OutputContainer::Mkv).is_ok());
}

#[tokio::test]
async fn test_mux_04_video_only_drops_audio() {
    let dir = tempdir().expect("tempdir failed");
    let combo = create_synthetic_mp4_combo(dir.path(), "combo.mp4");
    let out = dir.path().join("video_only.mp4");

    let muxer = StreamMuxer::new(find_bundled_ffmpeg());
    let spec = RemuxSpec {
        video_path: combo,
        audio_path: None,
        output_container: OutputContainer::Mp4,
        output_path: out.clone(),
        video_only: true,
    };

    let cancel = CancellationToken::new();
    let res = muxer.remux(&spec, &cancel, None, |_| {}).await;
    assert!(res.is_ok());
    assert!(out.exists());

    let verifier = FFprobeVerifier::new(find_bundled_ffprobe());
    let probe = verifier
        .probe(&out, &cancel, None)
        .await
        .expect("Probe failed");
    assert!(probe.has_video_stream());
    assert!(
        !probe.has_audio_stream(),
        "Video-only output must have no audio track"
    );
}

#[tokio::test]
async fn test_mux_05_stream_copy_preserves_codecs() {
    let dir = tempdir().expect("tempdir failed");
    let video = create_synthetic_h264_video(dir.path(), "v.mp4");
    let audio = create_synthetic_aac_audio(dir.path(), "a.m4a");
    let out = dir.path().join("stream_copy.mp4");

    let muxer = StreamMuxer::new(find_bundled_ffmpeg());
    let spec = RemuxSpec {
        video_path: video,
        audio_path: Some(audio),
        output_container: OutputContainer::Mp4,
        output_path: out.clone(),
        video_only: false,
    };

    let cancel = CancellationToken::new();
    let res = muxer.remux(&spec, &cancel, None, |_| {}).await;
    assert!(res.is_ok());

    let verifier = FFprobeVerifier::new(find_bundled_ffprobe());
    let probe = verifier
        .probe(&out, &cancel, None)
        .await
        .expect("Probe failed");
    let v_codec = probe.primary_video_codec().unwrap();
    let a_codec = probe.primary_audio_codec().unwrap();
    assert!(v_codec.contains("h264") || v_codec.contains("avc"));
    assert!(a_codec.contains("aac"));
}

#[tokio::test]
async fn test_mux_06_failure_when_video_missing() {
    let dir = tempdir().expect("tempdir failed");
    let non_existent = dir.path().join("does_not_exist.mp4");
    let out = dir.path().join("out.mp4");

    let muxer = StreamMuxer::new(find_bundled_ffmpeg());
    let spec = RemuxSpec {
        video_path: non_existent,
        audio_path: None,
        output_container: OutputContainer::Mp4,
        output_path: out,
        video_only: true,
    };

    let cancel = CancellationToken::new();
    let res = muxer.remux(&spec, &cancel, None, |_| {}).await;
    assert!(res.is_err());
    let err = res.unwrap_err().to_string();
    assert!(err.contains("not found"));
}

#[tokio::test]
async fn test_mux_07_failure_when_audio_missing() {
    let dir = tempdir().expect("tempdir failed");
    let video = create_synthetic_h264_video(dir.path(), "v.mp4");
    let missing_audio = dir.path().join("missing_audio.m4a");
    let out = dir.path().join("out.mp4");

    let muxer = StreamMuxer::new(find_bundled_ffmpeg());
    let spec = RemuxSpec {
        video_path: video,
        audio_path: Some(missing_audio),
        output_container: OutputContainer::Mp4,
        output_path: out,
        video_only: false,
    };

    let cancel = CancellationToken::new();
    let res = muxer.remux(&spec, &cancel, None, |_| {}).await;
    assert!(res.is_err());
    let err = res.unwrap_err().to_string();
    assert!(err.contains("Audio input file not found"));
}

#[tokio::test]
async fn test_mux_08_remux_cancellation() {
    let dir = tempdir().expect("tempdir failed");
    let video = create_synthetic_h264_video(dir.path(), "v.mp4");
    let audio = create_synthetic_aac_audio(dir.path(), "a.m4a");
    let out = dir.path().join("cancel_mux.mp4");

    let cancel = CancellationToken::new();
    cancel.cancel(); // Pre-cancelled

    let muxer = StreamMuxer::new(find_bundled_ffmpeg());
    let spec = RemuxSpec {
        video_path: video,
        audio_path: Some(audio),
        output_container: OutputContainer::Mp4,
        output_path: out.clone(),
        video_only: false,
    };

    let res = muxer.remux(&spec, &cancel, None, |_| {}).await;
    assert!(res.is_err());
    assert_eq!(res.unwrap_err(), tdm_core::v2::V2Error::ProcessingCancelled);
}

#[tokio::test]
async fn test_mux_09_remux_to_ts() {
    let dir = tempdir().expect("tempdir failed");
    let video = create_synthetic_h264_video(dir.path(), "v.mp4");
    let audio = create_synthetic_aac_audio(dir.path(), "a.m4a");
    let out = dir.path().join("muxed.ts");

    let muxer = StreamMuxer::new(find_bundled_ffmpeg());
    let spec = RemuxSpec {
        video_path: video,
        audio_path: Some(audio),
        output_container: OutputContainer::Ts,
        output_path: out.clone(),
        video_only: false,
    };

    let cancel = CancellationToken::new();
    let res = muxer.remux(&spec, &cancel, None, |_| {}).await;
    assert!(res.is_ok());
    assert!(out.exists());

    let verifier = FFprobeVerifier::new(find_bundled_ffprobe());
    let probe = verifier
        .probe(&out, &cancel, None)
        .await
        .expect("Probe failed");
    assert!(probe.verify_container(&OutputContainer::Ts).is_ok());
}

#[test]
fn test_mux_10_argument_building_dual_stream() {
    let spec = RemuxSpec {
        video_path: "C:\\v.mp4".into(),
        audio_path: Some("C:\\a.m4a".into()),
        output_container: OutputContainer::Mp4,
        output_path: "C:\\out.mp4".into(),
        video_only: false,
    };

    let args = StreamMuxer::build_arguments(&spec).unwrap();
    assert!(args.contains(&"-map".to_string()));
    assert!(args.contains(&"0:v:0".to_string()));
    assert!(args.contains(&"1:a:0".to_string()));
    assert!(args.contains(&"+faststart".to_string()));
}

#[test]
fn test_mux_11_argument_building_video_only() {
    let spec = RemuxSpec {
        video_path: "C:\\v.mp4".into(),
        audio_path: None,
        output_container: OutputContainer::Mkv,
        output_path: "C:\\out.mkv".into(),
        video_only: true,
    };

    let args = StreamMuxer::build_arguments(&spec).unwrap();
    assert!(args.contains(&"0:v:0".to_string()));
    assert!(args.contains(&"-an".to_string()));
    assert!(!args.contains(&"1:a:0".to_string()));
}

#[tokio::test]
async fn test_mux_12_nested_directory_creation() {
    let dir = tempdir().expect("tempdir failed");
    let video = create_synthetic_h264_video(dir.path(), "v.mp4");
    let audio = create_synthetic_aac_audio(dir.path(), "a.m4a");
    let nested_out = dir.path().join("sub1").join("sub2").join("out.mp4");

    let muxer = StreamMuxer::new(find_bundled_ffmpeg());
    let spec = RemuxSpec {
        video_path: video,
        audio_path: Some(audio),
        output_container: OutputContainer::Mp4,
        output_path: nested_out.clone(),
        video_only: false,
    };

    let cancel = CancellationToken::new();
    let res = muxer.remux(&spec, &cancel, None, |_| {}).await;
    assert!(res.is_ok());
    assert!(nested_out.exists());
}
