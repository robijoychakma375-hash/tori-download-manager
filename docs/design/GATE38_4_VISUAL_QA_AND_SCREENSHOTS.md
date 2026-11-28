# TORI DOWNLOAD MANAGER — GATE 38.4 VISUAL QA & SCREENSHOTS
## Phase 23 Empirical Visual Verification Evidence

---

## 1. Overview & Verification Method

To guarantee agency-grade visual quality, responsive sizing, theme consistency, and zero layout clipping, all 15 required UI states were rendered using the real `AddDownloadV2` component connected to synthetic non-personal fixtures. Screenshots were captured using `playwright-core` driving local Google Chrome (`C:\Program Files\Google\Chrome\Application\chrome.exe`) in headless mode against an ephemeral Vite dev server on `127.0.0.1:5179`.

All captured images are preserved under `docs/design/screenshots/gate38_4/`.

---

## 2. Screenshot Manifest & Visual Inspection Results

| # | File Name | Viewport | Theme | Scenario / State Description | Status |
| :---: | :--- | :---: | :---: | :--- | :---: |
| 1 | `01_empty_dark.png` | 1024×768 | Dark | Initial empty dialog state. Action buttons disabled. | `VERIFIED` |
| 2 | `02_detecting_dark.png` | 1024×768 | Dark | Active discovery with animated spinner & cancel button. | `VERIFIED` |
| 3 | `03_single_video_dark.png` | 1024×768 | Dark | Single video detected. Best Quality auto-selected with banner. | `VERIFIED` |
| 4 | `04_video_quality_picker_dark.png` | 1024×768 | Dark | Video quality format list showing resolutions, codecs, sizes. | `VERIFIED` |
| 5 | `05_audio_only_flac_dark.png` | 1024×768 | Dark | Audio tab with FLAC selected, showing lossy audio notice. | `VERIFIED` |
| 6 | `06_mix_radio_dark.png` | 1024×768 | Dark | YouTube Mix / Radio detected with "Use Current Video" banner. | `VERIFIED` |
| 7 | `07_playlist_dark.png` | 1024×768 | Dark | Standard playlist preview card with bounded preview items. | `VERIFIED` |
| 8 | `08_direct_file_dark.png` | 1024×768 | Dark | Direct HTTP ISO file. Media tabs hidden, Range supported. | `VERIFIED` |
| 9 | `09_invalid_url_dark.png` | 1024×768 | Dark | Invalid / dangerous URL rejected with inline validation error. | `VERIFIED` |
| 10 | `10_discovery_error_dark.png` | 1024×768 | Dark | Discovery failure banner with credential-redacted message. | `VERIFIED` |
| 11 | `11_small_window_800x540.png` | 800×540 | Dark | Small viewport responsiveness, single scroll, zero overflow. | `VERIFIED` |
| 12 | `12_theme_dark.png` | 1024×768 | Dark | Full modal presentation under dark theme tokens. | `VERIFIED` |
| 13 | `13_theme_light.png` | 1024×768 | Light | Full modal presentation under light theme tokens. | `VERIFIED` |
| 14 | `14_queue_scheduling_dark.png` | 1024×768 | Dark | Direct file with Advanced Options open, showing scheduling. | `VERIFIED` |
| 15 | `15_unsupported_runtime_gated_dark.png` | 1024×768 | Dark | Execution gating banner with Start Download disabled. | `VERIFIED` |

---

## 3. Detailed Visual Quality Findings

### 3.1 Dark Theme & Spatial Rhythm (`01_empty_dark.png`, `03_single_video_dark.png`, `12_theme_dark.png`)
- Background: `#232326` with clean border radius (`12px`) and subtle drop-shadow (`0 20px 48px rgba(0, 0, 0, 0.45)`).
- Input field: Deep background `#1f1f23` with `#3e3e44` border and focused accent ring (`#6366f1`).
- Typography: System font stack (`Segoe UI, system-ui`), clean letter spacing, and high-contrast headings.

### 3.2 Light Theme Presentation (`13_theme_light.png`)
- Background: Crisp `#ffffff` container on `#f5f5f8` window background.
- Borders: `#d8d8e2` ensuring distinct separation between cards, lists, and inputs.
- Badges: Light-tinted container badges (`rgba(79, 70, 229, 0.08)`) with legible `#4f46e5` text.

### 3.3 Compact Viewport Ergonomics (`11_small_window_800x540.png`)
- Viewport size: `800px × 540px`.
- Modal max-height: `min(620px, calc(100vh - 32px))` = `508px`.
- Single scroll container: Body scrolls smoothly via customized slim scrollbars; header and action footer stay anchored at top and bottom.
- Zero horizontal overflow: All flex rows wrap cleanly; text truncated with ellipsis only on lengthy resource titles.

### 3.4 Runtime Gating & Disambiguation Banners (`06_mix_radio_dark.png`, `15_unsupported_runtime_gated_dark.png`)
- Mix/Radio banner: Clear warning badge with an actionable `Use Current Video` button allowing single-video download.
- Runtime Gating banner: Gold warning box (`--warn-bg`) informing the user that FFmpeg muxing is scheduled for Gate 38.6 while planning is verified.
