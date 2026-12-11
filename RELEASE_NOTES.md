# TORI Download Manager — Release Notes

## TORI Download Manager v2.0.0 (Stable)

**Release Name:** TORI Download Manager V2.0.0 Stable
**Build Date:** 2026-12-11
**Target Platform:** Windows 10 / Windows 11 (x64 `x86_64` NSIS Installer)
**Desktop Version:** `2.0.0`
**Compatible Browser Companion:** TORI Browser Companion `v1.0.11` (Firefox signed `.xpi` and Chrome/Edge MV3 `.zip`)
**External Tools Trust:** Stage 1 Dual-Key Trust (`CDC23D8CC8DA5397` + `C3FD6626A3718E63`) with live manifest revision 2 and bundled FFmpeg / FFprobe / yt-dlp fallback

---

### What's New in V2.0.0

#### 1. TORI Download System V2 Engine & Crash-Proof Pause/Resume
- **Download System V2 Core:** Unified TaskPlanner, structured media discovery, bounded TransferEngine V2, and supervised FFmpeg/FFprobe muxing across direct HTTP, HLS, DASH, and torrent transfers.
- **Pause, Resume & Checkpoint Integrity:** Distinguishes user pause, cancellation, and transient network failures; flushes verified completed chunk boundaries before settling to `Paused` and resumes from verified disk checkpoints.
- **Content-Range & Validator Safety:** Preserves strict `Range: bytes=0-0`, `206 Content-Range`, `ETag`/`Last-Modified`, and HTTP 416 guards with safe single-stream fallback and `.tdm-part` isolation.

#### 2. Red Neon Dark Single-Theme UI & Clean First-Run Experience
- **Single Red Neon Dark Theme:** Completely replaces legacy Dark/Light theme switchers with TORI's exclusive Red Neon Dark desktop design, custom window chrome, responsive External Tools panel, and original TORI logo assets.
- **Clean-Install Default Downloads Directory:** Automatically resolves the active Windows user's real `Downloads` folder on first launch and repairs legacy placeholder paths without clobbering custom settings.
- **Additive SQLite Upgrade Migration:** Preserves existing `v1.0.x` downloads, chunk checkpoints, partial `.tdm-part` payloads, and settings via `VACUUM INTO` safety backups and transactional SQLite WAL migrations.

#### 3. Clean Windows Compatibility, Process Guard & Browser Ecosystem
- **Zero-Redistributable Static MSVC CRT Linkage:** Statically links VC++ runtime dependencies (`+crt-static`) on Windows x64 release executables so fresh Windows 10/11 installations run without preinstalled Visual C++ Redistributables.
- **Fail-Closed Win32 Process Guard (`tdm-process-guard.exe`):** Safely manages application shutdown during upgrades and uninstalls with executable-path, file-identity, user SID, creation-time, and reparse-point verification.
- **Browser Companion `v1.0.11` & Multi-Browser Native Messaging:** Full IPC/HTTP compatibility and Native Messaging registration across Microsoft Edge, Google Chrome, and Mozilla Firefox.

#### 4. Authenticode & Updater Security Disclosure
- **Windows Authenticode (`NotSigned`):** This release installer is intentionally distributed **without** a commercial Authenticode signature. Windows SmartScreen may display an Unknown Publisher warning ("More info" -> "Run anyway").
- **Tauri Ed25519 Auto-Updater (`CDC23D8CC8DA5397`):** In-app updates remain unconditionally verified by Tauri Ed25519 Minisign cryptography before installation.

---

## TORI Download Manager v1.0.1

**Release Name:** TORI Download Manager v1.0.1 (Latest Stable)
**Build Date:** 2026-11-10
**Target Platform:** Windows 10 / Windows 11 (x64)
**Desktop Version:** 1.0.1
**Browser Extension Version:** 1.0.2
**Source Baseline:** `dev/v1.0.1` (commit `48d083d`)

---

### Highlights & What's New in v1.0.1

#### 1. Close-to-Tray & System Tray Controls
- **TitleBar Close (X) Behavior:** Clicking the main window's Close button now hides the application to the Windows System Tray instead of terminating the process.
- **Background Continuity:** In-flight downloads, queue transitions, scheduler alarms, and browser integration (Local API on 6800/7070 and Native Messaging IPC) remain operational in the background.
- **System Tray Operations:** Tray menu includes **Show TORI**, **Hide TORI**, live active download counter, **Pause All**, **Resume All**, and **Exit TORI**.
- **Exit Protection:** If active downloads are running, clicking Exit triggers a native warning dialog before downloads are paused and the process cleanly shuts down.
- **Window State Separation:** Minimize (`-`) minimizes to the Windows Taskbar; Close (`X`) hides to the System Tray.

#### 2. Official Mozilla-Signed Firefox Extension (v1.0.2)
- **Officially Signed by Mozilla AMO:** Packaged as `tori-download-manager-firefox-v1.0.2.xpi` (SHA256: `520424ff38ddb1bf84152e7fd3c9bf4678ce6af1542995a6d4b58c4dc4fbb8d0`).
- Permanent installation supported in production Mozilla Firefox release channels with signature enforcement enabled.
- Developer unminified package preserved as `tori-download-manager-firefox-v1.0.2.zip` for source code inspection.

#### 3. Cross-Browser Media Detection & Generic Download Interception
- **Generic Download Capture:** Automatically intercepts ISO, ZIP, RAR, 7Z, EXE, PDF, MKV, MP4, no-extension URLs, and 302 redirects in both Firefox and Edge/Chrome.
- **Download Shelf History Preservation:** Preserves browser download shelf entries with informative status; eliminates destructive `chrome.downloads.erase()`.
- **Dangerous File Warning Respect:** Respects browser native security flags without hijacking dangerous or suspicious files.
- **Safe Offline Fallback:** If TORI Desktop is closed or unreachable, downloads proceed uninterrupted in the browser.

#### 4. Dailymotion Video Player Overlay Improvements
- **Zero Playback Hijacking:** Comprehensive event isolation (`pointerdown`, `pointerup`, `mousedown`, `mouseup`, `click`, `dblclick`) prevents the video player from pausing or seeking when clicking the TORI download trigger.
- **Transport Bar Clearance:** Positioned with a fixed `56px` bottom margin and constrained to `max-content` dimensions so player controls remain fully interactive.
- **User Acceptance Verified:** Passed 5/5 manual user QA acceptance checks on live Dailymotion streams.

#### 5. BitTorrent / Magnet Probing & Resilience
- **Probing State Emission:** Unseeded or resolving magnet links immediately emit `JobState::Probing` with status *"Connecting to peers and retrieving metadata..."* instead of stalling at 0%.
- **60-Second Metadata Timeout:** Enforces a clean 60-second resolution timeout for unseeded or network-restricted swarms, failing gracefully rather than hanging indefinitely.
- **Verified Protocol Engine:** 100% byte-for-byte piece transfer verification in local seeder/leecher unit test suites.

#### 6. Bundled Production Tooling & Licensing
- Bundles `ffmpeg.exe` (7.1-full_build), `ffprobe.exe` (7.1-full_build), `yt-dlp.exe` (2024.10.07), and multi-browser `tdm-native-host.exe`.
- Complete GNU GPLv3 license text provided in `LICENSE-GPLv3.txt`.
- Third-party notices and corresponding source checkout instructions in `LICENSE-THIRD-PARTY.txt`.

---

## TORI Download Manager v1.0.0 (Historical)

**Release Date:** 2026-11-06
**Target Platform:** Windows 10 & Windows 11 (x64)
**Binary Architecture:** x86_64-pc-windows-msvc

### Highlights in v1.0.0

1. **Multi-Segment Engine:** Up to 32 concurrent ranged connections per file with exact byte-offset tracking and crash-proof SQLite WAL checkpoints.
2. **Media Streaming Support:** Direct download and remuxing for Apple HLS (`.m3u8`) and MPEG-DASH (`.mpd`) video streams.
3. **Browser Companion:** Manifest V3 Chrome & Microsoft Edge extension with one-click media capture.
4. **Background Persistence & System Tray:** Close-to-tray mode, independent floating Download Toast, physical Working Set memory optimization.
5. **Self-Contained Installer & Secure Updates:** Offline installer with bundled runtime dependencies, Ed25519-signed auto-updater.
