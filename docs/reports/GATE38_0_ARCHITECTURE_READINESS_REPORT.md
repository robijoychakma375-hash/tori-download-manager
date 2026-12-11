# TORI Download Manager — Gate 38.0 Architecture Readiness Report
## Download System V2 Master Executive Summary · Audit Findings · Risk Register · Gate 38.1 Readiness

- **Gate:** Gate 38.0 — Baseline Audit, Specification, Risk Analysis, and Implementation Planning
- **Status:** **`GATE 38.0 COMPLETE — READY FOR OWNER AUTHORIZATION OF GATE 38.1`**
- **Execution Mode:** `STRICTLY READ-ONLY REPOSITORY AUDIT + ARCHITECTURE DESIGN + DOCUMENTATION ONLY`
- **Installed Desktop Baseline:** `v1.0.9` (verified in Gate 37.13B/37.13C; authoritative Git commit `af11fe2` on `release/gate36_3-desktop-v109-public-stable`, `0` diff vs `v1.0.9` tag `b60770b`)
- **Published Browser Companion Baseline:** `v1.0.11` (Chrome / Edge / Firefox AMO-signed XPI `4cd6d6fb...`, `extension/` at `af11fe2`)
- **Release Authorization:** **NONE**

---

## 1. Executive Summary & Architectural Verdict

Gate 38.0 audited every layer of TORI Download Manager (`crates/tdm-core`, `crates/tdm-cli`, `crates/tdm-native-host`, `src-tauri`, `ui`, and `extension`) directly against the true installed `v1.0.9` (`af11fe2`) codebase rather than relying on assumptions or outdated docs.

**Core Finding:** TORI `v1.0.9` already possesses strong, battle-tested foundations — most notably its cryptographically verified `ExternalToolsManager` (Ed25519 + OpenPGP RSA-4096 + `ToolLeaseGuard` + `MoveFileExW`), NTFS sparse `FileWriter`, `BandwidthLimiter`, `V106-SEC-01..04` localhost/Native Messaging security, virtualized `DownloadTable`, and zero-blur Windows desktop aesthetic. Download System V2 therefore does **not** require a risky rewrite from scratch. Instead, it evolves `v1.0.9` incrementally across **10 focused, independently authorized Gates (`Gate 38.1` – `Gate 38.10`)** into a modular, IDM/aria2/yt-dlp-grade desktop download engine.

> [!CAUTION]
> **CRITICAL GIT BRANCH TOPOLOGY PREREQUISITE (BLOCKING GATE 38.1):**
> The currently checked-out working tree branch `ci/gate37_3-clean-windows-qa-pr` (`HEAD = 7f7ff381105477fb3c94cc77c3524879ed01b2bd`) branched off `v1.0.0` `master` (`2f8ae10`) and is missing **`31,068+` lines** of `v1.0.1–v1.0.9` code (including `tools/`, `hls/`, `dash/`, `live/`, `torrent/`, `tdm-native-host`, and `V106-SEC-01..04`).
> **Gate 38.1 MUST branch directly from `af11fe2` (`release/gate36_3-desktop-v109-public-stable` / tag `v1.0.9`)** — or from an owner-approved merged `master` containing `af11fe2` — and remove `6` stray `.m4s`/`.webm` test fixtures committed in `crates/tdm-core/` root at `af11fe2`.

---

## 2. Complete Index of Gate 38.0 Deliverables (`11 / 11` Complete)

| # | Document Path | Scope & Key Architecture Decisions |
| :-: | :--- | :--- |
| **1** | `docs/architecture/GATE38_0_DOWNLOAD_SYSTEM_V2_BASELINE_AUDIT.md` | Exact `v1.0.9` (`af11fe2`) inventory (`52` `tdm-core` `.rs` files, `282` tests, `61` Tauri commands, `10` events, `ui/` & `extension/` `v1.0.11`), Git divergence warning, reuse list, and concrete defect catalog |
| **2** | `docs/architecture/GATE38_0_DOWNLOAD_SYSTEM_V2_TARGET_ARCHITECTURE.md` | 10 domain modules (`DownloadInputController` through `CompanionBridge`), immutable `TaskPlan`, External Tools Job-Object supervision, and honest baseline-first performance plan |
| **3** | `docs/architecture/GATE38_0_MEDIA_DISCOVERY_AND_FORMAT_MODEL.md` | 8-kind `ResourceKind` classification, abortable discovery coordinator, `is_live` & Mix/Radio guards, `NormalizedFormatCatalog` with stable `format_id` & honest `SizeAccuracy`, audio extraction profiles, zero DRM circumvention |
| **4** | `docs/architecture/GATE38_0_TRANSFER_RESUME_AND_PROCESSING_DESIGN.md` | Strict HTTP `200`/`206`/`If-Range`/weak-ETag/`Retry-After` engine, `run_id` race guard, single-mutex governor, universal `BandwidthLimiter`, Windows Job-Object `ProcessSupervisor`, FFmpeg `-c copy` & `-progress pipe:1`, FFprobe verification, atomic `MoveFileExW` |
| **5** | `docs/architecture/GATE38_0_PROGRESS_STATE_MACHINE_AND_EVENTS.md` | Explicit 14-stage `TaskStage` state machine + orthogonal `FailureInfo`, typed `TaskProgressEventV2` (`seq`, EWMA rate/ETA, strict unknown-size indeterminate, `100%` strictly post-`FINALIZING`), lag-safe `RecvError::Lagged` recovery + `get_tasks_snapshot()` |
| **6** | `docs/design/GATE38_0_ADD_DOWNLOAD_V2_UI_UX_SPECIFICATION.md` | Add New Download V2 layout (`min(680px, 90vh)`), Video & Audio Only tabs, Mix isolation CTA, wired `Connections` slider, inline error + Cancel/Retry, light/dark token fixes (`PlaylistModal`), modal focus trap & `:focus-visible`, zero-blur Windows craft |
| **7** | `docs/security/GATE38_0_DOWNLOAD_SYSTEM_V2_THREAT_MODEL.md` | Comprehensive 21-vector threat matrix with severity ratings and Gate assignments (`engine/client.rs` SSRF/redirects, DNS rebinding, `TORI_ALLOW_LOOPBACK` narrowing, `.torrent` path traversal, strict Tauri CSP, Named Pipe user-SID DACL, log redaction, `lifecycle.log` rotation) |
| **8** | `docs/storage/GATE38_0_SQLITE_MIGRATION_AND_PRESERVATION_PLAN.md` | Strictly additive `v1 -> v2 -> v3` migrations (`schema_migrations` + `user_version`), dedicated DB actor offload, transactional `delete_job`, explicit **non-deletion mandate** for `13` historical orphaned `download_chunks` (`587d73f4...`), and 7-test cloned-DB matrix |
| **9** | `docs/qa/GATE38_0_DOWNLOAD_SYSTEM_V2_TEST_STRATEGY.md` | Deterministic local-fixture QA strategy across all 7 domains (`META-01..10`, `FMT-01..08`, `XFR-01..12`, `PRC-01..07`, `DB-01..06`, `BR-01..08`, `UI-01..10`) + frontend Vitest adoption plan |
| **10** | `docs/plans/GATE38_0_TO_38_10_IMPLEMENTATION_ROADMAP.md` | Dependency diagram + full 16-field engineering specification for every Gate (`Gate 38.0` through `Gate 38.10`) and independent authorization matrix |
| **11** | `docs/reports/GATE38_0_ARCHITECTURE_READINESS_REPORT.md` | This master executive readiness report and Gate 38.1 authorization checklist |

---

## 3. Top Engineering Risks & Mitigations

1. **Git Branch Divergence (`7f7ff38` `v1.0.0` vs `af11fe2` `v1.0.9`) — CRITICAL:**
   - *Risk:* Developing on the current working tree would silently regress `31,068+` lines of `v1.0.1–v1.0.9` features and security controls.
   - *Mitigation:* Hard precondition in Gate 38.1 to branch off `af11fe2` (or an owner-approved merged `master` containing `af11fe2`) before writing a single line of V2 code.
2. **EventBus Lag Silent UI Death (`src-tauri/src/lib.rs:253,363`) — HIGH:**
   - *Risk:* Under multi-download progress bursts, `while let Ok(...) = rx.recv().await` exits permanently on `RecvError::Lagged`, freezing the UI indefinitely.
   - *Mitigation:* Explicit `match` on `RecvError::Lagged` emitting `"tasks-resync-required"` + authoritative `get_tasks_snapshot()` in Gate 38.7.
3. **SSRF & Redirect Policy Bypass + DNS Rebinding (`engine/client.rs`, `resolver/ssrf.rs`) — HIGH:**
   - *Risk:* Direct HTTP/HLS/DASH/Live clients skip `validate_safe_media_url` & SSRF redirects; `TORI_ALLOW_LOOPBACK=1` opens `169.254.169.254`; no DNS timeout or IP pinning.
   - *Mitigation:* Custom pinned `reqwest::dns::Resolve` + `3s` async DNS timeout + `ssrf_safe_redirect_policy(max_hops=5)` across every transport, and strict `127.0.0.1`/`::1`-only loopback test gate (Gates 38.1 & 38.5).
4. **Subprocess Pipe Deadlocks & Orphaned Trees (`tools/version.rs`, `hls/muxer.rs`, `dash/muxer.rs`) — HIGH:**
   - *Risk:* Synchronous blocking `Command::output()` on Tokio threads, 4 KiB pipe deadlock, and missing Windows Job Object kill leave zombie `yt-dlp`/`ffmpeg` processes.
   - *Mitigation:* Win32 Job Object `ProcessSupervisor` (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, concurrent pipe draining, bounded `64 KiB` stderr) in Gate 38.6.
5. **Non-Atomic Publish, Resume Corruption & Governor TOCTOU (`manager.rs`, `worker.rs`, `governor.rs`) — HIGH:**
   - *Risk:* `remove_file` before `rename` risks data loss; weak-ETag drops `Last-Modified` `If-Range`; single-stream `200` double-counts progress; pause->resume race drops cancellation tokens; resume re-probe resets DB state to `'queued'`.
   - *Mitigation:* Atomic `MoveFileExW` + `ACTIVE_OUTPUT_PATHS` lock, strict validator/`Retry-After`/rewind fixes, `run_id` guard, and single-mutex governor in Gates 38.5–38.6.
6. **Zero Frontend Automated Tests + Disabled Strict TypeScript + `"csp": null` — HIGH:**
   - *Risk:* Regressions in `AddDownloadModal`, `PlaylistModal`, and `App.tsx` (already exhibiting dead buttons, ignored sliders, and light-theme contrast breaks) ship undetected, while disabled CSP weakens WebView2 defense-in-depth.
   - *Mitigation:* Typed `tauriClient.ts`, `"strict": true`, owner-approved Vitest + Testing Library (`UI-01..10`), and strict CSP in Gate 38.4.
7. **Live Production Data & Historical `13`-Orphan Integrity — CRITICAL:**
   - *Risk:* Destructive migrations or unguarded testing could corrupt the owner's `56` downloads, `531` chunks, `13` historical orphaned rows (`587d73f4...`), or `21` sparse `.tdm-part` payloads (`11.98 GB` logical).
   - *Mitigation:* Strictly additive `v1 -> v2 -> v3` migrations, explicit non-deletion mandate on the `13` orphans, automatic `.pre_v<N>.sqlite` snapshot, and 100% isolated cloned-DB testing until explicit post-Gate-38.10 upgrade authorization.

---

## 4. Top Product & UX Improvements Delivered by Download System V2

1. **Honest, Effortless Add New Download V2:** Instant `< 1 ms` local URL classification (zero unwanted local probes), dedicated **Video** and **Audio Only** (`MP3`/`M4A`/`Opus`/`FLAC` with lossy-source honesty notice) tabs, honest `"Unknown size"`, working Mix/Radio single-video isolation, wired `Connections` slider, non-blocking inline extraction errors + Cancel/Retry, and accessible keyboard navigation.
2. **Accurate Multi-Format & Live/Audio Execution:** Stable `format_id` binding inside immutable `TaskPlan` (fixing lost `hls_*`/`dash_*` IDs and missing `-x --audio-format mp3`), reliable `is_live` detection, strict stream-copy `-c copy` muxing with FFprobe verification, and atomic `MoveFileExW` output publication.
3. **Resilient Resume & Throttling Across All Transports:** RFC-compliant `If-Range` + `Retry-After`, clean single-stream `200` rewind, `.part`/`.ytdl` preservation on transient errors, and universal `BandwidthLimiter` enforcement across HTTP, HLS, DASH, yt-dlp, Live, and Torrent.
4. **Trustworthy Progress & Diagnostics:** 14-stage state machine with EWMA rate/ETA, indeterminate progress bars for unknown totals, real FFmpeg merge percentage (`-progress pipe:1`), `100%` strictly after atomic finalization, lag-safe snapshot recovery, and clear user-facing error reasons + one-click Retry.
5. **100% Seamless Browser Companion `v1.0.11` Continuity:** Zero required extension update across Chrome, Edge, and Firefox, hardened by a current-user-SID Named Pipe DACL and localhost rate limiting.

---

## 5. Zero-Mutation Safety Attestation (Gate 38.0)

During Gate 38.0 execution:
- **Production Source Code Modified:** `NO` (`0` `.rs`, `.ts`, `.tsx`, `.css`, `.js`, `.json`, `.toml`, `.nsh` files created or modified; active branch `ci/gate37_3-clean-windows-qa-pr` and `HEAD = 7f7ff381105477fb3c94cc77c3524879ed01b2bd` untouched).
- **Installed Desktop `v1.0.9` Modified:** `NO` (`tori-download-manager.exe` SHA-256 `65ee31cc...` untouched).
- **Production SQLite & `21` Partial Payloads Modified:** `NO` (live DB `4a2d7771...`, `56`/`531`/`7`/`3`/`36` + `13` orphans `587d73f4...`, and all `21` `.tdm-part` payloads untouched).
- **USB Backup (`D:\`) Modified:** `NO` (`D:\TORI-PreUpgrade-Backup\Gate37_13A\20261127_175823Z\` manifest `d538c5bb...` and free space `28,614,324,224` B untouched).
- **Windows Registry / Native Messaging / External Tools Manifest / Public Release Modified:** `NO`.

---

## 6. Next Step — Explicit Owner Authorization Checklist for Gate 38.1

To proceed from Gate 38.0 to **Gate 38.1**, the project owner should explicitly confirm:

1. **Approve Gate 38.1 Scope:** Core V2 domain types (`v2/{types,error,redact}`), additive SQLite migrations (`v1 -> v2`) + dedicated DB actor offload, P0 security/stability fixes (`ssrf.rs`, `lifecycle.log`, transactional `delete_job`), and reproducible `v1.0.9` performance baseline capture inside an isolated `TORI_DATA_DIR`.
2. **Approve Git Branch Strategy:** Confirm creating a new development branch (e.g., `feat/gate38-download-system-v2`) directly from **`af11fe2` (`release/gate36_3-desktop-v109-public-stable` / `v1.0.9`)** (and leaving `ci/gate37_3-clean-windows-qa-pr` untouched, or merging `af11fe2` into `master` first if preferred), plus removing the `6` stray `.m4s`/`.webm` fixture files in `crates/tdm-core/` root.
3. **Confirm Continued Isolation:** Zero modification to installed `v1.0.9`, live `%APPDATA%\tori-download-manager\`, `21` `.tdm-part` files, `D:\` USB backup, or public release channels throughout Gates 38.1–38.9.
