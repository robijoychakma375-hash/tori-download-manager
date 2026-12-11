//! Gate 38.6 Audio Extraction Test Matrix (AUD6-01..12).
//!
//! Tests shell-free FFmpeg audio extraction and transcoding to M4A, MP3, Opus, FLAC,
//! bitrate configuration, transcoding permission gating, and error handling.

mod support;

use std::fs;
use std::time::Duration;
use tempfile::tempdir;
use tokio_util::sync::CancellationToken;

use support::media_fixtures::*;
use tdm_core::v2::catalog::AudioCodecFamily;
use tdm_core::v2::format::OutputContainer;
use tdm_core::v2::output::AudioExtractionProfile;
use tdm_core::v2::processing::audio::{AudioExtractSpec, AudioExtractor};
use tdm_core::v2::processing::probe::FFprobeVerifier;

#[tokio::test]
async fn test_aud6_01_original_audio_stream_copy() {
    let dir = tempdir().expect("tempdir failed");
    let combo = create_synthetic_mp4_combo(dir.path(), "combo.mp4");
    let out = dir.path().join("original_audio.m4a");

    let extractor = AudioExtractor::new(find_bundled_ffmpeg());
    let spec = AudioExtractSpec {
        input_path: combo,
        profile: AudioExtractionProfile::OriginalAudio,
        output_path: out.clone(),
        source_codec: Some(AudioCodecFamily::Aac),
        allow_transcode: false,
        custom_bitrate_kbps: None,
    };

    let cancel = CancellationToken::new();
    let res = extractor.extract(&spec, &cancel, None, |_| {}).await;
    assert!(res.is_ok(), "Original stream copy must succeed: {:?}", res);
    assert!(out.exists());

    let verifier = FFprobeVerifier::new(find_bundled_ffprobe());
    let probe = verifier
        .probe(&out, &cancel, None)
        .await
        .expect("Probe failed");
    assert!(!probe.has_video_stream());
    assert!(probe.has_audio_stream());
    assert!(probe.primary_audio_codec().unwrap().contains("aac"));
}

#[tokio::test]
async fn test_aud6_02_aac_stream_copy_when_already_aac() {
    let dir = tempdir().expect("tempdir failed");
    let aac_src = create_synthetic_aac_audio(dir.path(), "src.m4a");
    let out = dir.path().join("copy_aac.m4a");

    let extractor = AudioExtractor::new(find_bundled_ffmpeg());
    let spec = AudioExtractSpec {
        input_path: aac_src,
        profile: AudioExtractionProfile::M4a {
            target_bitrate_kbps: Some(192),
        },
        output_path: out.clone(),
        source_codec: Some(AudioCodecFamily::Aac),
        allow_transcode: false, // Must copy without transcoding
        custom_bitrate_kbps: None,
    };

    let cancel = CancellationToken::new();
    let res = extractor.extract(&spec, &cancel, None, |_| {}).await;
    assert!(res.is_ok());
    assert!(out.exists());
}

#[tokio::test]
async fn test_aud6_03_aac_transcode_from_opus() {
    let dir = tempdir().expect("tempdir failed");
    let opus_src = create_synthetic_opus_audio(dir.path(), "src.opus");
    let out = dir.path().join("transcoded_aac.m4a");

    let extractor = AudioExtractor::new(find_bundled_ffmpeg());
    let spec = AudioExtractSpec {
        input_path: opus_src,
        profile: AudioExtractionProfile::M4a {
            target_bitrate_kbps: Some(192),
        },
        output_path: out.clone(),
        source_codec: Some(AudioCodecFamily::Opus),
        allow_transcode: true,
        custom_bitrate_kbps: Some(192),
    };

    let cancel = CancellationToken::new();
    let res = extractor.extract(&spec, &cancel, None, |_| {}).await;
    assert!(
        res.is_ok(),
        "Transcoding Opus -> AAC must succeed: {:?}",
        res
    );
    assert!(out.exists());

    let verifier = FFprobeVerifier::new(find_bundled_ffprobe());
    let probe = verifier
        .probe(&out, &cancel, None)
        .await
        .expect("Probe failed");
    assert!(probe.primary_audio_codec().unwrap().contains("aac"));
}

#[tokio::test]
async fn test_aud6_04_mp3_conversion_vbr() {
    let dir = tempdir().expect("tempdir failed");
    let combo = create_synthetic_mp4_combo(dir.path(), "combo.mp4");
    let out = dir.path().join("out_vbr.mp3");

    let extractor = AudioExtractor::new(find_bundled_ffmpeg());
    let spec = AudioExtractSpec {
        input_path: combo,
        profile: AudioExtractionProfile::Mp3 {
            target_bitrate_kbps: 192,
        },
        output_path: out.clone(),
        source_codec: Some(AudioCodecFamily::Aac),
        allow_transcode: true,
        custom_bitrate_kbps: None, // VBR -q:a 2
    };

    let cancel = CancellationToken::new();
    let res = extractor.extract(&spec, &cancel, None, |_| {}).await;
    assert!(res.is_ok(), "MP3 VBR encoding must succeed: {:?}", res);
    assert!(out.exists());

    let verifier = FFprobeVerifier::new(find_bundled_ffprobe());
    let probe = verifier
        .probe(&out, &cancel, None)
        .await
        .expect("Probe failed");
    assert!(probe.verify_container(&OutputContainer::Mp3).is_ok());
    assert!(probe.primary_audio_codec().unwrap().contains("mp3"));
}

#[tokio::test]
async fn test_aud6_05_mp3_conversion_cbr_320k() {
    let dir = tempdir().expect("tempdir failed");
    let combo = create_synthetic_mp4_combo(dir.path(), "combo.mp4");
    let out = dir.path().join("out_320k.mp3");

    let extractor = AudioExtractor::new(find_bundled_ffmpeg());
    let spec = AudioExtractSpec {
        input_path: combo,
        profile: AudioExtractionProfile::Mp3 {
            target_bitrate_kbps: 320,
        },
        output_path: out.clone(),
        source_codec: Some(AudioCodecFamily::Aac),
        allow_transcode: true,
        custom_bitrate_kbps: Some(320),
    };

    let cancel = CancellationToken::new();
    let res = extractor.extract(&spec, &cancel, None, |_| {}).await;
    assert!(res.is_ok(), "MP3 CBR 320k encoding must succeed: {:?}", res);
    assert!(out.exists());
}

#[tokio::test]
async fn test_aud6_06_opus_extraction() {
    let dir = tempdir().expect("tempdir failed");
    let combo = create_synthetic_mp4_combo(dir.path(), "combo.mp4");
    let out = dir.path().join("out.opus");

    let extractor = AudioExtractor::new(find_bundled_ffmpeg());
    let spec = AudioExtractSpec {
        input_path: combo,
        profile: AudioExtractionProfile::Opus {
            target_bitrate_kbps: 160,
        },
        output_path: out.clone(),
        source_codec: Some(AudioCodecFamily::Aac),
        allow_transcode: true,
        custom_bitrate_kbps: Some(160),
    };

    let cancel = CancellationToken::new();
    let res = extractor.extract(&spec, &cancel, None, |_| {}).await;
    assert!(res.is_ok(), "Opus conversion must succeed: {:?}", res);
    assert!(out.exists());

    let verifier = FFprobeVerifier::new(find_bundled_ffprobe());
    let probe = verifier
        .probe(&out, &cancel, None)
        .await
        .expect("Probe failed");
    assert!(probe.primary_audio_codec().unwrap().contains("opus"));
}

#[tokio::test]
async fn test_aud6_07_flac_lossless_extraction() {
    let dir = tempdir().expect("tempdir failed");
    let combo = create_synthetic_mp4_combo(dir.path(), "combo.mp4");
    let out = dir.path().join("out.flac");

    let extractor = AudioExtractor::new(find_bundled_ffmpeg());
    let spec = AudioExtractSpec {
        input_path: combo,
        profile: AudioExtractionProfile::Flac,
        output_path: out.clone(),
        source_codec: Some(AudioCodecFamily::Aac),
        allow_transcode: true,
        custom_bitrate_kbps: None,
    };

    let cancel = CancellationToken::new();
    let res = extractor.extract(&spec, &cancel, None, |_| {}).await;
    assert!(res.is_ok(), "FLAC conversion must succeed: {:?}", res);
    assert!(out.exists());

    let verifier = FFprobeVerifier::new(find_bundled_ffprobe());
    let probe = verifier
        .probe(&out, &cancel, None)
        .await
        .expect("Probe failed");
    assert!(probe.verify_container(&OutputContainer::Flac).is_ok());
    assert!(probe.primary_audio_codec().unwrap().contains("flac"));
}

#[test]
fn test_aud6_08_rejection_when_transcode_disabled_and_codec_mismatch() {
    let spec = AudioExtractSpec {
        input_path: "input.webm".into(),
        profile: AudioExtractionProfile::Mp3 {
            target_bitrate_kbps: 192,
        },
        output_path: "out.mp3".into(),
        source_codec: Some(AudioCodecFamily::Opus),
        allow_transcode: false, // Explicitly forbidden
        custom_bitrate_kbps: None,
    };

    let res = AudioExtractor::build_arguments(&spec);
    assert!(res.is_err());
    let err = res.unwrap_err().to_string();
    assert!(err.contains("transcoding is disabled"));
}

#[tokio::test]
async fn test_aud6_09_failure_when_input_missing() {
    let dir = tempdir().expect("tempdir failed");
    let non_existent = dir.path().join("missing.mp4");
    let out = dir.path().join("out.mp3");

    let extractor = AudioExtractor::new(find_bundled_ffmpeg());
    let spec = AudioExtractSpec {
        input_path: non_existent,
        profile: AudioExtractionProfile::Mp3 {
            target_bitrate_kbps: 192,
        },
        output_path: out,
        source_codec: Some(AudioCodecFamily::Aac),
        allow_transcode: true,
        custom_bitrate_kbps: None,
    };

    let cancel = CancellationToken::new();
    let res = extractor.extract(&spec, &cancel, None, |_| {}).await;
    assert!(res.is_err());
    assert!(res.unwrap_err().to_string().contains("not found"));
}

#[tokio::test]
async fn test_aud6_10_cancellation_aborts_extraction() {
    let dir = tempdir().expect("tempdir failed");
    let combo = create_synthetic_mp4_combo(dir.path(), "combo.mp4");
    let out = dir.path().join("out_cancelled.mp3");

    let cancel = CancellationToken::new();
    cancel.cancel(); // Pre-cancelled

    let extractor = AudioExtractor::new(find_bundled_ffmpeg());
    let spec = AudioExtractSpec {
        input_path: combo,
        profile: AudioExtractionProfile::Mp3 {
            target_bitrate_kbps: 192,
        },
        output_path: out,
        source_codec: Some(AudioCodecFamily::Aac),
        allow_transcode: true,
        custom_bitrate_kbps: None,
    };

    let res = extractor.extract(&spec, &cancel, None, |_| {}).await;
    assert!(res.is_err());
    assert_eq!(res.unwrap_err(), tdm_core::v2::V2Error::ProcessingCancelled);
}

#[tokio::test]
async fn test_aud6_11_extraction_from_video_only_fails() {
    let dir = tempdir().expect("tempdir failed");
    let video_only = create_synthetic_h264_video(dir.path(), "v_only.mp4");
    let out = dir.path().join("extracted_fail.mp3");

    let extractor = AudioExtractor::new(find_bundled_ffmpeg());
    let spec = AudioExtractSpec {
        input_path: video_only,
        profile: AudioExtractionProfile::Mp3 {
            target_bitrate_kbps: 192,
        },
        output_path: out,
        source_codec: None,
        allow_transcode: true,
        custom_bitrate_kbps: None,
    };

    let cancel = CancellationToken::new();
    let res = extractor.extract(&spec, &cancel, None, |_| {}).await;
    assert!(
        res.is_err(),
        "Extracting audio from video-only file must fail"
    );
}

#[tokio::test]
async fn test_aud6_12_progress_events_emitted() {
    let dir = tempdir().expect("tempdir failed");
    let combo = create_synthetic_mp4_combo(dir.path(), "combo.mp4");
    let out = dir.path().join("out_prog.mp3");

    let extractor = AudioExtractor::new(find_bundled_ffmpeg());
    let spec = AudioExtractSpec {
        input_path: combo,
        profile: AudioExtractionProfile::Mp3 {
            target_bitrate_kbps: 192,
        },
        output_path: out,
        source_codec: Some(AudioCodecFamily::Aac),
        allow_transcode: true,
        custom_bitrate_kbps: None,
    };

    let cancel = CancellationToken::new();
    let mut received_progress = false;
    let res = extractor
        .extract(&spec, &cancel, None, |_| {
            received_progress = true;
        })
        .await;

    assert!(res.is_ok());
    assert!(received_progress, "Extraction must emit progress callbacks");
}
