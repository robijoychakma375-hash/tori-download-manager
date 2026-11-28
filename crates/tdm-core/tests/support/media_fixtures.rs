//! Synthetic Media Fixture Generator (Gate 38.6 Test Support).
//!
//! Generates small, self-contained synthetic media files (H.264, VP9, AAC, MP3, Opus, FLAC)
//! using bundled FFmpeg, providing deterministic, network-free test fixtures.

use std::path::{Path, PathBuf};
use std::process::Command;
use tracing::info;

/// Locates the bundled FFmpeg executable in the workspace.
pub fn find_bundled_ffmpeg() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    // Try relative to workspace root (two levels up from crates/tdm-core)
    let candidate = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .map(|root| root.join("resources").join("bin").join("ffmpeg.exe"))
        .unwrap_or_else(|| PathBuf::from("resources/bin/ffmpeg.exe"));

    if candidate.exists() {
        return candidate;
    }
    // Fallback to local resources/bin/ffmpeg.exe
    PathBuf::from("resources/bin/ffmpeg.exe")
}

/// Locates the bundled FFprobe executable in the workspace.
pub fn find_bundled_ffprobe() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let candidate = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .map(|root| root.join("resources").join("bin").join("ffprobe.exe"))
        .unwrap_or_else(|| PathBuf::from("resources/bin/ffprobe.exe"));

    if candidate.exists() {
        return candidate;
    }
    PathBuf::from("resources/bin/ffprobe.exe")
}

/// Generates a 2-second synthetic H.264 video clip (without audio).
pub fn create_synthetic_h264_video(dir: &Path, filename: &str) -> PathBuf {
    let out = dir.join(filename);
    if out.exists() {
        return out;
    }
    let ffmpeg = find_bundled_ffmpeg();
    let status = Command::new(&ffmpeg)
        .args([
            "-y",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=320x240:rate=25",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-an",
            out.to_str().unwrap(),
        ])
        .output()
        .expect("Failed to execute FFmpeg to generate synthetic H.264 video");

    assert!(
        status.status.success(),
        "FFmpeg failed creating H.264 video: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    out
}

/// Generates a 2-second synthetic VP9 video clip (without audio).
pub fn create_synthetic_vp9_video(dir: &Path, filename: &str) -> PathBuf {
    let out = dir.join(filename);
    if out.exists() {
        return out;
    }
    let ffmpeg = find_bundled_ffmpeg();
    let status = Command::new(&ffmpeg)
        .args([
            "-y",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=320x240:rate=25",
            "-c:v",
            "libvpx-vp9",
            "-b:v",
            "200k",
            "-an",
            out.to_str().unwrap(),
        ])
        .output()
        .expect("Failed to execute FFmpeg to generate synthetic VP9 video");

    assert!(
        status.status.success(),
        "FFmpeg failed creating VP9 video: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    out
}

/// Generates a 2-second synthetic AAC audio clip.
pub fn create_synthetic_aac_audio(dir: &Path, filename: &str) -> PathBuf {
    let out = dir.join(filename);
    if out.exists() {
        return out;
    }
    let ffmpeg = find_bundled_ffmpeg();
    let status = Command::new(&ffmpeg)
        .args([
            "-y",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=1000:duration=2",
            "-c:a",
            "aac",
            "-b:a",
            "128k",
            "-vn",
            out.to_str().unwrap(),
        ])
        .output()
        .expect("Failed to execute FFmpeg to generate synthetic AAC audio");

    assert!(
        status.status.success(),
        "FFmpeg failed creating AAC audio: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    out
}

/// Generates a 2-second synthetic MP3 audio clip.
pub fn create_synthetic_mp3_audio(dir: &Path, filename: &str) -> PathBuf {
    let out = dir.join(filename);
    if out.exists() {
        return out;
    }
    let ffmpeg = find_bundled_ffmpeg();
    let status = Command::new(&ffmpeg)
        .args([
            "-y",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=1000:duration=2",
            "-c:a",
            "libmp3lame",
            "-q:a",
            "2",
            "-vn",
            out.to_str().unwrap(),
        ])
        .output()
        .expect("Failed to execute FFmpeg to generate synthetic MP3 audio");

    assert!(
        status.status.success(),
        "FFmpeg failed creating MP3 audio: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    out
}

/// Generates a 2-second synthetic Opus audio clip in WebM/Ogg container.
pub fn create_synthetic_opus_audio(dir: &Path, filename: &str) -> PathBuf {
    let out = dir.join(filename);
    if out.exists() {
        return out;
    }
    let ffmpeg = find_bundled_ffmpeg();
    let status = Command::new(&ffmpeg)
        .args([
            "-y",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=1000:duration=2",
            "-c:a",
            "libopus",
            "-b:a",
            "96k",
            "-vn",
            out.to_str().unwrap(),
        ])
        .output()
        .expect("Failed to execute FFmpeg to generate synthetic Opus audio");

    assert!(
        status.status.success(),
        "FFmpeg failed creating Opus audio: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    out
}

/// Generates a 2-second synthetic FLAC audio clip.
pub fn create_synthetic_flac_audio(dir: &Path, filename: &str) -> PathBuf {
    let out = dir.join(filename);
    if out.exists() {
        return out;
    }
    let ffmpeg = find_bundled_ffmpeg();
    let status = Command::new(&ffmpeg)
        .args([
            "-y",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=1000:duration=2",
            "-c:a",
            "flac",
            "-vn",
            out.to_str().unwrap(),
        ])
        .output()
        .expect("Failed to execute FFmpeg to generate synthetic FLAC audio");

    assert!(
        status.status.success(),
        "FFmpeg failed creating FLAC audio: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    out
}

/// Generates a 2-second combined MP4 file (H.264 + AAC).
pub fn create_synthetic_mp4_combo(dir: &Path, filename: &str) -> PathBuf {
    let out = dir.join(filename);
    if out.exists() {
        return out;
    }
    let ffmpeg = find_bundled_ffmpeg();
    let status = Command::new(&ffmpeg)
        .args([
            "-y",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=320x240:rate=25",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=1000:duration=2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "128k",
            out.to_str().unwrap(),
        ])
        .output()
        .expect("Failed to execute FFmpeg to generate synthetic MP4 combo");

    assert!(
        status.status.success(),
        "FFmpeg failed creating MP4 combo: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    out
}
