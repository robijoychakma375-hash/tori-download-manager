# TORI Download Manager (TDM)

<p align="center">
  <img src="ui/src/assets/tori-logo-256.webp" alt="TORI Download Manager Logo" width="128" height="128">
</p>

<p align="center">
  <strong>A fast, resilient open-source Windows download manager and browser companion built with Rust, Tokio, and Tauri v2.</strong>
</p>

<p align="center">
  <a href="https://github.com/robijoychakma375-hash/tori-download-manager/releases/tag/v2.0.0"><img src="https://img.shields.io/github/v/release/robijoychakma375-hash/tori-download-manager?style=flat-square&color=ff3b5c" alt="Latest Release V2.0.0"></a>
  <a href="https://toridownload.xyz/"><img src="https://img.shields.io/badge/Website-toridownload.xyz-1f2937?style=flat-square" alt="Official Website"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-blue.svg?style=flat-square" alt="License: MIT or Apache-2.0"></a>
  <a href="https://github.com/robijoychakma375-hash/tori-download-manager/issues"><img src="https://img.shields.io/github/issues/robijoychakma375-hash/tori-download-manager?style=flat-square" alt="Issues"></a>
  <img src="https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011%20(x64)-0078D6?style=flat-square&logo=windows" alt="Platform: Windows 10/11 x64">
</p>

---

## Overview

**TORI Download Manager V2.0.0 Stable** is a free, open-source Windows desktop download manager engineered for transfer speed, crash-proof checkpoint recovery, and seamless browser media capture. Powered by the **Download System V2** Rust/Tokio engine and a unified **Red Neon Dark** Tauri v2 interface, TORI accelerates direct HTTP/HTTPS downloads across up to 32 parallel byte-range streams, captures and remuxes HLS/MPEG-DASH video streams, downloads torrents and magnet links, and integrates natively with **Firefox**, **Google Chrome**, and **Microsoft Edge**.

---

## What's New in V2.0.0

- **Exclusive Red Neon Dark Interface:** Unified workspace styling across the main dashboard, custom titlebar, compact Floating Download Progress Popup, Settings, External Tools Update Manager, and About modal using the original TORI logo identity.
- **Download System V2 Engine & Checkpoint Recovery:** Crash-resilient SQLite WAL chunk checkpoints, consistent pause/resume and `EngineError::Cancelled` semantics, automatic Windows user Downloads directory resolution, and strict HTTP `Content-Range` / `ETag` continuity verification.
- **Self-Contained Clean-Windows Runtime (`+crt-static`):** All Windows x64 first-party executables (`tori-download-manager.exe`, `tdm-native-host.exe`, `tdm-cli.exe`, `tdm-process-guard.exe`) use static MSVC CRT linkage and run cleanly on fresh Windows 10/11 installations with zero external Visual C++ Redistributable dependencies.
- **Hardened Win32 Process Guard (`tdm-process-guard.exe`):** Verifies executable path, file identity, user SID, PID creation time, and reparse points with verified-window graceful `WM_CLOSE` handling before upgrades or repairs, never terminating unrelated processes.
- **Responsive External Tools Update Manager:** Cryptographically verifies signed manifests and independently updates/rolls back bundled `yt-dlp`, `FFmpeg`, and `FFprobe`.

---

## Key Features

- **Multi-Segment Ranged Transfers:** Up to 32 concurrent HTTP/HTTPS byte-range connections per download with dynamic segment boundary rebalancing and verified offset resume.
- **HLS & MPEG-DASH Stream Remuxing:** Native `.m3u8` and `.mpd` manifest parsing with parallel segment fetching and lossless FFmpeg stream-copy merging.
- **BitTorrent & Magnet Links:** Integrated peer-to-peer downloading powered by `librqbit`.
- **Browser Companion v1.0.11 (Firefox, Chrome & Edge):** Officially Mozilla-signed Firefox Add-on (`.xpi`) and Chromium Manifest V3 extension (`.zip`) with `isTrusted` overlay media picker (`SEC-35-04`), scoped pairing tokens, and stdio Native Messaging (`tdm-native-host.exe`).
- **Floating Download Progress Popup:** Independent, always-on-top subwindow showing live connection throughput, segmented part bars, speed limiter tab, completion actions, and Pause/Cancel controls.
- **System Tray & Background Persistence:** Close-to-tray background execution keeps active transfers running cleanly with Win32 working set memory trimming.
- **Mandatory Ed25519 Signed Auto-Updates:** In-app updates strictly verify Minisign Ed25519 signatures (key ID `CDC23D8CC8DA5397`) before running upgrades, with active-download protection.
- **100% Self-Contained Offline Setup:** Bundles `ffmpeg.exe`, `ffprobe.exe`, `yt-dlp.exe`, `tdm-native-host.exe`, `tdm-cli.exe`, and `tdm-process-guard.exe` in one standalone NSIS installer.

---

## Screenshots

### Main Dashboard (Red Neon Dark Theme)

<p align="center">
  <img src="docs/screenshots/v2/01-main-dashboard.png" alt="TORI Download Manager V2.0.0 Main Dashboard in Red Neon Dark Theme" width="850">
</p>

### Active Downloading & Live Progress

<p align="center">
  <img src="docs/screenshots/v2/02-downloading-progress.png" alt="TORI Download Manager V2.0.0 Active Downloading and Speed Graph" width="850">
</p>

### Floating Download Progress Popup

<p align="center">
  <img src="docs/screenshots/v2/05-download-progress-popup.png" alt="TORI Download Manager V2.0.0 Floating Download Progress Popup" width="460">
</p>

### Browser Companion Media Detection Overlay

<p align="center">
  <img src="docs/screenshots/v2/06-browser-companion-overlay.png" alt="TORI Browser Companion v1.0.11 Media Detection Overlay" width="850">
</p>

### Settings — Download Engine & External Tools

<p align="center">
  <img src="docs/screenshots/v2/03-settings-download-engine.png" alt="TORI V2.0.0 Settings Download Engine" width="850">
</p>

<p align="center">
  <img src="docs/screenshots/v2/04-settings-external-tools.png" alt="TORI V2.0.0 Settings External Tools Update Manager" width="850">
</p>

### About TORI Download Manager V2.0.0

<p align="center">
  <img src="docs/screenshots/v2/07-about-v2.png" alt="TORI Download Manager Version 2.0.0 About Window" width="850">
</p>

---

## Installation & Upgrade (Windows)

### Download V2.0.0 Stable

Download directly from [GitHub Releases (`v2.0.0`)](https://github.com/robijoychakma375-hash/tori-download-manager/releases/tag/v2.0.0) or the official website [toridownload.xyz](https://toridownload.xyz/):

- **Windows x64 NSIS Installer (`115.1 MB`):**
  [TORI.Download.Manager_2.0.0_x64-setup.exe](https://github.com/robijoychakma375-hash/tori-download-manager/releases/download/v2.0.0/TORI.Download.Manager_2.0.0_x64-setup.exe)
- **Expected Installer SHA-256:**
  `dd2a8715dfcf3e606b6075834ade75a38d7d30f5b4ed8ce3c509d93f184f8150` ([`SHA256SUMS.txt`](https://github.com/robijoychakma375-hash/tori-download-manager/releases/download/v2.0.0/SHA256SUMS.txt))

Verify your downloaded installer in PowerShell before running it:

```powershell
Get-FileHash .\TORI.Download.Manager_2.0.0_x64-setup.exe -Algorithm SHA256
```

### Authenticode & Windows SmartScreen Notice

> **Important Security Transparency (`Authenticode: NotSigned`):**
> Because TORI Download Manager is completely free and open source without paid commercial code-signing certificates, the Windows NSIS installer and binaries are currently distributed **unsigned (`NotSigned`)**. Microsoft Defender SmartScreen may display an **"Unknown Publisher"** prompt on first launch. Verify the installer's SHA-256 checksum against [`SHA256SUMS.txt`](https://github.com/robijoychakma375-hash/tori-download-manager/releases/download/v2.0.0/SHA256SUMS.txt) before selecting **More info -> Run anyway**.
>
> All in-app auto-updates remain strictly protected by mandatory **Ed25519 Minisign signature verification** (`CDC23D8CC8DA5397`) verified locally before installation.

### Setup & Upgrading from v1.x

1. Run `TORI.Download.Manager_2.0.0_x64-setup.exe` (clean Windows 10/11 64-bit; no external Visual C++ Redistributable required).
2. The installer automatically:
   - Installs TORI per-user to `%LOCALAPPDATA%\TORI Download Manager`
   - Places bundled utilities in `%LOCALAPPDATA%\TORI Download Manager\bin\` (`ffmpeg.exe`, `ffprobe.exe`, `yt-dlp.exe`, `tdm-native-host.exe`, `tdm-cli.exe`, `tdm-process-guard.exe`)
   - Registers Native Messaging host manifests for Firefox, Chrome, and Microsoft Edge under `HKCU\Software\...`
   - Creates Start Menu and Desktop shortcuts
3. **Upgrading from v1.0.9 or earlier:**
   - You can upgrade either via the in-app **About / Updates -> Check for updates** flow (Ed25519 verified) or by running the V2.0.0 NSIS installer directly.
   - `tdm-process-guard.exe` safely closes running TORI instances matching the installation directory before updating binaries.
   - Your existing SQLite download history (`%APPDATA%\tori-download-manager\tdm_storage.sqlite`), incomplete `.tdm-part` transfers, and settings are migrated automatically. Legacy multi-theme preferences migrate cleanly to the unified Red Neon Dark interface.

---

## Browser Companion Setup (v1.0.11 — Firefox, Chrome & Edge)

Companion **v1.0.11** supports Mozilla Firefox, Google Chrome, and Microsoft Edge via stdio Native Messaging (`tdm-native-host.exe`):

- **Mozilla Firefox (Officially Signed `.xpi`):**
  1. Install directly from [toridownload.xyz](https://toridownload.xyz/#extension) or download [`tori-companion-v1.0.11-firefox-signed.xpi`](https://github.com/robijoychakma375-hash/tori-download-manager/releases/download/extension-v1.0.11/tori-companion-v1.0.11-firefox-signed.xpi).
  2. Open `about:addons` (`Ctrl+Shift+A`) -> gear icon -> **Install Add-on From File...** and select the downloaded `.xpi`.
- **Google Chrome & Microsoft Edge (Manifest V3 `.zip`):**
  1. Download [`tori-companion-v1.0.11-chromium.zip`](https://github.com/robijoychakma375-hash/tori-download-manager/releases/download/extension-v1.0.11/tori-companion-v1.0.11-chromium.zip) from the [`extension-v1.0.11`](https://github.com/robijoychakma375-hash/tori-download-manager/releases/tag/extension-v1.0.11) release and extract it to a permanent folder.
  2. Navigate to `chrome://extensions/` (Chrome) or `edge://extensions/` (Edge).
  3. Enable **Developer mode**, click **Load unpacked**, and select the extracted folder containing `manifest.json`.
- **Auto-Pairing:** The extension automatically pairs with TORI Desktop through Native Messaging (`com.tori.download_manager`), exchanging a scoped API token and active local server port (`127.0.0.1`).

---

## Building from Source

### Prerequisites (Windows 10/11 x64)

- **Rust & Cargo:** Stable toolchain (`x86_64-pc-windows-msvc`)
- **Visual Studio 2022 Build Tools:** MSVC v143 x64/x86 compiler & Windows 11 SDK
- **Node.js:** v20+ with `npm`
- **Tauri CLI:** v2 (`cargo install tauri-cli` or `npm exec tauri`)
- **NSIS:** 3.x (required for packaging the Windows installer)
- **Bundled external tools:** `resources/bin/{ffmpeg.exe, ffprobe.exe, yt-dlp.exe}` (staged during release packaging)

### Build Steps

1. **Clone the repository:**
   ```powershell
   git clone https://github.com/robijoychakma375-hash/tori-download-manager.git
   cd tori-download-manager
   ```

2. **Install frontend dependencies and compile the React UI:**
   ```powershell
   npm --prefix ui install
   npm --prefix ui run build
   ```

3. **Build Windows companion executables (with static MSVC CRT for clean-Windows distribution):**
   ```powershell
   $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = "-C target-feature=+crt-static"
   cargo build --release -p tdm-native-host -p tdm-cli -p tdm-process-guard
   ```

4. **Build the desktop application or full NSIS installer:**
   ```powershell
   cargo tauri build --no-bundle
   # Or run the release packaging pipeline for the full NSIS setup:
   # pwsh/powershell -File scripts\build_nsis_installer.ps1
   ```
   Standalone executable output: `target/release/tori-download-manager.exe`  
   NSIS installer output: `target/release/bundle/nsis/TORI Download Manager_2.0.0_x64-setup.exe`

---

## Technology Stack & Architecture

```mermaid
flowchart TD
    subgraph Browsers ["Browsers (Firefox Signed XPI / Chrome & Edge MV3)"]
        EXT["TORI Companion Extension (v1.0.11)"]
    end

    subgraph Desktop ["TORI Desktop Engine V2 (Rust / Tauri v2)"]
        NM["Native Messaging Host (tdm-native-host.exe)"]
        HTTP["Local Authenticated HTTP / SSE API"]
        CORE["TDM Core V2 Engine (Tokio Async Runtime)"]
        SQL["SQLite Database (WAL Mode + Checkpoints)"]
        UI["Tauri UI (React 18 / TypeScript / Red Neon Dark)"]
        POP["Floating Download Progress Popup"]
        GUARD["Win32 Identity Process Guard (tdm-process-guard.exe)"]
    end

    subgraph External ["Bundled & Updatable Runtime Helpers"]
        FF["FFmpeg / FFprobe (Stream-Copy & Probe)"]
        YT["yt-dlp (Media Extraction)"]
    end

    EXT -->|Stdio Native Messaging| NM
    EXT -->|Authenticated REST / SSE| HTTP
    NM --> CORE
    HTTP --> CORE
    CORE --> SQL
    CORE --> UI
    CORE --> POP
    CORE -->|Subprocess Pipes| FF
    CORE -->|Subprocess Pipes| YT
    GUARD -.->|Safe Shutdown on Install/Upgrade| Desktop
```

### Workspace Crates & Modules

- **`crates/tdm-core`**: Download System V2 core orchestrating ranged chunk transfers, coordinator pause/resume state machines, SQLite WAL migrations/checkpoints, HLS/DASH stream processing, `librqbit` torrents, and the signed External Tools Update Manager.
- **`crates/tdm-native-host`**: Length-prefixed stdio Native Messaging host bridging Firefox/Chrome/Edge companions to the Desktop engine and local HTTP/SSE API.
- **`crates/tdm-cli`**: Command-line download utility sharing the `tdm-core` engine.
- **`crates/tdm-process-guard`**: Fail-closed Win32 executable identity, SID, creation-time, reparse-point, and verified-window shutdown guard used by NSIS install/uninstall/upgrade hooks.
- **`src-tauri`**: Tauri v2 backend managing isolated QA profiles, System Tray lifecycle, floating Download Progress Popups, custom window chrome, and Ed25519 Minisign auto-updates.
- **`ui`**: Production React 18 / TypeScript / Vite frontend implementing the unified Red Neon Dark interface.
- **`extension` & `extension/firefox`**: Manifest V3 Chrome/Edge companion and Mozilla-signed Firefox extension featuring `isTrusted` overlay detection, stream format picker, and automatic Native Messaging pairing.

---

## Third-Party Software & Licensing

TORI Download Manager is open source and dual-licensed under either:
- **MIT License** ([`LICENSE-MIT`](LICENSE-MIT) or [opensource.org/licenses/MIT](https://opensource.org/licenses/MIT))
- **Apache License, Version 2.0** ([`LICENSE-APACHE`](LICENSE-APACHE) or [apache.org/licenses/LICENSE-2.0](https://www.apache.org/licenses/LICENSE-2.0))

See [`LICENSE`](LICENSE) and [`resources/LICENSE-THIRD-PARTY.txt`](resources/LICENSE-THIRD-PARTY.txt) for complete notices, including bundled binaries (`FFmpeg` / `FFprobe` under GPLv3, `yt-dlp` under The Unlicense, and `librqbit` under Apache-2.0).

---

## Contributing

Contributions, bug reports, and pull requests are welcome:

1. Fork the repository on GitHub.
2. Create a feature branch: `git checkout -b feature/my-change`.
3. Verify formatting, linting, and tests:
   ```powershell
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   npm --prefix ui run typecheck
   npm --prefix ui run test
   ```
4. Commit and open a Pull Request against `master`.

---

## Feedback & Issues

- Report bugs or feature requests via [GitHub Issues](https://github.com/robijoychakma375-hash/tori-download-manager/issues).
- Consult [`RELEASE_NOTES.md`](RELEASE_NOTES.md) and [`CHANGELOG.md`](CHANGELOG.md) for detailed release history.
