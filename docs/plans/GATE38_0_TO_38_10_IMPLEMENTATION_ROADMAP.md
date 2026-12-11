# TORI Download Manager — Gate 38.0 to Gate 38.10 Implementation Roadmap
## Phased Evolution Blueprint · Dependency Graph · 16-Field Gate Specifications · Independent Authorization Boundaries

- **Gate:** Gate 38.0 (`READ-ONLY AUDIT + DESIGN ONLY` — zero production code changes, zero mutations)
- **Authoritative Code Baseline:** Desktop `v1.0.9` (`release/gate36_3-desktop-v109-public-stable`, commit `af11fe2`, `0` diff vs `v1.0.9` tag `b60770b`) + Published Browser Companion `v1.0.11` (`extension/` at `af11fe2`)
- **Critical Prerequisite Blocking Gate 38.1:** Active working tree branch `ci/gate37_3-clean-windows-qa-pr` (`7f7ff381105477fb3c94cc77c3524879ed01b2bd`) diverged from `v1.0.0` `master` (`2f8ae10`) and is missing `31,068+` lines of `v1.0.1–v1.0.9`. **Gate 38.1 MUST branch from `af11fe2`** (or an owner-approved merged `master` containing `af11fe2`) — NEVER from `7f7ff38`!

> [!IMPORTANT]
> **STRICT AUTHORIZATION BOUNDARY RULE (NON-NEGOTIABLE):**
> Passing any Gate (`38.0` through `38.9`) **NEVER** authorizes execution of the next Gate. Every individual Gate requires **explicit, independent owner authorization** before any code edit, dependency install, build, live host test, packaging, or release step may begin. Public release and website deployment remain strictly prohibited until a separate post-Gate-38.10 owner release authorization is granted.

---

## 1. Master Gate Dependency Graph (`Gate 38.0 -> Gate 38.10`)

```mermaid
flowchart LR
  G38_0["Gate 38.0\nAudit & V2 Architecture\n(READ-ONLY — Current)"]
  BRANCH["Owner Branch Prep\nBranch off af11fe2 (v1.0.9)\nNEVER off 7f7ff38 (v1.0.0)"]
  G38_1["Gate 38.1\nCore V2 Types, SQLite v1-v2,\nSecurity Base & Perf Baseline"]
  G38_2["Gate 38.2\nInput Controller &\nMediaDiscoveryCoordinator\n(SQLite v3)"]
  G38_3["Gate 38.3\nNormalizedFormatCatalog &\nImmutable TaskPlanner"]
  G38_4["Gate 38.4\nAdd Download V2 UI/UX,\nTyped IPC, CSP & Vitest"]
  G38_5["Gate 38.5\nTransferEngineV2, HTTP Range,\nResume, Retry-After & Limits"]
  G38_6["Gate 38.6\nMediaProcessingPipeline,\nJob-Object Supervisor & FFprobe"]
  G38_7["Gate 38.7\nProgressAggregator, 14-Stage\nState Machine & Lag-Safe UI"]
  G38_8["Gate 38.8\nCompanion v1.0.11 Bridge,\nPipe DACL & Rate Limits"]
  G38_9["Gate 38.9\nE2E Integration, Real Browsers,\nCloned-DB Soak & Perf Audit"]
  G38_10["Gate 38.10\nRC Packaging, Clean-VM NSIS\nUpgrade QA & Release Readiness"]

  G38_0 --> BRANCH
  BRANCH --> G38_1
  G38_1 --> G38_2
  G38_1 --> G38_5
  G38_2 --> G38_3
  G38_3 --> G38_4
  G38_3 --> G38_6
  G38_5 --> G38_6
  G38_5 --> G38_7
  G38_6 --> G38_7
  G38_4 --> G38_7
  G38_7 --> G38_8
  G38_8 --> G38_9
  G38_9 --> G38_10
```

### Parallelism & Critical Path Notes
- **Critical Path:** `38.0 -> Branch(af11fe2) -> 38.1 -> 38.2 -> 38.3 -> 38.6 -> 38.7 -> 38.8 -> 38.9 -> 38.10`.
- **Safe Parallel Tracks (Only If Independently Authorized):** Once Gate `38.1` lands, **Gate `38.2`** (Discovery) and **Gate `38.5`** (HTTP Transfer/Resume Engine) touch disjoint subsystems (`v2/discovery.rs` vs `engine/worker.rs` + `v2/transfer.rs`) and can proceed sequentially or in parallel without merge conflicts. Similarly, once Gate `38.3` lands, **Gate `38.4`** (UI/UX) and **Gate `38.6`** (FFmpeg Processing Pipeline) share frozen TypeScript/Rust JSON schemas.
- **No Premature Release:** No Gate prior to `38.10` alters the owner's installed `v1.0.9` host application, live `%APPDATA%\tori-download-manager\tdm_storage.sqlite`, `21` protected `.tdm-part` payloads, `D:\TORI-PreUpgrade-Backup\Gate37_13A\20261127_175823Z\` USB backup, or public release channels.

---

## 2. Detailed 16-Field Gate Specifications (`Gate 38.0` – `Gate 38.10`)

---

### Gate 38.0 — Baseline Audit, Specification, Risk Analysis, and Implementation Planning *(Current Gate)*

1. **Objective:** Perform a 100% read-only forensic codebase audit of installed Desktop `v1.0.9` (`af11fe2`) and published Browser Companion `v1.0.11`, identify all architectural/security/persistence/UX limitations, and author complete production specifications and an incremental 11-gate roadmap (`38.0`–`38.10`) for Download System V2.
2. **Current components to reuse:** Verified `v1.0.9` subsystems cataloged for reuse: `crates/tdm-core/src/tools/` (Ed25519 + OpenPGP), `engine/{writer.rs,probe.rs,limiter.rs,referer.rs,user_agent.rs}`, `hls/`, `dash/`, `live/`, `torrent/`, `resolver/{cache.rs,orchestrator.rs,extractor.rs}`, `crates/tdm-native-host/` (`V106-SEC-01..04`), `ui/src/{tokens.css,MenuBar.tsx,Icons.tsx,DownloadTable.tsx,DownloadToast.tsx,ExternalToolsPanel.tsx}`.
3. **Proposed files/modules:** Planning documentation only under `docs/architecture/`, `docs/design/`, `docs/security/`, `docs/storage/`, `docs/qa/`, `docs/plans/`, and `docs/reports/` (`11` Markdown deliverables; `0` source code files).
4. **Interfaces and data contracts:** Defines target Rust/JSON contracts: `TaskPlan`, `ResourceKind`, `NormalizedFormat`, `TaskStage` (14 stages), `FailureInfo`, `TaskProgressEventV2`, `classify_download_input`, `start_discovery`/`cancel_discovery`, `get_tasks_snapshot`, and additive `/api/v1/status` capability fields.
5. **Database impact:** **ZERO.** Read-only analysis only; establishes explicit preservation mandate for `56` downloads, `531` chunks, `7` settings, `3` tools, `36` cache rows, and `13` historical orphaned `download_chunks` rows (`587d73f4...`).
6. **Security considerations:** 21-threat matrix audited across SSRF, DNS rebinding, redirects, path traversal, CSP, Named Pipe DACL, subprocess Job Objects, credential redaction, and unbounded logs; zero production secrets or personal data emitted in docs.
7. **Implementation tasks:** Complete Phase A full-repo audit against `af11fe2`, author all `11` required architecture/design/security/storage/QA/roadmap/readiness documents, and run automated read-only privacy + zero-mutation verification.
8. **Automated tests:** Read-only validation script checking `11/11` document presence, `0` secret/privacy matches, `0` code mutations, and cryptographic parity of installed `v1.0.9`, live SQLite, and `D:` USB backup.
9. **Manual QA:** Cross-document consistency review ensuring all module names, schema versions (`v1->v2->v3`), Tauri commands, event names, and threat/test IDs align verbatim across all `11` deliverables.
10. **Performance checks:** Defines the baseline capture methodology and target budgets (`GATE38_0_DOWNLOAD_SYSTEM_V2_TARGET_ARCHITECTURE.md §4`) without making any unmeasured speed claims.
11. **Backward compatibility:** Mandates 100% compatibility with existing `v1.0.9` SQLite records, `21` sparse `.tdm-part` payloads, and published Browser Companion `v1.0.11`.
12. **Regression risks:** None to runtime (strictly documentation-only); primary planning risk (auditing stale `v1.0.0` working tree `7f7ff38` instead of true `v1.0.9` `af11fe2`) was detected and mitigated upfront.
13. **Definition of Done:** All `11` Markdown deliverables exist, pass privacy/secret/zero-mutation verification, and report `GATE 38.0 COMPLETE — READY FOR OWNER AUTHORIZATION OF GATE 38.1`.
14. **Rollback considerations:** Purely untracked Markdown files in `docs/`; trivial removal if rejected without touching any Git commit, binary, or database.
15. **Owner authorization boundary:** Authorized for read-only audit and planning documentation only. No authorization for Gate 38.1 code edits, branch checkout, builds, or releases.
16. **Deliverables:** All `11` Gate 38.0 documents enumerated in Section 20 and indexed in `docs/reports/GATE38_0_ARCHITECTURE_READINESS_REPORT.md`.

---

### Gate 38.1 — Core Domain Models, SQLite Additive Migrations (`v1 -> v2`), Branch Alignment, Security Base & Baseline Capture

1. **Objective:** Align the development branch cleanly onto `v1.0.9` (`af11fe2`), remove stray committed test fixtures in `crates/tdm-core/`, implement core Download System V2 domain structs (`TaskStage`, `FailureInfo`, `TaskPlan`, `ResourceKind`), activate versioned additive SQLite migrations (`v1 -> v2`) with dedicated DB worker offload, fix P0 security/stability defects (`lifecycle.log` rotation, URL log redaction, SSRF DNS timeout + IPv6 bracket + `TORI_ALLOW_LOOPBACK` narrowing, transactional `delete_job`), and record reproducible `v1.0.9` performance baselines.
2. **Current components to reuse:** `crates/tdm-core/src/db/{mod.rs,schema.rs,repo.rs}`, `resolver/ssrf.rs`, `src-tauri/src/lifecycle.rs`, existing `282` `tdm-core` tests.
3. **Proposed files/modules:**
   - New: `crates/tdm-core/src/v2/{mod.rs,types.rs,error.rs,redact.rs}`
   - New: `crates/tdm-core/src/db/{migrations.rs,actor.rs}`
   - New: `crates/tdm-core/tests/{v2_migrations_tests.rs,v2_ssrf_redact_tests.rs,v2_baseline_perf_harness.rs}`
   - Modified: `crates/tdm-core/src/db/{schema.rs,repo.rs}`, `crates/tdm-core/src/resolver/ssrf.rs`, `src-tauri/src/lifecycle.rs`, `crates/tdm-core/src/lib.rs`
   - Cleanup: Remove `6` stray `.m4s`/`.webm` fixture files from `crates/tdm-core/` root (committed at `af11fe2`).
4. **Interfaces and data contracts:** Stable Rust/Serde structs `TaskStage` (14 variants), `FailureCategory` + `FailureInfo`, `TaskPlan` (`plan_version: 2`), `redact_url_for_log(&str) -> String`, `PersistentTaskStore` async methods (`spawn_blocking` / actor), and `schema_migrations` + `PRAGMA user_version` synchronization (`0 -> 1 -> 2`).
5. **Database impact:**
   - **Migration `v1`:** Idempotent baseline stamp (`PRAGMA table_info` inspection replaces 5 unchecked `let _ = ALTER TABLE`; stamps `schema_migrations(1)` + `user_version = 1`).
   - **Migration `v2`:** Strictly additive `8` nullable/defaulted columns on `downloads` (`v2_stage`, `task_plan_json`, `failure_info_json`, `resume_policy`, `max_connections`, `collision_policy`, `temp_dir`, `progress_seq`) + `CREATE TABLE IF NOT EXISTS task_processing_steps` + pre-migration `tdm_storage.pre_v<N>.sqlite` snapshot.
   - **Zero mutation** to existing `56` downloads, `531` chunks, or `13` historical orphaned `download_chunks` rows (`587d73f4...`). Transactional `delete_job` prevents any new orphans.
6. **Security considerations:** Threat `#1` (`TORI_ALLOW_LOOPBACK=1` restricted strictly to `127.0.0.1`/`::1` and only when `TORI_DATA_DIR` is set — blocks `169.254.169.254`), Threat `#2` (async `3s` DNS timeout, IPv6 bracket strip, expanded CIDR blocklist, pinned `reqwest::dns::Resolve` helper), Threat `#3` (centralized scheme allowlist), Threat `#12` (`redact_url_for_log`), Threat `#19` (Windows-safe `lifecycle.log` `5 MiB × 2` rotation).
7. **Implementation tasks:** Create feature branch from `af11fe2`; remove stray root media fixtures; implement `v2/{types,error,redact}.rs`; implement transactional `db/migrations.rs` (`v1`, `v2`) and `db/actor.rs`; harden `resolver/ssrf.rs` and `lifecycle.rs`; build isolated cloned-DB migration test harness and `v1.0.9` performance baseline harness.
8. **Automated tests:** `DB-01`, `DB-02`, `DB-05`, `DB-06` (including all `7` mandatory cloned-DB migration tests: integrity, schema, row parity, exact `13`-orphan SHA-256 `587d73f4...`, 3x idempotency, mid-tx crash rollback, `v1.0.9` read compatibility), SSRF/IPv6/loopback-narrowing unit tests, `lifecycle.log` Windows rotation test, plus full `cargo test --workspace` (`>= 282` existing tests passing).
9. **Manual QA:** Inspect recorded `v1.0.9` baseline latency/throughput/RSS/startup metrics report generated inside an isolated `TORI_DATA_DIR`.
10. **Performance checks:** Capture reproducible `v1.0.9` baseline metrics (direct `100 MiB` 1/4/8-chunk throughput, metadata extraction latency, RSS/CPU across 4 concurrent jobs, startup to `frontend_ready`, write amplification) into `docs/reports/GATE38_1_PERFORMANCE_BASELINE.md`.
11. **Backward compatibility:** 100% existing Tauri commands, `/api/v1/*` endpoints, and `v1.0.9` DB queries remain unchanged; `v2`-migrated cloned DB remains readable by `v1.0.9` binary.
12. **Regression risks:** Replacing `Mutex<Connection>` calls with async actor/spawn_blocking could introduce subtle borrow/await changes across `manager.rs` callers; mitigated by thin compatibility adapter on `Database` and full `282`-test suite pass.
13. **Definition of Done:** Clean branch off `af11fe2`; `v1 -> v2` passes all `7` cloned-DB tests with exact `13`-orphan parity `587d73f4...`; `0` `.lock().unwrap()` on async workers in `db/`; `lifecycle.log` rotation verified on Windows; baseline perf metrics documented; all workspace tests green.
14. **Rollback considerations:** Strictly additive schema; pre-migration `.pre_v2.sqlite` snapshot written automatically; reverting branch returns cleanly to `af11fe2`.
15. **Owner authorization boundary:** Requires explicit owner authorization for Gate 38.1 (including confirmation of exact base branch strategy from `af11fe2` and permission to run isolated Cargo build/test). No changes to installed `v1.0.9` or live `%APPDATA%`.
16. **Deliverables:** Merged/reviewed Gate 38.1 commits on feature branch, `docs/reports/GATE38_1_PERFORMANCE_BASELINE.md`, and `docs/reports/GATE38_1_CORE_MIGRATIONS_REPORT.md`.

---

### Gate 38.2 — Input Controller & Media Discovery Coordinator (with SQLite Cache `v3`)

1. **Objective:** Build `DownloadInputController` (instant pure-local URL classification, zero-network paste validation, batch expansion, duplicate check) and `MediaDiscoveryCoordinator` (unified abortable yt-dlp / HTTP HEAD+Range / HLS / DASH discovery with structured `ResourceKind`, `is_live` detection, Mix/Radio guard, bounded streaming reads, and versioned SQLite cache `v3`).
2. **Current components to reuse:** `resolver/{orchestrator.rs,pipeline.rs,extractor.rs,cache.rs}`, `engine/probe.rs`, `hls/parser.rs`, `dash/parser.rs`, `v2/{types,error,redact}` from Gate 38.1.
3. **Proposed files/modules:**
   - New: `crates/tdm-core/src/v2/{input.rs,discovery.rs}`
   - New: `crates/tdm-core/tests/v2_discovery_tests.rs` + `crates/tdm-core/tests/common/mock_tools.rs`
   - Modified: `crates/tdm-core/src/resolver/{orchestrator.rs,pipeline.rs,cache.rs,models.rs}`, `crates/tdm-core/src/db/migrations.rs` (Migration `v3`), `src-tauri/src/commands.rs` (expose `classify_download_input`, `start_discovery`, `cancel_discovery`).
4. **Interfaces and data contracts:**
   - `classify_download_input(raw: String) -> InputClassification` (pure local `< 1 ms`, zero network).
   - `start_discovery(req: DiscoveryRequest) -> DiscoveryHandle { discovery_id }` + `cancel_discovery(discovery_id: String)` + `DiscoveryResult { resource_kind, title, channel, duration_sec, thumbnail_url, is_live, live_status, playlist_summary, raw_streams, direct_probe, warnings }`.
   - Deterministic `ResourceKind`: `SingleVideo | AudioResource | StandardPlaylist | DynamicMixRadio | LiveStream | DirectFile | AdaptiveManifest | UnsupportedOrDrm`.
5. **Database impact:** **Migration `v3`** — strictly additive columns `extractor_version TEXT` and `resource_kind TEXT` on `format_metadata_cache`. Lazy invalidation on read; `0` existing rows deleted; `13` historical orphans untouched.
6. **Security considerations:** Threat `#2` (zero network probe on paste for localhost/private IPs), Threat `#9` (`<= 5 MiB` + magic-byte thumbnail cap), Threat `#10` (streaming byte caps: `4 MiB` HTML/manifest, `12 MiB` yt-dlp JSON, HLS/DASH recursion depth `<= 2`, XML entity cap — fixes unbounded `resp.text()` in `orchestrator.rs:1011` and `pipeline.rs:408,517`), Threat `#11` (hard `MAX_PLAYLIST_ITEMS = 200` + parsed-query Mix/Radio rejection), Threat `#12` (redacted discovery logs), explicit zero-DRM-bypass enforcement (`UnsupportedOrDrm`).
7. **Implementation tasks:** Implement `v2/input.rs` and `v2/discovery.rs` with `CancellationToken` registry and `26s`/`8s` budgets; parse `is_live`/`live_status` and `#EXT-X-ENDLIST` accurately; replace unbounded `resp.text()` calls with bounded streaming helper; add Migration `v3`; wire new additive Tauri commands while keeping legacy `resolve_media` delegating cleanly.
8. **Automated tests:** `META-01` through `META-10` (deterministic mock yt-dlp shim + local HTTP/HLS/DASH fixture server), SSRF-on-paste negative tests, manifest bomb (`> 4 MiB` / deep recursion) rejection tests, Migration `v3` cloned-DB test.
9. **Manual QA:** Run isolated CLI/dev probe checks against local HTTP direct files, local mock HLS/DASH manifests, simulated Mix URLs, and simulated live/DRM payloads.
10. **Performance checks:** Measure cached hit latency (`target < 20 ms`), local direct HTTP HEAD latency (`target < 150 ms`), and discovery abort latency (`target < 250 ms`) against Gate 38.1 baseline.
11. **Backward compatibility:** Existing `resolve_media` and `resolve_playlist` Tauri & `/api/v1/media/*` endpoints continue functioning seamlessly by projecting `DiscoveryResult`.
12. **Regression risks:** Changing Mix/Radio detection or yt-dlp timeout budgets could alter behavior on edge-case URLs; mitigated by keeping legacy fallback chain behind `MediaDiscoveryCoordinator` and testing valid `list=PL...` playlists (`META-07`) vs `list=RD...` (`META-08`).
13. **Definition of Done:** `META-01..10` passing; zero unbounded `resp.text()` in `resolver/`; `is_live` and `DynamicMixRadio` classification verified; `cancel_discovery` aborts cleanly; Migration `v3` passes all cloned-DB checks.
14. **Rollback considerations:** Additive `v2/input.rs` and `v2/discovery.rs` + additive `v3` cache columns; legacy resolver remains intact if feature-flagged back.
15. **Owner authorization boundary:** Requires independent owner authorization after Gate 38.1 review.
16. **Deliverables:** Gate 38.2 Rust modules + deterministic test suite + `docs/reports/GATE38_2_DISCOVERY_REPORT.md`.

---

### Gate 38.3 — Normalized Format Catalog & Immutable Task Planner

1. **Objective:** Implement `NormalizedFormatCatalog` (stable source `format_id`, honest `SizeAccuracy`, explicit video-only/audio-only/mux/transcode flags, deterministic quality/FPS/codec/language ranking, tool-dependency gating) and `DownloadTaskPlanner` (materializes and persists an immutable `TaskPlan` before transfer start, honoring per-task `max_connections` and `StrictPrompt` vs `ApprovedPreset` fallback policy).
2. **Current components to reuse:** `resolver/models.rs::ResolvedMediaFormat`, `engine/probe.rs` (RFC 6266 filename + Windows reserved-name sanitization), `tools/mod.rs` (tool availability & version snapshot), Gate 38.1/38.2 types.
3. **Proposed files/modules:**
   - New: `crates/tdm-core/src/v2/{formats.rs,planner.rs}`
   - New: `crates/tdm-core/tests/v2_formats_planner_tests.rs`
   - Modified: `crates/tdm-core/src/resolver/models.rs` (additive optional V2 fields preserving `v1.0.11` JSON), `src-tauri/src/commands.rs` (expose `plan_download_task`, `create_task_from_plan`, `preview_output_filename`).
4. **Interfaces and data contracts:**
   - `NormalizedFormat` (`format_id`, `label`, `container`, `video_codec`, `audio_codec`, `resolution`, `fps`, `has_video`, `has_audio`, `audio_language`, `audio_channels`, `audio_bitrate_kbps`, `filesize_bytes`, `size_accuracy: Exact|Estimated|Unknown`, `requires_mux`, `requires_transcode`, `resume_capability`, `tool_dependencies`, `availability: Available|RequiresTool|Unavailable`).
   - `AudioExtractionProfile`: `Mp3 { bitrate_kbps }`, `M4a { bitrate_kbps }`, `Opus { bitrate_kbps }`, `Flac { source_is_lossy: bool }`, `OriginalStreamCopy`.
   - `DownloadTaskPlanner::build_plan(...) -> Result<TaskPlan, PlanError>` persisting `task_plan_json` and `max_connections` before enqueueing.
5. **Database impact:** Uses `task_plan_json`, `resume_policy`, `max_connections`, `collision_policy`, and `temp_dir` columns added in Gate 38.1 (`v2`). Zero new schema migration required.
6. **Security considerations:** Rejects path traversal / invalid extensions in planned filenames; rejects `format_id` values not present in the authoritative catalog (preventing forged arbitrary yt-dlp `-f` expressions); validates destination path via `validate_destination_path`; enforces per-task isolated staging dir `<temp_dir>/<task_id>/`.
7. **Implementation tasks:** Implement catalog builder & deterministic ranking (`2160p > 1440p > ...`, FPS tie-break, `-c copy` container preference, multi-language audio pairing); fix `hls_*`/`dash_*` ID drop bug and `audio_mp3` extension/args mismatch (`downloader.rs:409,417-418`); enforce `Unknown` size honesty and FLAC lossy-source warning; implement immutable `DownloadTaskPlanner`.
8. **Automated tests:** `FMT-01` through `FMT-08` plus `TaskPlan` serialization round-trip, forged `format_id` injection rejection, missing-FFmpeg gating, and per-task `max_connections` clamping (`1..=32`).
9. **Manual QA:** Verify JSON catalog output and generated `TaskPlan` across progressive MP4, adaptive 1080p60 VP9+Opus, multi-language audio, missing-filesize stream, audio-only MP3/FLAC, and direct HTTP file fixtures.
10. **Performance checks:** Benchmark catalog normalization & ranking over a `150`-format YouTube JSON fixture (`target < 5 ms` CPU time, zero async blocking).
11. **Backward compatibility:** `ResolvedMediaFormat` retains 100% of existing JSON fields expected by Companion `v1.0.11`; legacy `start_media_download` maps cleanly through `DownloadTaskPlanner` with `ApprovedPreset` fallback.
12. **Regression risks:** Strict `format_id` validation could reject unexpected synthetic IDs from Companion `v1.0.11` (`hls_*`, `dash_*`, `best`); mitigated by explicit documented normalization rules mapping legacy Companion IDs into `NormalizedFormatCatalog`.
13. **Definition of Done:** `FMT-01..08` passing; `TaskPlan` persisted immutably; forged `-f` selector blocked; audio-only & HLS/DASH ID preservation bugs fixed at planner level; all workspace tests green.
14. **Rollback considerations:** Self-contained `v2/{formats,planner}.rs`; legacy dispatch preserved behind compatibility adapter.
15. **Owner authorization boundary:** Requires independent owner authorization after Gate 38.2 review.
16. **Deliverables:** Gate 38.3 modules + unit/integration tests + `docs/reports/GATE38_3_FORMATS_PLANNER_REPORT.md`.

---

### Gate 38.4 — Add New Download V2 UI/UX Redesign, Typed IPC Layer, CSP & Vitest Foundation

1. **Objective:** Implement the production-grade **Add New Download V2** dialog (`GATE38_0_ADD_DOWNLOAD_V2_UI_UX_SPECIFICATION.md`), centralize all frontend Tauri calls into a typed `ui/src/ipc/tauriClient.ts` layer, enable TypeScript `"strict": true`, install and configure Vitest + Testing Library (with explicit owner dependency approval), enable strict Tauri CSP (`tauri.conf.json`), fix all audited UI/UX defects (dead `"Single Video"` button, ignored `Connections` slider, silent `resolve_media` errors, stale `customFilename`, `PlaylistModal` light-theme tokens, `window.prompt()` reschedule, leaked global hotkeys, stripped `:focus-visible`), and prune confirmed dead frontend code.
2. **Current components to reuse:** `ui/src/tokens.css`, `ui/src/components/{MenuBar.tsx,Icons.tsx,DownloadTable.tsx,DownloadToast.tsx,ExternalToolsPanel.tsx}`, existing light/dark + 4 accent themes, zero-blur Windows desktop aesthetic.
3. **Proposed files/modules:**
   - New: `ui/src/ipc/tauriClient.ts`, `ui/src/state/{useAddDownloadController.ts,useTasksStore.ts}`
   - New: `ui/src/components/AddDownloadV2/{AddDownloadModalV2.tsx,UrlInputBar.tsx,MediaPreviewCard.tsx,FormatTabs.tsx,SaveDestinationRow.tsx,AdvancedOptionsDrawer.tsx,AddDownloadModalV2.css}`
   - New: `ui/src/components/RescheduleModal.tsx` (replaces `window.prompt()`)
   - New: `ui/src/__tests__/*.test.tsx` + `ui/vitest.config.ts`
   - Modified: `ui/src/App.tsx`, `ui/src/App.css`, `ui/src/components/PlaylistModal.tsx`, `ui/tsconfig.app.json` (`"strict": true`), `ui/package.json` (remove unused `lucide-react`; add Vitest devDeps ONLY with owner approval), `src-tauri/tauri.conf.json` (enable strict CSP).
   - Removed (dead code): `ui/src/components/{ProgressModal.tsx,ProgressWindow.tsx,DetailsPane.tsx}` (confirmed unused in `af11fe2`).
4. **Interfaces and data contracts:** Strict TypeScript mirrors of `InputClassification`, `DiscoveryResult`, `NormalizedFormat`, `TaskPlan`, `AudioExtractionProfile`, and `FailureInfo` validated at the `tauriClient.ts` boundary.
5. **Database impact:** **ZERO** direct DB changes (UI interacts exclusively via typed Tauri IPC commands).
6. **Security considerations:** Threat `#8` (enable strict CSP in `src-tauri/tauri.conf.json` replacing `"csp": null`, zero `dangerouslySetInnerHTML`, BiDi/control-char safe rendering of untrusted titles/filenames), Threat `#3` (instant local pre-IPC scheme validation), Threat `#11` (explicit Mix/Radio isolation banner + playlist item picker cap).
7. **Implementation tasks:** Add typed IPC client & Vitest setup; build `AddDownloadModalV2` (max-height `min(680px, 90vh)` flex-scroll layout, Video / Audio Only tabs, honest `"Unknown size"`, Audio-Only extension sync + FLAC lossy warning, working `"Download this video only"` Mix button, wired `Connections` slider hidden for non-Range transfers, non-blocking inline error + Cancel/Retry); fix `PlaylistModal.tsx` CSS vars; replace `window.prompt()` with `RescheduleModal`; add modal stack `Esc` & focus-trap; restore `:focus-visible`; replace raw emojis with `Icons.tsx` SVGs; enable strict CSP.
8. **Automated tests:** `UI-01` through `UI-10` in Vitest + `@testing-library/react` + `npm run build` (`tsc --noEmit` with `"strict": true`).
9. **Manual QA:** Visual inspection on Windows WebView2 across Light/Dark modes, all 4 accents, `800 × 540` minimum viewport, `200+`-char & CJK/RTL titles, full keyboard-only traversal (`Tab`, `Alt+1/2`, `Ctrl+Enter`, `Esc`), and strict CSP console check (`0` CSP violations).
10. **Performance checks:** Measure paste-to-paint latency (`target < 50 ms` p95) and discovery-cancel UI response (`target < 100 ms`), plus bundle size comparison after removing unused `lucide-react` & dead components.
11. **Backward compatibility:** Preserves visual identity, keyboard shortcuts, menu bar layout, and single-window / per-job IDM progress toast ergonomics familiar to `v1.0.9` users.
12. **Regression risks:** Enabling strict CSP in `tauri.conf.json` could block local thumbnail `http://127.0.0.1:<port>/thumbnails` or WebView2 inline styles if misconfigured; mitigated by explicitly allowlisting `img-src 'self' data: blob: http://127.0.0.1:*` and `style-src 'self' 'unsafe-inline'` and visually verifying thumbnails in Manual QA.
13. **Definition of Done:** `tsc --noEmit` (`"strict": true`), `npm run build`, and all `UI-01..10` Vitest suites pass with `0` failures; CSP active with `0` console errors; all audited `AddDownloadModal`/`PlaylistModal`/`App.tsx` UX defects verified fixed.
14. **Rollback considerations:** Pure frontend + `tauri.conf.json` CSP changes; fully reversible via Git without DB impact.
15. **Owner authorization boundary:** Requires independent owner authorization after Gate 38.3 review, **including explicit permission to add Vitest/Testing Library `devDependencies` to `ui/package.json`** (per Global Skill Usage Policy Rule 6).
16. **Deliverables:** Add Download V2 UI components, typed IPC client, Vitest suite, CSP update, visual verification evidence, and `docs/reports/GATE38_4_UI_UX_REPORT.md`.

---

### Gate 38.5 — Transfer Engine V2, Strict HTTP Range/Resume Safety, Concurrency & Universal Bandwidth Limiting

1. **Objective:** Harden the multi-transport transfer layer (`TransferEngineCoordinator`) by fixing all audited HTTP/Range/resume/concurrency/SSRF defects: weak-ETag `Last-Modified` `If-Range` fallback, strict `Content-Range` & disappearing-validator fail-closed checks, `Retry-After` (delta-seconds + HTTP-date), single-stream 200 rewind counter reset, `run_id` pause->resume token race fix, single-mutex governor eliminating TOCTOU, SSRF redirect + pinned DNS on `engine/client.rs` & `live/recorder.rs`, `.torrent` path traversal fix, `spawn_blocking` disk I/O offload, `ACTIVE_OUTPUT_PATHS` lock, disk-space preflight, and universal `BandwidthLimiter` wiring across HTTP, HLS, DASH, yt-dlp, Live, and Torrent.
2. **Current components to reuse:** `engine/{worker.rs,writer.rs,adaptive.rs,governor.rs,limiter.rs,client.rs,referer.rs,user_agent.rs}`, `hls/`, `dash/`, `live/`, `torrent/`, `resolver/downloader.rs`, `v2/` types from Gate 38.1.
3. **Proposed files/modules:**
   - New: `crates/tdm-core/src/v2/transfer.rs`, `crates/tdm-core/src/engine/retry_after.rs`, `crates/tdm-core/src/engine/path_lock.rs`
   - New: `crates/tdm-core/tests/{v2_transfer_resume_tests.rs,v2_ssrf_redirect_tests.rs}` + `crates/tdm-core/tests/common/http_fixture_server.rs`
   - Modified: `crates/tdm-core/src/engine/{worker.rs,client.rs,governor.rs,writer.rs,referer.rs}`, `crates/tdm-core/src/manager.rs`, `crates/tdm-core/src/hls/downloader.rs`, `crates/tdm-core/src/dash/downloader.rs`, `crates/tdm-core/src/live/recorder.rs`, `crates/tdm-core/src/torrent/{parser.rs,engine.rs}`, `crates/tdm-core/src/resolver/downloader.rs`.
4. **Interfaces and data contracts:** `TransferEngineCoordinator::execute(plan: &TaskPlan, cancel: CancellationToken, progress: ProgressSink) -> Result<TransferArtifact, FailureInfo>`, `parse_retry_after(&HeaderValue, SystemTime) -> Option<Duration>`, `ActiveOutputPathGuard`, per-task `run_id: u64` lifecycle guard.
5. **Database impact:** Persists chunk checkpoints, `resume_policy`, and `TaskPlan` state transitions via `PersistentTaskStore` (`v2` schema from Gate 38.1). Resume re-probe NEVER resets an active job to `'queued'` or clears `resolved_url` (`manager.rs:2412-2433` fixed). Zero new migration required; `13` historical orphans untouched.
6. **Security considerations:** Threat `#1` & `#4` (SSRF pinned DNS + `ssrf_safe_redirect_policy(max_hops=5)` wired into `engine/client.rs`, `hls/`, `dash/`, `live/`, and header stripping on HTTPS->HTTP downgrade), Threat `#5` (`torrent/parser.rs:154-157` rejects `ParentDir`/`RootDir`/`Prefix`/NUL/ADS), Threat `#15` (strict validator & `Content-Range` checks), Threat `#17` (governor TOCTOU fixed), Threat `#18` (`GetDiskFreeSpaceExW` preflight).
7. **Implementation tasks:** Fix `worker.rs` weak-ETag `If-Range` fallback and fail-closed disappearing validator; implement `retry_after.rs` and wire into HTTP/HLS/DASH; fix `manager.rs` 200-rewind double-count, `run_id` pause->resume race, and resume re-probe state corruption; refactor `governor.rs` to single `Mutex<GovernorState>`; offload `writer.write_at` to `spawn_blocking` (or dedicated writer channel); wire `BandwidthLimiter` into HLS/DASH/Live/Torrent (`max_download_bps`) and yt-dlp (`--limit-rate`); fix `torrent/parser.rs` path traversal; preserve `.part`/`.ytdl` on pause/transient failure instead of wiping (`downloader.rs:278`).
8. **Automated tests:** `XFR-01` through `XFR-12` (local deterministic HTTP server covering `200`, `206`, ignored-Range `200`, bad `Content-Range`, weak/changed/missing ETag, truncation, TCP drop, `429`/`503` `Retry-After`, pause/resume race, disk-full, permission denied, 4-task concurrent cancel), SSRF 302-redirect-to-loopback/metadata tests, `.torrent` traversal rejection test, and `BandwidthLimiter` ceiling tests across transports.
9. **Manual QA:** Isolated sandbox verification of pausing/resuming a multi-chunk HTTP download across a simulated app restart and confirming exact SHA-256 parity and zero `.tdm-part` corruption.
10. **Performance checks:** Compare `100 MiB` 1/4/8-chunk localhost throughput, Tokio worker responsiveness (zero blocking I/O warnings), and disk write amplification (`target <= 1.05x`) against Gate 38.1 baseline.
11. **Backward compatibility:** Existing `v1.0.9` `.tdm-part` sparse files and `download_chunks` byte ranges remain 100% compatible; legacy `v1.0.9` paused/failed jobs are read honestly without auto-retrying the `21` historical failed rows.
12. **Regression risks:** Moving disk writes off Tokio workers and changing `governor.rs` locking could alter chunk-stealing timing or backpressure; mitigated by bounded write queues, existing `speed_audit_tests` + `XFR-01..12`, and soak testing 4 concurrent transfers.
13. **Definition of Done:** `XFR-01..12` + SSRF redirect + `.torrent` traversal tests passing; zero governor permit leaks; zero Tokio blocking writes in `worker.rs`; throughput `>=` Gate 38.1 baseline; all workspace tests green.
14. **Rollback considerations:** Transfer changes are cleanly scoped to `engine/`, `v2/transfer.rs`, and `manager.rs` with zero breaking schema or file-format changes.
15. **Owner authorization boundary:** Requires independent owner authorization after Gate 38.1 review.
16. **Deliverables:** Hardened transfer engine + local HTTP fixture harness + `docs/reports/GATE38_5_TRANSFER_RESUME_REPORT.md`.

---

### Gate 38.6 — Media Processing Pipeline, Windows Job-Object `ProcessSupervisor`, FFprobe Verification & External Tools Runtime Hardening

1. **Objective:** Build `MediaProcessingPipeline` and the Windows Job-Object `ProcessSupervisor` so every external subprocess (`yt-dlp.exe`, `ffmpeg.exe`, `ffprobe.exe`) executes asynchronously without shell injection, drains stdout/stderr concurrently without 4 KiB pipe deadlocks, kills entire process trees on cancel/timeout/crash (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`), streams FFmpeg `-progress pipe:1`, enforces `-c copy` whenever compatible, performs explicit audio extraction (`mp3`/`m4a`/`opus`/`flac`), runs FFprobe structural verification before atomic `MoveFileExW` finalization, and closes all audited `tools/` runtime gaps.
2. **Current components to reuse:** `crates/tdm-core/src/tools/` (Ed25519 + OpenPGP verification, `ToolLeaseGuard`, `MoveFileExW` atomic activation — untouched cryptographically!), `hls/muxer.rs` concat escaping, `dash/muxer.rs`.
3. **Proposed files/modules:**
   - New: `crates/tdm-core/src/tools/supervisor.rs` (Windows Job Object + concurrent pipe drain + `64 KiB` stderr ring buffer + stall/hard timeouts)
   - New: `crates/tdm-core/src/v2/processing.rs` (`MediaProcessingPipeline`, FFmpeg `-progress pipe:1` parser, FFprobe verifier, `MoveFileExW` + `EXDEV` atomic publisher)
   - New: `crates/tdm-core/tests/{v2_processing_tests.rs,v2_supervisor_tests.rs}`
   - Modified: `crates/tdm-core/src/tools/{version.rs,manager.rs,activation.rs,providers.rs}`, `crates/tdm-core/src/hls/muxer.rs`, `crates/tdm-core/src/dash/muxer.rs`, `crates/tdm-core/src/resolver/downloader.rs`, `crates/tdm-core/src/manager.rs`.
4. **Interfaces and data contracts:** `ProcessSupervisor::spawn_supervised(spec: SubprocessSpec, cancel: CancellationToken, on_progress) -> Result<ProcessOutput, ProcessError>`, `MediaProcessingPipeline::run(plan: &TaskPlan, inputs: TransferArtifact, cancel, progress) -> Result<PublishedOutput, FailureInfo>`, `task_processing_steps` DB status persistence.
5. **Database impact:** Populates existing `task_processing_steps` table (created in Gate 38.1 `v2`) for auditable multi-stage processing checkpoints. Zero new schema migration required; `13` historical orphans untouched.
6. **Security considerations:** Threat `#5` & `#6` (per-task isolated staging `<temp_dir>/<task_id>/` eliminating greedy prefix scan `downloader.rs:509`, plus atomic `MoveFileExW(REPLACE_EXISTING | WRITE_THROUGH)` fixing non-atomic `remove_file` + `rename` in `manager.rs:3164`), Threat `#7` (no shell, explicit `arg()`, `--` separator, `\r\n\0` rejection), Threat `#16` (Job Object tree kill + pipe deadlock fix in `tools/version.rs:38-55` + async non-blocking muxers), Threat `#18` (`GetDiskFreeSpaceExW` muxing preflight `sum(inputs) + 512 MiB`), Threat `#20` (remove CWD fallback in `tools/activation.rs:216`, verify FFmpeg/FFprobe versions in `tools/manager.rs:1449`, cap `tools/providers.rs` download buffer before buffering, gate `arm_simulated_post_switch_failure` behind `#[cfg(any(test, feature = "test-hooks"))]`, keep External Tools manifest revision 2 untouched!).
7. **Implementation tasks:** Implement Win32 Job Object `ProcessSupervisor`; fix `tools/version.rs`, `tools/activation.rs`, `tools/manager.rs`, `tools/providers.rs`; replace blocking `Command::output()` in `hls/muxer.rs` and `dash/muxer.rs`; implement `v2/processing.rs` (`-c copy` mux/remux, MP3/M4A/Opus/FLAC extraction, optional subtitle/metadata/thumbnail attachment, FFprobe structural check, atomic `MoveFileExW` + cross-volume `EXDEV` staged copy); integrate `ToolLeaseGuard` across all processing stages.
8. **Automated tests:** `PRC-01` through `PRC-07`, Job Object child+grandchild zero-orphan kill test on Windows, `> 64 KiB` stdout+stderr simultaneous write non-deadlock test, `tools/activation.rs` CWD-rejection test, and FFmpeg/FFprobe version-mismatch rejection test.
9. **Manual QA:** Run isolated local synthetic MP4/WebM mux, remux, and MP3/M4A/Opus/FLAC audio-extraction jobs using the sandboxed FFmpeg/FFprobe binaries and inspect Task Manager / process tree (`0` orphans after mid-mux cancel).
10. **Performance checks:** Confirm `-c copy` mux overhead is I/O-bound (zero accidental re-encoding), atomic `MoveFileExW` `< 10 ms` on same volume, and Tokio runtime latency remains unaffected during FFmpeg execution.
11. **Backward compatibility:** Preserves `ExternalToolsManager` manifest v2 schema, pinned Ed25519 + OpenPGP keyring, `ToolLeaseGuard` concurrency semantics, and existing direct-HTTP single-file publish path.
12. **Regression risks:** Windows Job Object nesting on older Windows hosts or CI runners must tolerate parent job flags cleanly (Windows 8+ supports nested jobs natively, and `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` works cleanly on Windows 10/11); verify via `v2_supervisor_tests.rs`.
13. **Definition of Done:** `PRC-01..07` + Job-Object zero-orphan + pipe non-deadlock + `tools/` hardening tests passing; `0` blocking `Command::output()` calls on Tokio async paths; atomic publication verified; all workspace tests green.
14. **Rollback considerations:** Self-contained `tools/supervisor.rs` and `v2/processing.rs`; External Tools binaries and manifest revision 2 remain completely untouched.
15. **Owner authorization boundary:** Requires independent owner authorization after Gates 38.3 and 38.5 review.
16. **Deliverables:** `ProcessSupervisor`, `MediaProcessingPipeline`, hardened `tools/`, automated tests, and `docs/reports/GATE38_6_PROCESSING_SUPERVISOR_REPORT.md`.

---

### Gate 38.7 — Progress System V2, 14-Stage State Machine, Lag-Safe Event Bus & UI Integration

1. **Objective:** Implement `ProgressAggregator` (`TaskProgressEventV2` with strictly monotonic `seq: u64`, EWMA rate/ETA smoothing, strict unknown-size indeterminate handling, weighted multi-stage percentages with `100%` strictly after atomic `COMPLETED`), fix the critical `EventBus` lag-death bug (`src-tauri/src/lib.rs:253,363`), add authoritative `get_tasks_snapshot()`, reconcile startup crash states safely (`PROCESSING`/`FINALIZING` -> `FAILED recoverable`, never `COMPLETED`), and wire V2 multi-stage progress + rich inline error diagnostics into `DownloadTable.tsx` and `DownloadToast.tsx`.
2. **Current components to reuse:** `crates/tdm-core/src/events.rs`, `src-tauri/src/lib.rs`, `ui/src/App.tsx` (1 Hz `pendingProgressRef` batching), `ui/src/components/{DownloadTable.tsx,DownloadToast.tsx}`, `ui/src/ipc/tauriClient.ts` (from Gate 38.4).
3. **Proposed files/modules:**
   - New: `crates/tdm-core/src/v2/{state_machine.rs,progress.rs}`
   - New: `crates/tdm-core/tests/v2_progress_state_machine_tests.rs`
   - Modified: `crates/tdm-core/src/events.rs`, `crates/tdm-core/src/manager.rs` (startup reconciliation + state transition guard), `src-tauri/src/lib.rs` (lag-safe `match rx.recv().await` + `"tasks-resync-required"`), `src-tauri/src/commands.rs` (`get_tasks_snapshot`), `ui/src/state/useTasksStore.ts`, `ui/src/components/{DownloadTable.tsx,DownloadToast.tsx}`.
4. **Interfaces and data contracts:** `TaskProgressEventV2` (`event_version: 2`, `seq`, `stage`, `stage_status`, `stage_label`, `downloaded_bytes`, `total_bytes`, `instantaneous_bps`, `smoothed_bps`, `eta_seconds`, `completed_units`, `total_units`, `active_stream`, `stream_progress`, `retry_count`, `max_retries`, `next_retry_at`, `processing_percent`, `verification_status`, `overall_percent`, `error`, `timestamp_ms`), Tauri event `"tasks-resync-required"`, and command `get_tasks_snapshot() -> Vec<TaskSnapshotV2>`.
5. **Database impact:** Persists `v2_stage`, `failure_info_json`, and `progress_seq` (columns added in Gate 38.1 `v2`) on every lifecycle transition BEFORE broadcasting events. Zero new schema migration required.
6. **Security considerations:** Threat `#21` (eliminates silent EventBus drop of security/error/completion events); all `FailureInfo.user_message` and `technical_detail` pass through `redact_url_for_log()` before persistence or UI emission.
7. **Implementation tasks:** Implement strict transition table in `v2/state_machine.rs` (rejecting illegal transitions and enforcing `COMPLETED` only post-`FINALIZING`); implement EWMA `ProgressAggregator` (`dt = 500 ms`, `alpha = 0.30`, `Stalled` after `10 s`, strict `None` ETA when unknown total or `< 1024 B/s`); fix `src-tauri/src/lib.rs:253,363` lag loop; implement `get_tasks_snapshot()`; fix startup reconciliation (`DOWNLOADING` -> `PAUSED`, `PROCESSING`/`FINALIZING` -> `FAILED recoverable`); update `DownloadTable.tsx` & `DownloadToast.tsx` for indeterminate bars, multi-stage labels, `seq` gap resync, and actionable error messages + Retry CTA.
8. **Automated tests:** `DB-03`, `DB-04`, `UI-08`, `UI-09`, exhaustive state-transition validity tests, EWMA rate/ETA/unknown-total unit tests, forced `broadcast::RecvError::Lagged` recovery test proving UI listener survives and triggers `"tasks-resync-required"`, and `100%`-only-after-`COMPLETED` invariant test.
9. **Manual QA:** Observe real multi-stage progress in `DownloadToast.tsx` and `DownloadTable.tsx` across direct HTTP, unknown-total chunked stream, video+audio+FFmpeg merge, simulated stall/retry-wait, and mid-download failure -> Retry recovery.
10. **Performance checks:** Measure UI event dispatch rate under `4` concurrent downloads + `500`-row virtualized table (`<= 4 Hz` active toast, `<= 1 Hz` main table, `0` dropped terminal states, RSS `< 250 MiB` budget check).
11. **Backward compatibility:** Retains legacy Tauri event names or maps cleanly inside `tauriClient.ts`; legacy `downloads.state` column stays synchronized with `v2_stage` for SQLite & Companion `v1.0.11` compatibility.
12. **Regression risks:** Rapid state transitions (small `< 1 MiB` files finishing in `< 50 ms`) could race with `1 Hz` table throttling; mitigated by bypassing throttle immediately for terminal transitions (`COMPLETED`, `FAILED`, `CANCELED`, `PAUSED`) and verifying with `seq` ordering.
13. **Definition of Done:** Zero EventBus lag-death possible; `100%` strictly after `FINALIZING -> COMPLETED`; `DB-03`, `DB-04`, `UI-08`, `UI-09`, and all state-machine/EWMA/lag-resync tests green.
14. **Rollback considerations:** Additive `v2/{state_machine,progress}.rs` + `lib.rs` loop fix; existing `downloads.state` remains intact.
15. **Owner authorization boundary:** Requires independent owner authorization after Gates 38.4, 38.5, and 38.6 review.
16. **Deliverables:** `ProgressAggregator`, 14-stage state machine, lag-safe Tauri bridge, updated progress UI, and `docs/reports/GATE38_7_PROGRESS_STATE_MACHINE_REPORT.md`.

---

### Gate 38.8 — Browser Companion `v1.0.11` Compatibility Bridge, Named Pipe DACL & Localhost Hardening

1. **Objective:** Ensure 100% zero-breakage compatibility with the already-published **Browser Companion `v1.0.11`** across Chrome, Edge, and Firefox while routing Companion dispatches through V2's `DownloadInputController` + `DownloadTaskPlanner`, propagating real error results, hardening Named Pipe IPC with an explicit current-user-SID Windows DACL, adding lightweight per-endpoint localhost HTTP rate limiting, and exposing additive non-breaking V2 protocol capabilities.
2. **Current components to reuse:** `crates/tdm-native-host/src/` (`V106-SEC-01..04`: `constant_time_eq`, `Origin: null -> 403`, `EngineSpawnMutexGuard`, `reject_remote_clients(true)`, live `ServerTokenHandle`), `crates/tdm-core/src/api/server.rs`, unmodified published `extension/` (`v1.0.11`).
3. **Proposed files/modules:**
   - New: `crates/tdm-core/src/api/rate_limit.rs`, `crates/tdm-native-host/src/pipe_acl.rs` (Win32 `ConvertStringSecurityDescriptorToSecurityDescriptorW` / explicit user SID + `SYSTEM` DACL)
   - New: `crates/tdm-native-host/tests/v2_companion_compat_tests.rs`
   - Modified: `crates/tdm-core/src/api/{server.rs,models.rs}`, `crates/tdm-native-host/src/{lib.rs,main.rs,protocol.rs}`
   - *(Note: Companion `extension/` `v1.0.11` source bugs identified in audit — `content.js:1537` `.size` on `Array` and unenforced `extSettings.ask`/`alt` — are logged as optional future Companion `v1.0.12` backlog and NOT mutated here so Desktop V2 remains 100% compatible with unmodified published `v1.0.11`!)*
4. **Interfaces and data contracts:**
   - Strictly preserves `127.0.0.1:6800..=6803`, soft-auth `GET /api/v1/{ping,status,pair/status}` (`name == "TORI Download Manager"`), `X-Tori-Token`, exact `allowed_origins` (`jfnfgmcbgapcpieaonbaolgebjaejcdm`, `bflchfddfgkfglmjapohkjmldepflkbe`, `moz-extension://<uuid>`), `/api/v1/downloads`, `/api/v1/media/{resolve,download,playlist/*}`, and Native Messaging `com.tori.download_manager`.
   - Additive optional fields on `/api/v1/status` and Native Messaging `ping`: `protocol_version: 2`, `capabilities: { v2_formats, audio_extract, stage_progress, mix_warning }`, plus legacy `state` projection + additive `stage` field on task responses.
   - Real `Result` error propagation on `pause`/`resume`/`cancel`/`delete` in `tdm-native-host/src/lib.rs`.
5. **Database impact:** **ZERO** schema changes; Companion-dispatched tasks persist `TaskPlan` (`v2` schema) and respect `handoff_id` idempotent coalescing (`already_exists`).
6. **Security considerations:** Threat `#12` (redacted API logs, zero token echo), Threat `#13` (explicit current-user-SID + `SYSTEM` DACL on `\\.\pipe\tori-download-manager-ipc` + `reject_remote_clients(true)` + verified binary resolution), Threat `#14` (preserves all `V106-SEC-01..04` checks verbatim + adds per-endpoint token-bucket `429 Retry-After` rate limiting on `/api/v1/media/resolve`, `/downloads`, `/pair`), Desktop remains sole authority for SSRF, format IDs, and destination path confinement (never blindly trusting extension-supplied metadata).
7. **Implementation tasks:** Implement Win32 Named Pipe user-SID DACL in `pipe_acl.rs`; implement lightweight localhost `rate_limit.rs`; route `/api/v1/downloads`, `/api/v1/media/*`, and Native Messaging `start_download`/`open_playlist` through `DownloadInputController` + `DownloadTaskPlanner`; fix swallowed errors in `tdm-native-host/src/lib.rs`; emit legacy `state` + additive `stage` & `capabilities`.
8. **Automated tests:** `BR-04`, `BR-06`, `BR-07`, `BR-08` (wire-level protocol compatibility suite testing exact `v1.0.11` payloads), `V106-SEC-01..04` regression tests, Named Pipe DACL inspection test (verifying `SYSTEM` + current user SID only, rejecting `Everyone`/`Authenticated Users`), and HTTP `429` rate-limiter test.
9. **Manual QA:** Verify unmodified Companion `v1.0.11` protocol replay and Native Messaging `pair` / `start_download` / `open_playlist` in isolated sandbox pipe (`TORI_IPC_PIPE`).
10. **Performance checks:** Confirm Named Pipe `pair` + `/api/v1/status` round-trip latency remains `< 25 ms` locally and rate limiter adds `< 0.1 ms` overhead.
11. **Backward compatibility:** **100% zero-breakage compatibility** with unmodified published Chrome Web Store, Edge Add-ons, and Firefox AMO Companion `v1.0.11`.
12. **Regression risks:** Overly restrictive Named Pipe DACL could block Chromium/Firefox sandboxed native-messaging broker processes if current user SID or `ALL APPLICATION PACKAGES` interaction differs; verified directly in Gate 38.8 & Gate 38.9 against real Chrome, Edge, and Firefox binaries!
13. **Definition of Done:** All `V106-SEC-01..04` + `BR-04,06,07,08` + Named Pipe DACL + rate-limit tests green; zero Companion `v1.0.11` contract regressions.
14. **Rollback considerations:** Additive API fields and isolated `pipe_acl.rs`/`rate_limit.rs` modules; zero impact on installed `HKCU` Native Messaging manifests.
15. **Owner authorization boundary:** Requires independent owner authorization after Gate 38.7 review.
16. **Deliverables:** Hardened `CompanionBridge`, `pipe_acl.rs`, `rate_limit.rs`, protocol compatibility tests, and `docs/reports/GATE38_8_COMPANION_BRIDGE_REPORT.md`.

---

### Gate 38.9 — End-to-End Integration QA, Real Browsers, Cloned-DB Soak & Performance Regression Verification

1. **Objective:** Execute comprehensive end-to-end verification of the complete Download System V2 candidate inside strictly isolated `TORI_DATA_DIR` / `TORI_IPC_PIPE` sandboxes: full `7`-domain test matrix (`META`, `FMT`, `XFR`, `PRC`, `DB`, `BR`, `UI`), real Chrome/Edge/Firefox Companion `v1.0.11` verification (permanent AMO-signed XPI `4cd6d6fb...`, `xpinstall.signatures.required=true`), full cloned-DB migration & crash-recovery soak testing (verifying `56`/`531`/`7`/`3`/`36` + exact `13`-orphan fingerprint `587d73f4...`), and final measured performance comparison against the Gate 38.1 `v1.0.9` baseline.
2. **Current components to reuse:** Gate 37.13C isolated real-browser test methodology (ephemeral browser profiles + sandboxed Desktop instance), Gate 37.13A standalone SQLite snapshot (`fc61c0c5...`, cloned strictly into temp dir!), Gate 38.1 performance baseline harness, all automated test suites from Gates 38.1–38.8.
3. **Proposed files/modules:**
   - New: `scripts/qa/gate38_9_e2e_soak_runner.ps1` (isolated sandbox runner only — never touches live `%APPDATA%` or `D:\`)
   - New: `docs/reports/{GATE38_9_E2E_INTEGRATION_REPORT.md,GATE38_9_PERFORMANCE_COMPARISON_REPORT.md}`
   - *(Bug-fix commits only if Gate 38.9 uncovers defects; any fix requires re-running affected test domains cleanly.)*
4. **Interfaces and data contracts:** Freezes all V2 Rust/TS/SQLite/IPC/HTTP/Native-Messaging contracts for Release Candidate candidacy.
5. **Database impact:** Tested strictly on ephemeral **cloned copies** of the `v1.0.9` SQLite snapshot (`fc61c0c5...`). Zero mutation to live `%APPDATA%\tori-download-manager\tdm_storage.sqlite` or `D:\`.
6. **Security considerations:** Re-executes full 21-threat security verification matrix (SSRF + redirect + DNS rebinding, path traversal, `.torrent` traversal, CSP zero-violation check, Named Pipe DACL check across real Chrome/Edge/Firefox, `V106-SEC-01..04`, rate limiting, redacted logs, Job Object zero-orphan check).
7. **Implementation tasks:** Run full `cargo test --workspace` + `npm test` (Vitest) + `npm run build` (`"strict": true`); execute real isolated Chrome, Edge, and Firefox Companion `v1.0.11` checks (`BR-01..08`); run 4-concurrent-download soak + forced crash-during-`DOWNLOADING`/`PROCESSING`/`FINALIZING` recovery drills; run cloned-DB full `v0 -> v1 -> v2 -> v3` migration + `v1.0.9` read-back check; capture before-vs-after performance benchmarks vs Gate 38.1.
8. **Automated tests:** `100%` of `META-01..10`, `FMT-01..08`, `XFR-01..12`, `PRC-01..07`, `DB-01..06`, `BR-01..08`, `UI-01..10` passing with `0` failures and `0` skipped critical security checks.
9. **Manual QA:** Full interactive operator walkthrough of Add Download V2 (direct HTTP, progressive video, adaptive video+audio merge, Audio Only MP3/FLAC, Mix isolation, playlist, schedule, pause/resume, cancel, error/retry) in isolated sandbox build across Light/Dark themes and keyboard-only mode.
10. **Performance checks:** Publish side-by-side measured `v1.0.9` (Gate 38.1) vs `V2` (Gate 38.9) report covering extraction latency, dialog INP, `100 MiB` throughput, RSS/CPU across 4 concurrent jobs, write amplification (`<= 1.05x`), UI event rate (`<= 4 Hz` toast / `<= 1 Hz` table), and cold startup (`< 1.2 s`).
11. **Backward compatibility:** Proves 100% runtime interoperability with unmodified published Companion `v1.0.11` across real Chrome, Edge, and Firefox + 100% preservation of `v1.0.9` SQLite records and `13` historical orphans.
12. **Regression risks:** Any flaky timing in real-browser or crash-soak harnesses must be diagnosed to root cause (never masked by retrying blindly or weakening security assertions).
13. **Definition of Done:** `0` failed automated or security tests; real Chrome/Edge/Firefox `v1.0.11` PASS; cloned-DB `56`/`531`/`7`/`3`/`36` + `13`-orphan (`587d73f4...`) parity PASS; performance comparison shows zero regressions vs Gate 38.1 baseline; live host & `D:\` backup verified `100%` untouched.
14. **Rollback considerations:** Pre-packaging QA gate; zero impact on installed `v1.0.9` or release channels.
15. **Owner authorization boundary:** Requires independent owner authorization after Gate 38.8 review.
16. **Deliverables:** `docs/reports/GATE38_9_E2E_INTEGRATION_REPORT.md` and `docs/reports/GATE38_9_PERFORMANCE_COMPARISON_REPORT.md` + raw sanitized evidence logs.

---

### Gate 38.10 — Release Candidate Packaging, Clean-VM NSIS Upgrade QA & Release Readiness Sign-Off

1. **Objective:** Build the signed/unsigned local Release Candidate Windows NSIS installer (`v1.1.0-rc.1` or owner-chosen version), verify clean install AND upgrade from `v1.0.9` (both NSIS Path A `"Uninstall before installing"` and Path B `"Do not uninstall"`) inside an isolated clean Windows VM / sandbox with cloned `v1.0.9` SQLite + sparse `.tdm-part` fixtures, produce final SHA-256 checksums and release-readiness audit, and stop at an explicit **Owner Release Approval Gate** (NO automatic public release or website deployment!).
2. **Current components to reuse:** Verified `v1.0.9` Tauri + NSIS packaging pipeline (`src-tauri/tauri.conf.json`, `src-tauri/windows/hooks.nsh`), `ExternalToolsManager` manifest revision 2 (untouched unless separately authorized), Gate 37.13B/37.13C upgrade verification checklist.
3. **Proposed files/modules:**
   - Version bump files (ONLY upon explicit Gate 38.10 owner approval): `Cargo.toml` workspace/crate versions, `src-tauri/tauri.conf.json`, `ui/package.json`.
   - New: `docs/reports/GATE38_10_RELEASE_READINESS_REPORT.md`, `CHANGELOG.md` draft entry, SHA-256 manifest of RC installer artifacts.
4. **Interfaces and data contracts:** Freezes final `v1.1.0` desktop version string, `/api/v1/status` `desktop_version` + `protocol_version: 2`, and NSIS registry metadata (`DisplayVersion`, `UninstallString`, `InstallLocation`, Native Messaging manifests).
5. **Database impact:** Verifies clean upgrade migration (`v0 -> v1 -> v2 -> v3`) on cloned `v1.0.9` DB inside the clean VM/sandbox + verifies downgrade/rollback path (`pre_v2.sqlite` backup + `v1.0.9` backup restore). Live host DB untouched!
6. **Security considerations:** Final sign-off check: `cargo audit` / `npm audit` review (zero unaddressed high/critical advisories), strict CSP active in release bundle, zero debug/test hooks (`arm_simulated_post_switch_failure` compiled out of release binary!), zero secrets/PII in installer or docs, Ed25519/OpenPGP keyring integrity verified, and signing keys NEVER modified without authorization.
7. **Implementation tasks:** Bump version to owner-approved target; run clean `cargo tauri build`; verify release binary symbol/feature hygiene (no test hooks, CSP enabled); execute Clean-VM fresh install, `v1.0.9 -> RC` Path A & Path B upgrade, uninstall integrity, and post-upgrade Chrome/Edge/Firefox Companion `v1.0.11` smoke tests; compute SHA-256 hashes; publish Release Readiness Report.
8. **Automated tests:** Full workspace Rust tests (`--release` parity smoke), `ui/` Vitest + production Vite build, release binary CSP & test-hook absence verification, NSIS upgrade/uninstall metadata verification.
9. **Manual QA:** Clean-VM interactive NSIS Path A & Path B wizard walkthrough confirming zero `"Unable to uninstall!"` errors, intact cloned SQLite + sparse partial payloads, intact `HKCU` Native Messaging manifests, and working Desktop + Companion `v1.0.11`.
10. **Performance checks:** Final release-binary (`--release`) spot verification confirming startup `< 1.2 s`, installer size sanity, and zero debug overhead.
11. **Backward compatibility:** Confirmed in-place upgrade from `v1.0.9` (preserving `56` downloads, `531` chunks, `13` historical orphans, `21` sparse `.tdm-part` payloads, and `HKCU` Native Messaging) + 100% compatibility with published Companion `v1.0.11`.
12. **Regression risks:** NSIS hook regression or Windows SmartScreen/antivirus false positives on newly built binaries; mitigated by validating `hooks.nsh` in clean VM first and keeping owner's live host on stable `v1.0.9` with intact `D:\` backup until owner approves local upgrade separately.
13. **Definition of Done:** Clean-VM fresh install + `v1.0.9 -> RC` Path A & Path B PASS; `0` critical/high security findings; release binary verified free of test hooks; full SHA-256 artifact manifest recorded; `GATE 38.10 RELEASE READINESS COMPLETE — AWAITING EXPLICIT OWNER APPROVAL FOR LOCAL HOST UPGRADE / PUBLIC RELEASE`.
14. **Rollback considerations:** Live owner host remains untouched on verified `v1.0.9` with intact `D:\TORI-PreUpgrade-Backup\Gate37_13A\20261127_175823Z\` USB backup (`d538c5bb...`). RC artifacts remain strictly local until owner explicitly authorizes promotion.
15. **Owner authorization boundary:** Requires independent owner authorization after Gate 38.9 review to build RC and run Clean-VM QA. **DOES NOT authorize** upgrading the owner's live host, publishing GitHub Releases, deploying the website, modifying External Tools manifest revision 2, or publishing a new Browser Companion — each requires separate explicit owner approval.
16. **Deliverables:** Local RC NSIS installer + SHA-256 manifest, Clean-VM upgrade QA logs, `CHANGELOG.md` draft, and `docs/reports/GATE38_10_RELEASE_READINESS_REPORT.md`.

---

## 3. Summary Authorization Matrix

| Gate | Scope | Touches Code? | Touches Live Host / DB / `D:\`? | Touches Public Release? | Independent Owner Approval Required? |
| :--- | :--- | :---: | :---: | :---: | :---: |
| **38.0** | Read-only audit, V2 architecture & planning docs | No | No | No | **Completed (current gate)** |
| **38.1** | Branch off `af11fe2`, V2 types, SQLite `v1->v2`, security base, perf baseline | Yes (branch) | **NO** | **NO** | **YES — Next Recommended Gate** |
| **38.2** | `DownloadInputController`, `MediaDiscoveryCoordinator`, SQLite `v3` | Yes (branch) | **NO** | **NO** | **YES** |
| **38.3** | `NormalizedFormatCatalog`, immutable `DownloadTaskPlanner` | Yes (branch) | **NO** | **NO** | **YES** |
| **38.4** | Add Download V2 UI/UX, typed IPC, strict TS, Vitest, Tauri CSP | Yes (branch + devDeps) | **NO** | **NO** | **YES (+ explicit devDep approval)** |
| **38.5** | `TransferEngineCoordinator`, HTTP Range/Resume/Retry-After, SSRF, limits | Yes (branch) | **NO** | **NO** | **YES** |
| **38.6** | `MediaProcessingPipeline`, Job-Object `ProcessSupervisor`, FFprobe, `tools/` | Yes (branch) | **NO** | **NO** | **YES** |
| **38.7** | `ProgressAggregator`, 14-stage state machine, lag-safe EventBus, UI wiring | Yes (branch) | **NO** | **NO** | **YES** |
| **38.8** | `CompanionBridge` (`v1.0.11` compat), Named Pipe DACL, HTTP rate limits | Yes (branch) | **NO** | **NO** | **YES** |
| **38.9** | E2E integration QA, real Chrome/Edge/Firefox, cloned-DB soak & perf audit | QA + fixes | **NO** | **NO** | **YES** |
| **38.10** | Local RC NSIS build, Clean-VM Path A/B upgrade QA & release sign-off | Version bump | **NO** | **NO** | **YES (separate approval for live/public!)** |
