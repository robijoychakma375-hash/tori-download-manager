//! Synthetic Media Fixture Generator (Gate 38.6 Test Support).
//!
//! Generates small, self-contained synthetic media files (H.264, VP9, AAC, MP3, Opus, FLAC)
//! using bundled FFmpeg, providing deterministic, network-free test fixtures.

use std::path::{Path, PathBuf};
use std::process::Command;
use tdm_core::tools::{global_tool_coordinator, resolve_global_tool_path, ToolId};
use tracing::info;

fn find_test_media_tool(tool: ToolId, explicit_env_var: &str) -> PathBuf {
    let exe_name = tool.exe_name();

    if let Some(dir_os) = std::env::var_os("TORI_TEST_TOOLS_DIR") {
        let dir = PathBuf::from(dir_os);
        if dir.is_dir() {
            global_tool_coordinator().set_bundled_override_dir(Some(dir.clone()));
            for cand in [dir.join(exe_name), dir.join("bin").join(exe_name)] {
                if cand.exists() && cand.is_file() {
                    return cand;
                }
            }
        }
    }

    if let Some(explicit_os) = std::env::var_os(explicit_env_var) {
        let p = PathBuf::from(explicit_os);
        if p.exists() && p.is_file() {
            return p;
        }
    }

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let candidate = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .map(|root| root.join("resources").join("bin").join(exe_name))
        .unwrap_or_else(|| PathBuf::from("resources/bin").join(exe_name));

    if candidate.exists() && candidate.is_file() {
        return candidate;
    }

    if let Some(resolved) = resolve_global_tool_path(tool) {
        if resolved.exists() && resolved.is_file() {
            return resolved;
        }
    }

    PathBuf::from("resources/bin").join(exe_name)
}

/// Locates the bundled or configured FFmpeg executable for isolated E2E tests.
pub fn find_bundled_ffmpeg() -> PathBuf {
    find_test_media_tool(ToolId::Ffmpeg, "TORI_TEST_FFMPEG_PATH")
}

/// Locates the bundled or configured FFprobe executable for isolated E2E tests.
pub fn find_bundled_ffprobe() -> PathBuf {
    find_test_media_tool(ToolId::Ffprobe, "TORI_TEST_FFPROBE_PATH")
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
