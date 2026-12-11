# TORI DOWNLOAD MANAGER — GATE 38.4 UI/UX SPECIFICATION
## Add New Download V2 Interface & Visual Design Contract

---

## 1. Design Principles & Goals

1. **Honest System State:** The interface never fabricates metadata, durations, or sizes. When duration or size is unknown, it explicitly states `Unknown duration` or `Unknown size`, never `0:00` or `0 MB`.
2. **Deterministic Quality Selection:** User selections (e.g., exact 1080p, specific audio profile) are strictly preserved without silent downgrades. If an unavailable format is requested, an explicit re-selection prompt is displayed.
3. **Fail-Closed Execution Gating:** If a selected format or media resource requires backend capabilities not yet implemented in the current runtime (such as FFmpeg muxing scheduled for Gate 38.6), execution buttons remain disabled with an authoritative explanation badge.
4. **High Information Density & Spatial Economy:** The modal adheres to a compact, agency-grade design (`min(660px, calc(100vw - 32px))` width × `min(620px, calc(100vh - 32px))` height) with a single continuous scroll body, preventing nested scroll traps.
5. **Universal Accessibility:** Built on standard HTML5 `<dialog>` semantics with Tab/Shift+Tab focus cycling, Escape key cancel/close priority, Alt+1/Alt+2 tab switching, and `aria-live="polite"` status announcements.

---

## 2. Layout & Visual Geometry

```
+-------------------------------------------------------------------------+
| [v] Add New Download                                                [X] |
+-------------------------------------------------------------------------+
| Download Address (URL)       Direct file, YouTube video, audio, etc.   |
| [ https://www.youtube.com/watch?v=...                 ] [Paste] [Detect]|
+-------------------------------------------------------------------------+
| [Thumbnail] Big Buck Bunny 60fps 4K — Open Source Blender Film          |
|             Blender Foundation · 10:34 · YouTube · [Video] [MKV 157MB]  |
+-------------------------------------------------------------------------+
| [ Video ]  [ Audio Only ]                                               |
|                                                                         |
| Video Quality (4 available)                        [FFmpeg Mux Required]|
| (•) Best Quality (Recommended)  Auto                         1080p 60fps|
| ( ) Best Compatible (MP4)       Auto         Prioritizes H.264 stream cp|
| ( ) 2160p · 60 FPS · AV1 · MP4  Video only (muxes audio)    14200 kbps  |
|                                                                         |
| Paired Audio Language: [ en (Default)                 v ]               |
+-------------------------------------------------------------------------+
| > Technical Format & Processing Details (Collapsible)                   |
+-------------------------------------------------------------------------+
| File Name: [ Big_Buck_Bunny_60fps_4K.mkv                              ] |
| Save To:   [ C:\TORI-QA-Downloads                           ] [Browse..]|
+-------------------------------------------------------------------------+
| > Queue, Schedule & Advanced Options (Collapsible)                      |
+-------------------------------------------------------------------------+
| [!] Gate 38.6 required: V2 strict FFmpeg stream-copy muxing execution   |
|     is scheduled for Gate 38.6; planning is verified while Start/Queue  |
|     remain disabled.                                                    |
+-------------------------------------------------------------------------+
| [ Cancel ]                               [ Add to Queue ] [Start Downld]|
+-------------------------------------------------------------------------+
```

---

## 3. Theme Tokens & Contrast Compliance

All interface components derive their color palettes directly from `src/tokens.css`, ensuring strict WCAG 2.1 AA/AAA contrast ratios:

| Token | Dark Theme Value | Light Theme Value | Usage |
| :--- | :--- | :--- | :--- |
| `--win` | `#232326` | `#f5f5f8` | Background backdrop |
| `--surface` | `#2a2a2e` | `#ffffff` | Dialog card container |
| `--surface-sub` | `#1f1f23` | `#f0f0f4` | Nested preview & cards |
| `--border` | `#3e3e44` | `#d8d8e2` | Component borders |
| `--text` | `#ffffff` | `#18181b` | Primary headings & values |
| `--text-sub` | `#a0a0a8` | `#52525b` | Secondary labels & hints |
| `--accent` | `#6366f1` | `#4f46e5` | Primary action & focus ring |
| `--accent-bg` | `rgba(99, 102, 241, 0.15)` | `rgba(79, 70, 229, 0.08)` | Selected item highlights |
| `--warn` | `#f59e0b` | `#d97706` | Warning notice text |
| `--warn-bg` | `rgba(245, 158, 11, 0.12)` | `rgba(217, 119, 6, 0.08)` | Warning banner fill |
| `--warn-border`| `rgba(245, 158, 11, 0.35)` | `rgba(217, 119, 6, 0.25)` | Warning banner border |
| `--bad` | `#ef4444` | `#dc2626` | Error message text |
| `--bad-bg` | `rgba(239, 68, 68, 0.12)` | `rgba(220, 38, 38, 0.08)` | Error banner fill |

---

## 4. Keyboard Navigation & Focus Order

1. **Dialog Open:** Immediate focus is directed to the URL `<input>` element (`Download Address`).
2. **Tab Trapping:** Tab cycles sequentially through:
   `URL Input` -> `Paste Button` -> `Clear Button` -> `Detect Button` -> `Media Mode Tabs (Video / Audio)` -> `Quality Radio Options / Profile Buttons` -> `Paired Audio Dropdown` -> `Technical Details Summary` -> `Filename Input` -> `Destination Browse Button` -> `Advanced Options Summary` -> `Cancel Button` -> `Add to Queue Button` -> `Start Download Button` -> wraps back to `Close Button` -> `URL Input`.
3. **Escape Priority:**
   - If discovery is active (`DISCOVERING` phase): Escape cancels active discovery and returns to `URL_EDITING`.
   - If dialog is idle or detected: Escape closes the modal dialog cleanly and returns focus to the trigger button in the main window.
4. **Shortcuts:**
   - `Alt+1`: Switch to Video tab.
   - `Alt+2`: Switch to Audio tab.
   - `ArrowLeft` / `ArrowRight`: Navigate between tabs when tablist is focused.
