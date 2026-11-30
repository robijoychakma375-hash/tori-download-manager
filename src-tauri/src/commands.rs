use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use tauri::{Emitter, Manager, State};
use tdm_core::{ChunkRecord, DownloadCompletionOptions, DownloadJob, DownloadStatusDetails};

static AUTO_OPENED_PROGRESS_IDS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
static PROGRESS_WINDOW_CREATE_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

fn mark_auto_opened_once(id: &str) -> bool {
    let lock = AUTO_OPENED_PROGRESS_IDS.get_or_init(|| Mutex::new(HashSet::new()));
    let mut set = lock.lock().unwrap();
    if set.contains(id) {
        return false;
    }
    if set.len() > 2048 {
        set.clear();
    }
    set.insert(id.to_string());
    true
}

pub fn progress_window_label(id: &str) -> String {
    let mut clean = String::with_capacity(id.len());
    for ch in id.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            clean.push(ch);
        } else {
            clean.push('_');
        }
    }
    format!("progress_{}", clean)
}

fn always_on_top_enabled(manager: &tdm_core::DownloadManager) -> bool {
    if let Ok(Some(saved)) = manager.database().get_setting("app_settings") {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&saved) {
            if let Some(aot) = val.get("alwaysOnTop").and_then(|v| v.as_bool()) {
                return aot;
            }
        }
    }
    true
}

fn url_encode_query_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_' | b'.' | b'~') {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// Static PowerShell WinRT toast script reading title/body strictly from child process
/// environment variables via XML DOM text nodes — zero string interpolation, completely immune
/// to ASCII and Unicode quote (U+2018/U+2019/U+201A/U+201B) command injection and XML breakout.
#[cfg(windows)]
const WINDOWS_TOAST_PS_SCRIPT: &str = r#"[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null; [Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null; $xml = New-Object Windows.Data.Xml.Dom.XmlDocument; $xml.LoadXml('<toast><visual><binding template="ToastGeneric"><text></text><text></text></binding></visual></toast>'); $nodes = $xml.GetElementsByTagName('text'); $nodes.Item(0).AppendChild($xml.CreateTextNode([string]$env:TORI_NOTIFY_TITLE)) | Out-Null; $nodes.Item(1).AppendChild($xml.CreateTextNode([string]$env:TORI_NOTIFY_BODY)) | Out-Null; $toast = New-Object Windows.UI.Notifications.ToastNotification $xml; [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('TORI Download Manager').Show($toast)"#;

#[cfg(windows)]
fn sanitize_notification_text(s: &str) -> String {
    s.chars()
        .filter(|&c| c != '\0' && (c >= ' ' || c == '\t'))
        .take(256)
        .collect()
}

#[cfg(windows)]
fn dispatch_windows_toast(title: &str, body: &str) {
    let safe_title = sanitize_notification_text(title);
    let safe_body = sanitize_notification_text(body);
    std::thread::spawn(move || {
        let _ = silent_command("powershell.exe")
            .env("TORI_NOTIFY_TITLE", safe_title)
            .env("TORI_NOTIFY_BODY", safe_body)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                WINDOWS_TOAST_PS_SCRIPT,
            ])
            .output();
    });
}

pub fn send_desktop_notification(title: &str, body: &str) {
    crate::lifecycle::log_event(
        "NOTIFY",
        "DOWNLOAD_COMPLETE",
        &format!("title={}, body={}", title, body),
    );

    #[cfg(windows)]
    dispatch_windows_toast(title, body);
}

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
fn silent_command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    cmd
}

#[cfg(windows)]
fn silent_explorer_command() -> Command {
    silent_command("explorer")
}

use crate::state::AppState;

/// Validates a local filesystem path before passing it to Explorer or file readers.
/// Rejects empty paths, control chars, `..` traversal, and UNC / Windows device paths.
fn validate_local_shell_path(path: &str) -> Result<PathBuf, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("File path must not be empty".to_string());
    }
    tdm_core::DownloadManager::validate_destination_path(trimmed).map_err(|e| e.to_string())?;
    Ok(PathBuf::from(trimmed))
}

/// Returns `true` only if `path` does not carry an executable or script extension that should
/// never be auto-executed silently via `open_on_complete`.
pub fn is_auto_open_safe_extension(path: &str) -> bool {
    const DANGEROUS_EXTS: &[&str] = &[
        "exe",
        "msi",
        "msp",
        "bat",
        "cmd",
        "ps1",
        "psm1",
        "psd1",
        "vbs",
        "vbe",
        "js",
        "jse",
        "wsf",
        "wsh",
        "hta",
        "scr",
        "lnk",
        "com",
        "pif",
        "reg",
        "cpl",
        "msc",
        "jar",
        "dll",
        "inf",
        "scf",
        "url",
        "appref-ms",
        "msix",
        "appx",
    ];
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.trim().to_ascii_lowercase());
    match ext {
        Some(ref e) => !DANGEROUS_EXTS.contains(&e.as_str()),
        None => true,
    }
}

fn host_matches_domain(host: &str, domain: &str) -> bool {
    let h = host.trim().trim_end_matches('.').to_ascii_lowercase();
    let d = domain.to_ascii_lowercase();
    h == d || h.ends_with(&format!(".{}", d))
}

fn is_media_portal_url(url: &str) -> bool {
    let Ok(parsed) = tdm_core::resolver::validate_http_url_syntax(url) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let path = parsed.path().to_ascii_lowercase();

    (host_matches_domain(host, "youtube.com")
        && (path.starts_with("/watch") || path.starts_with("/shorts/")))
        || host_matches_domain(host, "youtu.be")
        || (host_matches_domain(host, "facebook.com")
            && (path.starts_with("/reel/")
                || path.starts_with("/watch")
                || path.contains("/videos/")
                || path.contains("/reel/")))
        || host_matches_domain(host, "fb.watch")
        || (host_matches_domain(host, "instagram.com")
            && (path.starts_with("/reel/") || path.starts_with("/p/")))
        || host_matches_domain(host, "vimeo.com")
        || host_matches_domain(host, "tiktok.com")
        || host_matches_domain(host, "twitter.com")
        || host_matches_domain(host, "x.com")
        || (host_matches_domain(host, "reddit.com") && path.starts_with("/r/"))
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn create_download(
    url: String,
    destination: Option<String>,
    priority: Option<String>,
    referer: Option<String>,
    user_agent: Option<String>,
    scheduled_at: Option<String>,
    start_immediately: Option<bool>,
    state: State<'_, AppState>,
) -> Result<DownloadJob, String> {
    if let Some(ref d) = destination {
        tdm_core::DownloadManager::validate_destination_path(d).map_err(|e| e.to_string())?;
    }

    let prio = match priority.as_deref() {
        Some(p) => p.parse::<tdm_core::Priority>().unwrap_or_default(),
        None => tdm_core::Priority::Normal,
    };

    let clean_referer = referer
        .as_deref()
        .and_then(|r| tdm_core::sanitize_and_validate_referer(r, &url));

    let clean_user_agent = user_agent
        .as_deref()
        .and_then(tdm_core::sanitize_and_validate_user_agent);

    let parsed_sched = scheduled_at
        .as_deref()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.with_timezone(&chrono::Utc));

    let start_now = start_immediately.unwrap_or(true);
    let job = if is_media_portal_url(&url) {
        let dest_dir = state
            .manager
            .resolve_destination_folder("media_download.mp4", destination.as_deref());
        state
            .manager
            .create_managed_media_download_with_all_options_scheduled_and_start(
                &url,
                "best",
                "media_download.mp4",
                &dest_dir,
                prio,
                None,
                clean_referer,
                clean_user_agent,
                parsed_sched,
                start_now,
            )
            .await
            .map_err(|e| e.to_string())?
    } else {
        state
            .manager
            .create_download_to_destination(
                &url,
                destination.as_deref(),
                prio,
                clean_referer,
                clean_user_agent,
                parsed_sched,
            )
            .await
            .map_err(|e| e.to_string())?
    };

    // Auto-start download upon creation unless scheduled or explicitly queued/paused
    if job.state != tdm_core::JobState::Scheduled {
        if start_now {
            state
                .manager
                .start_download(&job.id)
                .map_err(|e| e.to_string())?;
        } else if job.state != tdm_core::JobState::Paused {
            let _ = state.manager.pause_download(&job.id);
        }
    }

    Ok(job)
}

#[tauri::command]
pub async fn set_download_priority(
    id: String,
    priority: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let prio = priority
        .parse::<tdm_core::Priority>()
        .map_err(|_| "Invalid priority value".to_string())?;
    state
        .manager
        .set_priority(&id, prio)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn start_download(id: String, state: State<'_, AppState>) -> Result<(), String> {
    state.manager.start_download(&id).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn stop_recording(id: String, state: State<'_, AppState>) -> Result<(), String> {
    state.manager.stop_recording(&id).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn pause_download(id: String, state: State<'_, AppState>) -> Result<(), String> {
    state.manager.pause_download(&id).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn resume_download(id: String, state: State<'_, AppState>) -> Result<(), String> {
    state.manager.start_download(&id).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn cancel_download(id: String, state: State<'_, AppState>) -> Result<(), String> {
    state
        .manager
        .cancel_download(&id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn retry_download(id: String, state: State<'_, AppState>) -> Result<(), String> {
    state.manager.retry_download(&id).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn list_downloads(state: State<'_, AppState>) -> Result<Vec<DownloadJob>, String> {
    state.manager.list_downloads().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_download(
    id: String,
    delete_files: bool,
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .manager
        .delete_download(&id, delete_files)
        .map_err(|e| e.to_string())?;

    let label = progress_window_label(&id);
    if let Some(win) = app.get_webview_window(&label) {
        let _ = win.close();
    }
    let _ = app.emit("download-deleted", &id);
    Ok(())
}

#[tauri::command]
pub async fn delete_downloads(
    ids: Vec<String>,
    delete_files: bool,
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<String>, String> {
    let mut deleted = Vec::new();
    for id in ids {
        if state.manager.delete_download(&id, delete_files).is_ok() {
            let label = progress_window_label(&id);
            if let Some(win) = app.get_webview_window(&label) {
                let _ = win.close();
            }
            let _ = app.emit("download-deleted", &id);
            deleted.push(id);
        }
    }
    Ok(deleted)
}

#[tauri::command]
pub async fn open_folder(path: String) -> Result<(), String> {
    let p = validate_local_shell_path(&path)?;
    if p.exists() {
        #[cfg(target_os = "windows")]
        {
            silent_explorer_command()
                .arg("/select,")
                .arg(&p)
                .spawn()
                .map_err(|e| e.to_string())?;
        }
        #[cfg(not(target_os = "windows"))]
        {
            let parent = p.parent().unwrap_or(&p);
            Command::new("xdg-open")
                .arg(parent)
                .spawn()
                .map_err(|e| e.to_string())?;
        }
    } else if let Some(parent) = p.parent() {
        if parent.exists() {
            #[cfg(target_os = "windows")]
            {
                silent_explorer_command()
                    .arg(parent)
                    .spawn()
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn get_default_download_dir(state: State<'_, AppState>) -> Result<String, String> {
    if let Some(dir) = state.manager.default_download_dir() {
        if !dir.trim().is_empty() {
            return Ok(dir);
        }
    }
    Ok(get_default_download_path().to_string_lossy().to_string())
}

#[tauri::command]
pub async fn get_download_chunks(
    id: String,
    state: State<'_, AppState>,
) -> Result<Vec<ChunkRecord>, String> {
    state.manager.get_chunks(&id).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn open_file(path: String) -> Result<(), String> {
    let p = validate_local_shell_path(&path)?;
    if p.exists() {
        #[cfg(target_os = "windows")]
        {
            silent_explorer_command()
                .arg(&p)
                .spawn()
                .map_err(|e| e.to_string())?;
        }
        #[cfg(not(target_os = "windows"))]
        {
            Command::new("xdg-open")
                .arg(&p)
                .spawn()
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    } else {
        Err("File does not exist on disk".to_string())
    }
}

#[tauri::command]
pub async fn verify_checksum(path: String) -> Result<String, String> {
    let p = validate_local_shell_path(&path)?;
    tokio::task::spawn_blocking(move || {
        let meta = std::fs::metadata(&p).map_err(|_| "File does not exist on disk".to_string())?;
        if !meta.is_file() {
            return Err("Path is not a regular file".to_string());
        }
        use sha2::{Digest, Sha256};
        let mut file = std::fs::File::open(&p).map_err(|e| e.to_string())?;
        let mut hasher = Sha256::new();
        std::io::copy(&mut file, &mut hasher).map_err(|e| e.to_string())?;
        let hash = hasher.finalize();
        Ok(hex::encode(hash))
    })
    .await
    .map_err(|e| format!("Checksum task failed: {}", e))?
}

#[tauri::command]
pub async fn open_data_folder() -> Result<(), String> {
    let data_dir = if let Ok(app_data) = std::env::var("APPDATA") {
        PathBuf::from(app_data).join("tori-download-manager")
    } else {
        PathBuf::from(".tdm-data")
    };
    if !data_dir.exists() {
        let _ = std::fs::create_dir_all(&data_dir);
    }
    #[cfg(target_os = "windows")]
    {
        silent_explorer_command()
            .arg(&data_dir)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub fn get_app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
pub fn get_active_downloads_count(state: State<'_, AppState>) -> usize {
    state.manager.active_downloads_count()
}

#[tauri::command]
pub async fn open_external_url(url: String) -> Result<(), String> {
    let parsed = tdm_core::resolver::validate_http_url_syntax(&url)
        .map_err(|_| "Only valid http and https URLs are supported".to_string())?;
    let safe_url = parsed.to_string();
    #[cfg(target_os = "windows")]
    {
        silent_command("rundll32")
            .args(["url.dll,FileProtocolHandler", &safe_url])
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        Command::new("xdg-open")
            .arg(&safe_url)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[tauri::command]
pub fn get_third_party_licenses() -> Result<String, String> {
    let candidates = [
        PathBuf::from("resources").join("LICENSE-THIRD-PARTY.txt"),
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("LICENSE-THIRD-PARTY.txt")))
            .unwrap_or_default(),
        std::env::current_exe()
            .ok()
            .and_then(|p| {
                p.parent()
                    .map(|d| d.join("resources").join("LICENSE-THIRD-PARTY.txt"))
            })
            .unwrap_or_default(),
    ];
    for c in candidates {
        if c.exists() {
            if let Ok(content) = std::fs::read_to_string(&c) {
                return Ok(content);
            }
        }
    }
    Ok(include_str!("../../resources/LICENSE-THIRD-PARTY.txt").to_string())
}

#[tauri::command]
pub async fn check_extension_status(state: State<'_, AppState>) -> Result<bool, String> {
    let db = state.manager.database();
    if let Ok(Some(ts_str)) = db.get_setting("last_extension_ping") {
        if let Ok(ts) = chrono::DateTime::parse_from_rfc3339(&ts_str) {
            let now = chrono::Utc::now();
            let diff = (now - ts.with_timezone(&chrono::Utc)).num_seconds();
            if diff < 120 {
                return Ok(true);
            }
        }
    }
    let manifest_path = tdm_native_host::registry::get_manifest_path();
    Ok(manifest_path.exists())
}

#[tauri::command]
pub async fn register_native_host() -> Result<(), String> {
    tdm_native_host::register_host(None).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn frontend_ready(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    crate::lifecycle::log_event("FRONTEND", "READY", "Frontend reported visual readiness");
    state.manager.set_frontend_playlist_ready(true);
    let has_pending_playlist = !state
        .manager
        .pending_playlist_requests_snapshot()
        .is_empty();
    if has_pending_playlist
        || !state
            .is_minimized_launch
            .load(std::sync::atomic::Ordering::SeqCst)
    {
        if has_pending_playlist {
            state
                .is_minimized_launch
                .store(false, std::sync::atomic::Ordering::SeqCst);
        }
        crate::tray::show_main_window(&app);
    }
    Ok(())
}

#[tauri::command]
pub async fn take_pending_playlist_requests(
    state: State<'_, AppState>,
) -> Result<Vec<tdm_core::PendingPlaylistRequest>, String> {
    state.manager.set_frontend_playlist_ready(true);
    Ok(state.manager.take_pending_playlist_requests())
}

#[tauri::command]
pub async fn acknowledge_playlist_modal(
    request_id: String,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    Ok(state.manager.acknowledge_playlist_modal(&request_id))
}

#[tauri::command]
pub async fn show_main_window(app: tauri::AppHandle) -> Result<(), String> {
    crate::tray::show_main_window(&app);
    Ok(())
}

#[tauri::command]
pub async fn hide_main_window(app: tauri::AppHandle) -> Result<(), String> {
    crate::tray::hide_main_window(&app);
    Ok(())
}

#[tauri::command]
pub async fn window_minimize(window: tauri::Window) -> Result<(), String> {
    let res = window.minimize().map_err(|e| e.to_string());
    crate::lifecycle::trim_memory();
    res
}

#[tauri::command]
pub async fn window_maximize(window: tauri::Window) -> Result<(), String> {
    if window.is_maximized().map_err(|e| e.to_string())? {
        window.unmaximize().map_err(|e| e.to_string())
    } else {
        window.maximize().map_err(|e| e.to_string())
    }
}

#[tauri::command]
pub async fn window_close(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let close_to_tray = crate::tray::is_close_to_tray_enabled(&state.manager);
    crate::lifecycle::log_event(
        "WINDOW",
        "WINDOW_CLOSE_COMMAND",
        &format!("label={}, close_to_tray={}", window.label(), close_to_tray),
    );
    if window.label() == "main" {
        if close_to_tray {
            let app = window.app_handle().clone();
            crate::tray::hide_main_window(&app);
            Ok(())
        } else {
            let app = window.app_handle().clone();
            crate::tray::perform_clean_exit(&app, &state.manager);
            Ok(())
        }
    } else {
        window.close().map_err(|e| e.to_string())
    }
}

#[tauri::command]
pub async fn exit_app(
    app: tauri::AppHandle,
    force: Option<bool>,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let is_force = force.unwrap_or(false);
    let active = crate::tray::count_active_downloads(&state.manager);
    crate::lifecycle::log_event(
        "APP",
        "EXIT_APP_COMMAND",
        &format!("force={}, active_downloads={}", is_force, active),
    );
    if !is_force && active > 0 {
        return Err("active_downloads".to_string());
    }
    app.exit(0);
    Ok(())
}

pub fn apply_settings_to_manager(
    manager: &tdm_core::DownloadManager,
    settings: &serde_json::Value,
) {
    if let Some(con) = settings.get("con").and_then(|v| v.as_u64()) {
        manager.set_max_connections_per_download(con as usize);
    }
    if let Some(maxa) = settings.get("maxa").and_then(|v| v.as_u64()) {
        manager.set_max_active_jobs(maxa as usize);
    }
    if let Some(retries) = settings.get("retries").and_then(|v| v.as_u64()) {
        manager.set_max_retries(retries as usize);
    }
    if let Some(dyn_seg) = settings.get("dyn").and_then(|v| v.as_bool()) {
        manager.set_dynamic_segmentation(dyn_seg);
    }
    if let Some(dir) = settings.get("dir").and_then(|v| v.as_str()) {
        let trimmed = dir.trim();
        if !trimmed.is_empty()
            && tdm_core::DownloadManager::validate_destination_path(trimmed).is_ok()
        {
            manager.set_default_download_dir(Some(trimmed.to_string()));
        }
    }
    if let Some(sort) = settings.get("sort").and_then(|v| v.as_bool()) {
        manager.set_use_category_by_default(sort);
    }

    // Bandwidth limiter
    let lim_mode = settings
        .get("limMode")
        .and_then(|v| v.as_str())
        .unwrap_or("off");
    if lim_mode == "on" {
        let lim_v = settings.get("limV").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let lim_u = settings
            .get("limU")
            .and_then(|v| v.as_str())
            .unwrap_or("MiB/s");
        let mult: f64 = if lim_u == "KiB/s" {
            1024.0
        } else {
            1024.0 * 1024.0
        };
        let bps = (lim_v * mult).max(1024.0) as u64;
        manager.set_speed_limit(bps);
    } else {
        manager.set_speed_limit(0);
    }

    // Minimum part size
    if let Some(mps) = settings.get("mps").and_then(|v| v.as_f64()) {
        let mps_u = settings
            .get("mpsU")
            .and_then(|v| v.as_str())
            .unwrap_or("MiB");
        let mult: f64 = if mps_u == "KiB" {
            1024.0
        } else {
            1024.0 * 1024.0
        };
        let split_size = (mps * mult).max(65536.0) as u64;
        manager.set_min_split_size(split_size);
    }
}

#[tauri::command]
pub async fn update_engine_settings(
    settings: serde_json::Value,
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    apply_settings_to_manager(&state.manager, &settings);
    let serialized = serde_json::to_string(&settings).map_err(|e| e.to_string())?;
    state
        .manager
        .database()
        .set_setting("app_settings", &serialized)
        .map_err(|e| e.to_string())?;
    let aot = settings
        .get("alwaysOnTop")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    for (label, win) in app.webview_windows() {
        if label.starts_with("progress_") {
            let _ = win.set_always_on_top(aot);
        }
    }
    let _ = app.emit("settings-updated", &settings);
    if let Some(close_to_tray) = settings.get("closeToTray").and_then(|v| v.as_bool()) {
        crate::lifecycle::log_event(
            "SETTINGS",
            "CLOSE_TO_TRAY_UPDATED",
            &format!("enabled={}", close_to_tray),
        );
    }
    Ok(())
}

#[tauri::command]
pub async fn get_engine_settings(
    state: State<'_, AppState>,
) -> Result<Option<serde_json::Value>, String> {
    match state
        .manager
        .database()
        .get_setting("app_settings")
        .map_err(|e| e.to_string())?
    {
        Some(s) => {
            let val: serde_json::Value = serde_json::from_str(&s).map_err(|e| e.to_string())?;
            Ok(Some(val))
        }
        None => Ok(None),
    }
}

#[tauri::command]
pub async fn get_browser_integration_info(
    state: State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let db = state.manager.database();
    let port = tdm_native_host::server::get_configured_port(db);
    let active_port = db
        .get_setting("active_server_port")
        .ok()
        .flatten()
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(port);
    let token = tdm_native_host::server::get_or_create_token(db);

    let is_extension_active = if let Ok(Some(ts_str)) = db.get_setting("last_extension_ping") {
        if let Ok(ts) = chrono::DateTime::parse_from_rfc3339(&ts_str) {
            let now = chrono::Utc::now();
            let diff = (now - ts.with_timezone(&chrono::Utc)).num_seconds();
            diff < 120
        } else {
            false
        }
    } else {
        false
    };

    Ok(serde_json::json!({
        "port": port,
        "active_port": active_port,
        "token": token,
        "status": "running",
        "extension_active": is_extension_active
    }))
}

#[tauri::command]
pub async fn regenerate_pairing_token(state: State<'_, AppState>) -> Result<String, String> {
    let db = state.manager.database();
    let u1 = uuid::Uuid::new_v4();
    let u2 = uuid::Uuid::new_v4();
    let token = format!(
        "tori_{}{}",
        hex::encode(&u1.as_bytes()[..8]),
        hex::encode(&u2.as_bytes()[..8])
    );
    db.set_setting("browser_integration_token", &token)
        .map_err(|e| e.to_string())?;

    if let Ok(Some(saved)) = db.get_setting("app_settings") {
        if let Ok(mut val) = serde_json::from_str::<serde_json::Value>(&saved) {
            if let Some(obj) = val.as_object_mut() {
                obj.insert("key".to_string(), serde_json::Value::String(token.clone()));
                if let Ok(serialized) = serde_json::to_string(&val) {
                    let _ = db.set_setting("app_settings", &serialized);
                }
            }
        }
    }

    if let Some(handle) = state.server_token_handle.read().await.as_ref() {
        handle.update_token(token.clone()).await;
    }

    Ok(token)
}

#[tauri::command]
pub async fn get_download(
    id: String,
    state: State<'_, AppState>,
) -> Result<Option<DownloadJob>, String> {
    state.manager.get_download(&id).map_err(|e| e.to_string())
}

pub async fn open_progress_window_internal(
    app: &tauri::AppHandle,
    manager: &tdm_core::DownloadManager,
    id: &str,
    force: bool,
) -> Result<(), String> {
    let create_lock = PROGRESS_WINDOW_CREATE_LOCK.get_or_init(|| tokio::sync::Mutex::new(()));
    let _guard = create_lock.lock().await;

    let mut initial_theme: Option<String> = None;
    let mut initial_accent: Option<String> = None;
    let mut popup_mode = "always".to_string();

    if let Ok(Some(saved)) = manager.database().get_setting("app_settings") {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&saved) {
            if let Some(mode) = val.get("showDownloadPopup").and_then(|v| v.as_str()) {
                popup_mode = mode.to_string();
            }
            if let Some(t) = val.get("theme").and_then(|v| v.as_str()) {
                if matches!(t, "light" | "dark" | "system") {
                    initial_theme = Some(t.to_string());
                }
            }
            if let Some(a) = val.get("accent").and_then(|v| v.as_str()) {
                if matches!(a, "indigo" | "ocean" | "emerald" | "rose") {
                    initial_accent = Some(a.to_string());
                }
            }
        }
    }

    let job = manager
        .get_download(id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Job {} not found", id))?;

    let is_minimized_launch = app
        .try_state::<crate::AppState>()
        .map(|s| {
            s.is_minimized_launch
                .load(std::sync::atomic::Ordering::SeqCst)
        })
        .unwrap_or(false);

    if let Err(reason) = tdm_core::should_auto_open_progress_window(
        job.state,
        &popup_mode,
        force,
        is_minimized_launch,
    ) {
        crate::lifecycle::log_event(
            "PROGRESS_WINDOW",
            "SKIPPED",
            &format!("id={}, state={:?}, reason={}", id, job.state, reason),
        );
        return Ok(());
    }

    if !force && popup_mode == "on_start" && !mark_auto_opened_once(id) {
        crate::lifecycle::log_event(
            "PROGRESS_WINDOW",
            "SKIPPED",
            &format!("id={}, reason=already_auto_opened_on_start", id),
        );
        return Ok(());
    }

    let always_on_top = always_on_top_enabled(manager);
    let label = progress_window_label(id);
    if let Some(win) = app.get_webview_window(&label) {
        let _ = win.set_always_on_top(always_on_top);
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        if force {
            let _ = app.emit_to(&label, "progress-restore-full", id);
        }
        crate::lifecycle::log_event(
            "PROGRESS_WINDOW",
            "REUSE",
            &format!("label={}, id={}, force={}", label, id, force),
        );
        return Ok(());
    }

    let open_count = app
        .webview_windows()
        .keys()
        .filter(|k| k.starts_with("progress_"))
        .count();

    let mut url = format!(
        "index.html?window=toast&id={}",
        url_encode_query_component(id)
    );
    if let Some(t) = initial_theme {
        url.push_str(&format!("&theme={}", t));
    }
    if let Some(a) = initial_accent {
        url.push_str(&format!("&accent={}", a));
    }

    let initial_pct = match job.total_bytes {
        Some(tot) if tot > 0 => ((job.downloaded_bytes as f64 / tot as f64) * 100.0)
            .floor()
            .clamp(0.0, 100.0) as u32,
        _ => 0,
    };
    let title = match job.state {
        tdm_core::JobState::Completed => "Download complete".to_string(),
        tdm_core::JobState::Failed => "Download failed".to_string(),
        _ => format!("{}% {}", initial_pct, job.filename),
    };

    let initial_width = 460.0;
    let initial_height = 382.0;

    let mut builder =
        tauri::WebviewWindowBuilder::new(app, &label, tauri::WebviewUrl::App(url.into()))
            .title(title)
            .inner_size(initial_width, initial_height)
            .min_inner_size(360.0, 34.0)
            .max_inner_size(720.0, 760.0)
            .always_on_top(always_on_top)
            .decorations(false)
            .transparent(false)
            .skip_taskbar(false)
            .focused(force)
            .resizable(false)
            .shadow(true);

    let (saved_x, saved_y) =
        if let Ok(Some(saved)) = manager.database().get_setting("toast_window_position") {
            if let Ok(pos) = serde_json::from_str::<ToastPosition>(&saved) {
                if pos.is_manual
                    && !(pos.x >= 239.0 && pos.x <= 241.0 && pos.y >= 179.0 && pos.y <= 181.0)
                {
                    (Some(pos.x), Some(pos.y))
                } else {
                    let _ = manager.database().set_setting("toast_window_position", "");
                    (None, None)
                }
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };

    let cascade = (open_count.min(6) as f64) * 26.0;
    let (base_x, base_y) = match (saved_x, saved_y) {
        (Some(sx), Some(sy)) => (Some(sx + cascade), Some(sy + cascade)),
        _ => (None, None),
    };
    let (mut x, mut y) =
        get_clamped_toast_position(app, base_x, base_y, initial_width, initial_height);
    if saved_x.is_none() && cascade > 0.0 {
        x = (x - cascade).max(16.0);
        y = (y - cascade).max(16.0);
    }
    builder = builder.position(x, y);

    let _win = builder
        .build()
        .map_err(|e| format!("Failed to create progress window: {}", e))?;

    crate::lifecycle::log_event(
        "PROGRESS_WINDOW",
        "OPEN",
        &format!(
            "label={}, id={}, filename={}, mode={}, force={}, always_on_top={}",
            label, id, job.filename, popup_mode, force, always_on_top
        ),
    );

    Ok(())
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
struct ToastPosition {
    x: f64,
    y: f64,
    #[serde(default)]
    is_manual: bool,
}

#[cfg(target_os = "windows")]
#[allow(clippy::upper_case_acronyms)]
mod win_workarea {
    #[repr(C)]
    #[derive(Copy, Clone, Debug)]
    pub struct RECT {
        pub left: i32,
        pub top: i32,
        pub right: i32,
        pub bottom: i32,
    }

    #[repr(C)]
    pub struct POINT {
        pub x: i32,
        pub y: i32,
    }

    #[repr(C)]
    pub struct MONITORINFO {
        pub cb_size: u32,
        pub rc_monitor: RECT,
        pub rc_work: RECT,
        pub dw_flags: u32,
    }

    extern "system" {
        pub fn MonitorFromPoint(pt: POINT, dw_flags: u32) -> isize;
        pub fn GetMonitorInfoW(h_monitor: isize, lpmi: *mut MONITORINFO) -> i32;
        pub fn SystemParametersInfoW(
            ui_action: u32,
            ui_param: u32,
            pv_param: *mut std::ffi::c_void,
            f_win_ini: u32,
        ) -> i32;
    }

    pub fn get_primary_work_area() -> Option<(f64, f64, f64, f64)> {
        unsafe {
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if SystemParametersInfoW(
                0x0030, // SPI_GETWORKAREA
                0,
                &mut rect as *mut _ as *mut std::ffi::c_void,
                0,
            ) != 0
            {
                Some((
                    rect.left as f64,
                    rect.top as f64,
                    rect.right as f64,
                    rect.bottom as f64,
                ))
            } else {
                None
            }
        }
    }

    pub fn get_work_area_at(x: i32, y: i32) -> Option<(f64, f64, f64, f64)> {
        unsafe {
            let pt = POINT { x, y };
            let h_mon = MonitorFromPoint(pt, 1 /* MONITOR_DEFAULTTOPRIMARY */);
            if h_mon != 0 {
                let mut mi = MONITORINFO {
                    cb_size: std::mem::size_of::<MONITORINFO>() as u32,
                    rc_monitor: RECT {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    },
                    rc_work: RECT {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    },
                    dw_flags: 0,
                };
                if GetMonitorInfoW(h_mon, &mut mi) != 0 {
                    return Some((
                        mi.rc_work.left as f64,
                        mi.rc_work.top as f64,
                        mi.rc_work.right as f64,
                        mi.rc_work.bottom as f64,
                    ));
                }
            }
            get_primary_work_area()
        }
    }
}

fn get_clamped_toast_position(
    app: &tauri::AppHandle,
    preferred_x: Option<f64>,
    preferred_y: Option<f64>,
    width: f64,
    height: f64,
) -> (f64, f64) {
    let monitors = app.available_monitors().unwrap_or_default();

    if let (Some(px), Some(py)) = (preferred_x, preferred_y) {
        let primary = app.primary_monitor().ok().flatten();
        let best_monitor = monitors
            .iter()
            .find(|m| {
                let scale = m.scale_factor();
                let pos = m.position();
                let size = m.size();
                let left = pos.x as f64 / scale;
                let top = pos.y as f64 / scale;
                let right = left + (size.width as f64 / scale);
                let bottom = top + (size.height as f64 / scale);
                px >= left && px <= right && py >= top && py <= bottom
            })
            .or(primary.as_ref())
            .or_else(|| monitors.first());

        let scale = best_monitor.map(|m| m.scale_factor()).unwrap_or(1.0);

        #[cfg(target_os = "windows")]
        let work_area = win_workarea::get_work_area_at((px * scale) as i32, (py * scale) as i32);
        #[cfg(not(target_os = "windows"))]
        let work_area: Option<(f64, f64, f64, f64)> = None;

        if let Some((wl, wt, wr, wb)) = work_area {
            let work_left = wl / scale;
            let work_top = wt / scale;
            let work_right = wr / scale;
            let work_bottom = wb / scale;

            let min_x = work_left + 8.0;
            let max_x = (work_right - width - 8.0).max(min_x);
            let min_y = work_top + 8.0;
            let max_y = (work_bottom - height - 8.0).max(min_y);

            (px.clamp(min_x, max_x), py.clamp(min_y, max_y))
        } else if let Some(mon) = best_monitor {
            let scale = mon.scale_factor();
            let pos = mon.position();
            let size = mon.size();
            let left = pos.x as f64 / scale;
            let top = pos.y as f64 / scale;
            let mon_w = size.width as f64 / scale;
            let mon_h = size.height as f64 / scale;

            let min_x = left + 8.0;
            let max_x = (left + mon_w - width - 8.0).max(min_x);
            let min_y = top + 8.0;
            let max_y = (top + mon_h - height - 8.0).max(min_y);

            (px.clamp(min_x, max_x), py.clamp(min_y, max_y))
        } else {
            (px, py)
        }
    } else {
        let primary = app
            .primary_monitor()
            .ok()
            .flatten()
            .or_else(|| monitors.into_iter().next());
        let scale = primary.as_ref().map(|m| m.scale_factor()).unwrap_or(1.0);

        #[cfg(target_os = "windows")]
        let work_area = win_workarea::get_primary_work_area();
        #[cfg(not(target_os = "windows"))]
        let work_area: Option<(f64, f64, f64, f64)> = None;

        if let Some((wl, wt, wr, wb)) = work_area {
            let work_left = wl / scale;
            let work_top = wt / scale;
            let work_right = wr / scale;
            let work_bottom = wb / scale;
            let x = (work_right - width - 8.0).max(work_left + 8.0);
            let y = (work_bottom - height - 8.0).max(work_top + 8.0);
            (x, y)
        } else if let Some(mon) = primary {
            let pos = mon.position();
            let size = mon.size();
            let mon_left = pos.x as f64 / scale;
            let mon_top = pos.y as f64 / scale;
            let mon_w = size.width as f64 / scale;
            let mon_h = size.height as f64 / scale;
            let x = (mon_left + mon_w - width - 8.0).max(mon_left + 8.0);
            let y = (mon_top + mon_h - height - 8.0).max(mon_top + 8.0);
            (x, y)
        } else {
            (100.0, 100.0)
        }
    }
}

#[tauri::command]
pub async fn save_toast_position(x: f64, y: f64, state: State<'_, AppState>) -> Result<(), String> {
    let pos = ToastPosition {
        x,
        y,
        is_manual: true,
    };
    let json = serde_json::to_string(&pos).map_err(|e| e.to_string())?;
    state
        .manager
        .database()
        .set_setting("toast_window_position", &json)
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn save_toast_size(width: f64, state: State<'_, AppState>) -> Result<(), String> {
    let clamped = width.clamp(384.0, 744.0);
    state
        .manager
        .database()
        .set_setting("toast_preferred_width", &clamped.to_string())
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn get_toast_size(state: State<'_, AppState>) -> Result<Option<f64>, String> {
    if let Ok(Some(s)) = state
        .manager
        .database()
        .get_setting("toast_preferred_width")
    {
        if let Ok(w) = s.parse::<f64>() {
            return Ok(Some(w.clamp(384.0, 744.0)));
        }
    }
    Ok(None)
}

#[tauri::command]
pub async fn open_progress_window(
    id: String,
    force: Option<bool>,
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    open_progress_window_internal(&app, &state.manager, &id, force.unwrap_or(true)).await
}

#[tauri::command]
pub async fn update_toast_bounds(
    width: f64,
    height: f64,
    window: tauri::Window,
    app: tauri::AppHandle,
) -> Result<(), String> {
    let w = width.clamp(360.0, 720.0);
    let h = height.clamp(34.0, 760.0);
    let target = if window.label().starts_with("progress_") {
        app.get_webview_window(window.label())
    } else {
        None
    };

    if let Some(win) = target {
        let _ = win.set_size(tauri::LogicalSize::new(w, h));
        let scale = win.scale_factor().unwrap_or(1.0);
        let cur_pos = win
            .outer_position()
            .ok()
            .map(|p| (p.x as f64 / scale, p.y as f64 / scale));
        if let Some((cx, cy)) = cur_pos {
            let (nx, ny) = get_clamped_toast_position(&app, Some(cx), Some(cy), w, h);
            if (nx - cx).abs() > 1.0 || (ny - cy).abs() > 1.0 {
                let _ = win.set_position(tauri::LogicalPosition::new(nx, ny));
            }
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn hide_toast_window(window: tauri::Window) -> Result<(), String> {
    if window.label() != "main" {
        let _ = window.close();
    }
    Ok(())
}

#[tauri::command]
pub async fn get_download_status_details(
    id: String,
    state: State<'_, AppState>,
) -> Result<DownloadStatusDetails, String> {
    state
        .manager
        .get_download_status_details(&id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_download_speed_limit(
    id: String,
    limit_bps: u64,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .manager
        .set_job_speed_limit(&id, limit_bps)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_download_completion_options(
    id: String,
    options: DownloadCompletionOptions,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .manager
        .set_completion_options(&id, &options)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_download_completion_options(
    id: String,
    state: State<'_, AppState>,
) -> Result<DownloadCompletionOptions, String> {
    Ok(state.manager.get_completion_options(&id))
}

fn get_default_download_path() -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let downloads = PathBuf::from(profile).join("Downloads");
        if downloads.exists() {
            return downloads;
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct EnqueuePlaylistItemReq {
    pub url: String,
    pub title: String,
    pub thumbnail_url: Option<String>,
}

#[tauri::command]
pub async fn resolve_playlist(
    url: String,
    limit: Option<usize>,
) -> Result<tdm_core::PlaylistMetadata, String> {
    let resolver = tdm_core::MediaResolver::new();
    resolver
        .resolve_playlist(&url, limit)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn enqueue_playlist_items(
    items: Vec<EnqueuePlaylistItemReq>,
    destination: Option<String>,
    format_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<String>, String> {
    if let Some(ref d) = destination {
        tdm_core::DownloadManager::validate_destination_path(d).map_err(|e| e.to_string())?;
    }
    let validated_format =
        tdm_core::resolver::validate_format_id(format_id.as_deref().unwrap_or("best"))
            .map_err(|e| e.to_string())?;
    let format = validated_format.as_str();
    let ext = tdm_core::playlist_format_ext(Some(format));
    let sample_name = format!("playlist.{}", ext);
    let dest_path = state
        .manager
        .resolve_destination_folder(&sample_name, destination.as_deref());
    let mut created_ids = Vec::new();

    let existing_jobs = state.manager.list_downloads().unwrap_or_default();

    for item in items {
        if item.url.trim().is_empty() {
            continue;
        }

        // Deduplication: prevent creating duplicate jobs for identical URL and format
        if let Some(existing) = existing_jobs.iter().find(|j| {
            j.url == item.url
                && j.resolved_url.as_deref() == Some(format)
                && j.state != tdm_core::JobState::Failed
                && j.state != tdm_core::JobState::Cancelled
        }) {
            created_ids.push(existing.id.clone());
            continue;
        }

        let clean_filename = format!("{}.{}", tdm_core::sanitize_filename(&item.title), ext);
        match state
            .manager
            .create_managed_media_download(
                &item.url,
                format,
                &clean_filename,
                &dest_path,
                tdm_core::Priority::Normal,
                item.thumbnail_url,
            )
            .await
        {
            Ok(job) => {
                let id = job.id.clone();
                let _ = state.manager.start_download(&id);
                created_ids.push(id);
            }
            Err(e) => {
                eprintln!(
                    "[TORI] Failed to enqueue playlist item '{}': {}",
                    item.title, e
                );
            }
        }
    }

    Ok(created_ids)
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct CreateMediaDownloadArgs {
    pub url: String,
    pub format_id: Option<String>,
    pub filename: Option<String>,
    pub destination: Option<String>,
    pub priority: Option<String>,
    pub thumbnail_url: Option<String>,
    pub start_immediately: Option<bool>,
    pub direct_stream_url: Option<String>,
    #[serde(default)]
    pub scheduled_at: Option<String>,
}

#[tauri::command]
pub async fn resolve_media(
    url: String,
    state: State<'_, AppState>,
) -> Result<tdm_core::MediaMetadata, String> {
    let raw_url = url.trim();
    if raw_url.is_empty() {
        return Err("Missing media URL to resolve".to_string());
    }
    let resolver = tdm_core::MediaResolver::new().with_database(state.manager.database().clone());
    resolver.resolve(raw_url).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn create_media_download(
    args: CreateMediaDownloadArgs,
    state: State<'_, AppState>,
) -> Result<DownloadJob, String> {
    let raw_url = args.url.trim();
    if raw_url.is_empty() {
        return Err("Missing media URL".to_string());
    }

    let format_id =
        tdm_core::resolver::validate_format_id(args.format_id.as_deref().unwrap_or("best"))
            .map_err(|e| e.to_string())?;

    if let Some(ref d) = args.destination {
        tdm_core::DownloadManager::validate_destination_path(d).map_err(|e| e.to_string())?;
    }

    let initial_filename = args
        .filename
        .map(|f| tdm_core::sanitize_filename(&f))
        .filter(|f| !f.is_empty())
        .unwrap_or_else(|| "media_download.mp4".to_string());

    let filename_with_ext = if !initial_filename.contains('.') {
        format!("{}.mp4", initial_filename)
    } else {
        initial_filename
    };

    let dest_path = state
        .manager
        .resolve_destination_folder(&filename_with_ext, args.destination.as_deref());

    let prio = match args.priority.as_deref() {
        Some("high") => tdm_core::Priority::High,
        Some("low") => tdm_core::Priority::Low,
        _ => tdm_core::Priority::Normal,
    };

    let target_media_url = args
        .direct_stream_url
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(raw_url);

    let parsed_sched = args
        .scheduled_at
        .as_deref()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.with_timezone(&chrono::Utc));

    let start_now = args.start_immediately.unwrap_or(true);
    let job = state
        .manager
        .create_managed_media_download_with_all_options_scheduled_and_start(
            target_media_url,
            &format_id,
            &filename_with_ext,
            &dest_path,
            prio,
            args.thumbnail_url,
            None,
            None,
            parsed_sched,
            start_now,
        )
        .await
        .map_err(|e| e.to_string())?;

    if job.state != tdm_core::JobState::Scheduled && start_now {
        state
            .manager
            .start_download(&job.id)
            .map_err(|e| e.to_string())?;
    }

    Ok(job)
}

#[tauri::command]
pub async fn reschedule_download(
    id: String,
    scheduled_at: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let parsed_sched = match scheduled_at {
        Some(ref s) if !s.trim().is_empty() => {
            match chrono::DateTime::parse_from_rfc3339(s.trim()) {
                Ok(dt) => Some(dt.with_timezone(&chrono::Utc)),
                Err(e) => return Err(format!("Invalid scheduled_at RFC 3339 format: {}", e)),
            }
        }
        _ => None,
    };

    state
        .manager
        .reschedule_download(&id, parsed_sched)
        .map_err(|e| e.to_string())
}

// ============================================================================
// Independent External Tools Auto-Update Manager Commands (Gate 32)
// ============================================================================

pub fn send_tool_update_notification(title: &str, body: &str) {
    crate::lifecycle::log_event(
        "NOTIFY",
        "EXTERNAL_TOOL_UPDATE",
        &format!("title={}, body={}", title, body),
    );

    #[cfg(windows)]
    dispatch_windows_toast(title, body);
}

#[tauri::command]
pub async fn get_external_tools_status(
    state: State<'_, AppState>,
) -> Result<tdm_core::tools::ExternalToolsSnapshot, String> {
    let tm = state.tools_manager.clone();
    tokio::task::spawn_blocking(move || tm.get_status_snapshot())
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn check_external_tools_updates(
    state: State<'_, AppState>,
) -> Result<tdm_core::tools::ExternalToolsSnapshot, String> {
    state
        .tools_manager
        .check_for_updates(true)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn update_external_tool(
    tool_id: String,
    state: State<'_, AppState>,
) -> Result<tdm_core::tools::ExternalToolsSnapshot, String> {
    // Strictly validate against allowlist (yt-dlp, ffmpeg, ffprobe); frontend can never supply URLs or paths
    let parsed_id = tool_id.parse::<tdm_core::tools::ToolId>()?;
    state
        .tools_manager
        .update_tool(parsed_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn update_all_external_tools(
    state: State<'_, AppState>,
) -> Result<tdm_core::tools::ExternalToolsSnapshot, String> {
    state
        .tools_manager
        .update_all_tools()
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_external_tool_update_history(
    limit: Option<usize>,
    state: State<'_, AppState>,
) -> Result<Vec<tdm_core::tools::ExternalToolHistoryEntry>, String> {
    state
        .tools_manager
        .get_update_history(limit.unwrap_or(100))
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn rollback_external_tool(
    tool_id: String,
    state: State<'_, AppState>,
) -> Result<tdm_core::tools::ExternalToolsSnapshot, String> {
    let parsed_id = tool_id.parse::<tdm_core::tools::ToolId>()?;
    state
        .tools_manager
        .rollback_tool(parsed_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn open_external_tool_location(
    tool_id: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let parsed_id = tool_id.parse::<tdm_core::tools::ToolId>()?;
    let loc = state
        .tools_manager
        .get_tool_location(parsed_id)
        .ok_or_else(|| {
            format!(
                "Executable location for {} was not found",
                parsed_id.display_name()
            )
        })?;
    let path_str = loc.to_string_lossy().to_string();
    open_folder(path_str.clone()).await?;
    Ok(path_str)
}

#[tauri::command]
pub async fn get_external_tool_update_settings(
    state: State<'_, AppState>,
) -> Result<tdm_core::tools::ExternalToolsSettings, String> {
    Ok(state.tools_manager.get_settings())
}

#[tauri::command]
pub async fn save_external_tool_update_settings(
    settings: tdm_core::tools::ExternalToolsSettings,
    state: State<'_, AppState>,
) -> Result<tdm_core::tools::ExternalToolsSettings, String> {
    state
        .tools_manager
        .save_settings(&settings)
        .map_err(|e| e.to_string())
}

// ============================================================================
// Download System V2 — Additive Media Discovery Commands (Gate 38.2)
// ============================================================================

#[derive(Debug, Clone, serde::Deserialize)]
pub struct StartDiscoveryV2Request {
    pub url: String,
    #[serde(default)]
    pub force_refresh: bool,
    #[serde(default)]
    pub session_key: Option<String>,
    #[serde(default)]
    pub playlist_mode: Option<tdm_core::v2::PlaylistSelectionMode>,
    #[serde(default)]
    pub max_playlist_items: Option<usize>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

/// Pure local (<1 ms) URL validation and YouTube/media input classification (Gate 38.2 Phase 1).
/// Preserves all legacy commands untouched.
#[tauri::command]
pub async fn classify_download_input_v2(
    url: String,
) -> Result<tdm_core::v2::ValidatedDownloadInput, String> {
    let policy = tdm_core::v2::UrlSecurityPolicy::from_env();
    tdm_core::v2::DownloadInputController::validate_and_classify(&url, policy)
        .map_err(|e| e.to_string())
}

/// Bounded, cancellable, cache-v3-aware media discovery entrypoint (Gate 38.2 Phase 12).
/// Never creates a persistent download task.
#[tauri::command]
pub async fn start_discovery_v2(
    request: StartDiscoveryV2Request,
    state: State<'_, AppState>,
) -> Result<tdm_core::v2::DiscoveryResult, String> {
    let mut opts = tdm_core::v2::DiscoveryOptions {
        force_refresh: request.force_refresh,
        session_key: request.session_key,
        policy: tdm_core::v2::UrlSecurityPolicy::from_env(),
        ..Default::default()
    };
    if let Some(mode) = request.playlist_mode {
        opts.playlist_mode = mode;
    }
    if let Some(limit) = request.max_playlist_items {
        opts.max_playlist_items = limit;
    }
    if let Some(ms) = request.timeout_ms {
        opts.timeout = std::time::Duration::from_millis(ms.clamp(1_000, 120_000));
    }
    Ok(state.discovery.discover(&request.url, opts).await)
}

/// Cancels a single active V2 discovery request by ID without affecting active downloads.
#[tauri::command]
pub async fn cancel_discovery_v2(
    request_id: String,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    Ok(state.discovery.cancel_request(&request_id))
}

// ============================================================================
// Download System V2 — Additive Format & Output Decision Commands (Gate 38.3)
// ============================================================================

/// Probes verified FFmpeg/FFprobe/yt-dlp capabilities via the trusted `ExternalToolsManager`
/// coordinator (never executes untrusted binaries, never auto-downloads tools).
#[tauri::command]
pub async fn probe_tool_capabilities_v2(
    state: State<'_, AppState>,
) -> Result<tdm_core::v2::ToolCapabilitiesSnapshot, String> {
    let coordinator = state.tools_manager.coordinator();
    let cancel = tokio_util::sync::CancellationToken::new();
    Ok(
        tdm_core::v2::ToolCapabilitiesSnapshot::probe_from_trusted_coordinator(
            &coordinator,
            &cancel,
        )
        .await,
    )
}

/// Builds a normalized, capability-aware `NormalizedFormatCatalog` from a V2 `DiscoveryResult`.
#[tauri::command]
pub async fn build_format_catalog_v2(
    discovery: tdm_core::v2::DiscoveryResult,
    state: State<'_, AppState>,
) -> Result<tdm_core::v2::NormalizedFormatCatalog, String> {
    let coordinator = state.tools_manager.coordinator();
    let cancel = tokio_util::sync::CancellationToken::new();
    let tools = tdm_core::v2::ToolCapabilitiesSnapshot::probe_from_trusted_coordinator(
        &coordinator,
        &cancel,
    )
    .await;
    tdm_core::v2::NormalizedFormatCatalog::from_discovery_result(&discovery, &tools)
        .map_err(|e| e.to_string())
}

/// Evaluates deterministic format selection, stream pairing, container compatibility, and
/// immutable `TaskPlan` construction without mutating production state or starting transfers.
#[tauri::command]
pub async fn plan_format_selection_v2(
    catalog: tdm_core::v2::NormalizedFormatCatalog,
    request: tdm_core::v2::FormatSelectionRequest,
    state: State<'_, AppState>,
) -> Result<tdm_core::v2::FormatSelectionResult, String> {
    let coordinator = state.tools_manager.coordinator();
    let cancel = tokio_util::sync::CancellationToken::new();
    let tools = tdm_core::v2::ToolCapabilitiesSnapshot::probe_from_trusted_coordinator(
        &coordinator,
        &cancel,
    )
    .await;
    tdm_core::v2::DownloadTaskPlanner::plan(&catalog, &request, &tools).map_err(|e| e.to_string())
}

// ============================================================================
// Download System V2 — Additive Runtime Capability & UI Commands (Gate 38.4)
// ============================================================================

/// Authoritatively evaluates whether a validated V2 selection plan can be executed by the
/// current runtime (Gate 38.4 Phase 14). The frontend never guesses or overrides this verdict.
#[tauri::command]
pub async fn evaluate_execution_capability_v2(
    plan: tdm_core::v2::ValidatedSelectionPlan,
    state: State<'_, AppState>,
) -> Result<tdm_core::v2::RuntimeExecutionAssessment, String> {
    let coordinator = state.tools_manager.coordinator();
    let cancel = tokio_util::sync::CancellationToken::new();
    let tools = tdm_core::v2::ToolCapabilitiesSnapshot::probe_from_trusted_coordinator(
        &coordinator,
        &cancel,
    )
    .await;
    Ok(tdm_core::v2::DownloadTaskPlanner::assess_runtime_execution_capability(&plan, &tools))
}

/// Atomically runs format planning and runtime execution capability assessment in one IPC call.
#[tauri::command]
pub async fn plan_and_assess_v2(
    catalog: tdm_core::v2::NormalizedFormatCatalog,
    request: tdm_core::v2::FormatSelectionRequest,
    state: State<'_, AppState>,
) -> Result<tdm_core::v2::FormatPlanWithCapability, String> {
    let coordinator = state.tools_manager.coordinator();
    let cancel = tokio_util::sync::CancellationToken::new();
    let tools = tdm_core::v2::ToolCapabilitiesSnapshot::probe_from_trusted_coordinator(
        &coordinator,
        &cancel,
    )
    .await;
    tdm_core::v2::DownloadTaskPlanner::plan_with_capability(&catalog, &request, &tools)
        .map_err(|e| e.to_string())
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct SubmitDirectDownloadV2Request {
    pub url: String,
    #[serde(default)]
    pub destination: Option<String>,
    #[serde(default)]
    pub filename: Option<String>,
    #[serde(default)]
    pub priority: Option<String>,
    #[serde(default)]
    pub max_connections: Option<u8>,
    #[serde(default)]
    pub start_immediately: bool,
    #[serde(default)]
    pub scheduled_at: Option<String>,
}

/// Strictly validated Direct HTTP submission command for Add New Download V2 (Gate 38.4 Phase 12 & 14).
/// Rejects non-direct media/playlist/Mix/unsafe URLs rather than silently routing them to the
/// legacy best-fallback media downloader.
#[tauri::command]
pub async fn submit_direct_download_v2(
    request: SubmitDirectDownloadV2Request,
    state: State<'_, AppState>,
) -> Result<DownloadJob, String> {
    let policy = tdm_core::v2::UrlSecurityPolicy::from_env();
    let validated =
        tdm_core::v2::DownloadInputController::validate_and_classify(&request.url, policy)
            .map_err(|e| e.to_string())?;

    if validated.preliminary_kind != tdm_core::v2::SourceKind::DirectHttp
        || is_media_portal_url(&validated.canonical_url)
    {
        return Err(
            "Direct HTTP submission accepts only validated direct file URLs; V2 media execution requires Gates 38.5–38.6."
                .to_string(),
        );
    }

    if let Some(ref d) = request.destination {
        tdm_core::DownloadManager::validate_destination_path(d).map_err(|e| e.to_string())?;
    }

    let clean_filename = match request
        .filename
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(name) => {
            tdm_core::v2::validate_safe_output_filename(name).map_err(|e| e.to_string())?;
            Some(name.to_string())
        }
        None => None,
    };

    let prio = match request.priority.as_deref() {
        Some("high") => tdm_core::Priority::High,
        Some("low") => tdm_core::Priority::Low,
        _ => tdm_core::Priority::Normal,
    };

    let parsed_sched = match request
        .scheduled_at
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => {
            let dt = chrono::DateTime::parse_from_rfc3339(raw)
                .map_err(|_| "Invalid scheduled_at timestamp (expected RFC 3339)".to_string())?
                .with_timezone(&chrono::Utc);
            if dt <= chrono::Utc::now() {
                return Err("Scheduled time must be in the future.".to_string());
            }
            Some(dt)
        }
        None => None,
    };

    let job = state
        .manager
        .create_download_v2_direct(
            &validated.canonical_url,
            request.destination.as_deref(),
            clean_filename.as_deref(),
            prio,
            request.max_connections,
            parsed_sched,
        )
        .await
        .map_err(|e| e.to_string())?;

    if job.state != tdm_core::JobState::Scheduled {
        if request.start_immediately {
            state
                .manager
                .start_download(&job.id)
                .map_err(|e| e.to_string())?;
        } else if job.state != tdm_core::JobState::Paused {
            let _ = state.manager.pause_download(&job.id);
        }
    }

    Ok(job)
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SubmitPlannedDownloadV2Request {
    pub plan: tdm_core::v2::TaskPlan,
    #[serde(default)]
    pub destination: Option<String>,
    #[serde(default)]
    pub filename: Option<String>,
    #[serde(default)]
    pub priority: Option<String>,
    #[serde(default)]
    pub max_connections: Option<usize>,
    #[serde(default)]
    pub start_immediately: bool,
    #[serde(default)]
    pub scheduled_at: Option<String>,
    #[serde(default)]
    pub video_stream_url: Option<String>,
    #[serde(default)]
    pub audio_stream_url: Option<String>,
}

/// Secure, authoritative V2 planned media submission command (Gate 38.6A).
/// Re-validates canonical URL, destination safety, filename confinement, and runtime capabilities
/// on the Rust backend without trusting frontend validation flags.
#[tauri::command]
pub async fn submit_planned_download_v2(
    mut request: SubmitPlannedDownloadV2Request,
    state: State<'_, AppState>,
) -> Result<DownloadJob, String> {
    let policy = tdm_core::v2::UrlSecurityPolicy::from_env();

    // 1. Authoritative URL validation
    let _validated = tdm_core::v2::DownloadInputController::validate_and_classify(
        &request.plan.source().canonical_url,
        policy,
    )
    .map_err(|e| e.to_string())?;

    // 2. Validate destination path if provided
    if let Some(ref d) = request.destination {
        tdm_core::DownloadManager::validate_destination_path(d).map_err(|e| e.to_string())?;
    }

    // 3. Validate safe output filename if provided
    let clean_filename = match request
        .filename
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(name) => {
            tdm_core::v2::validate_safe_output_filename(name).map_err(|e| e.to_string())?;
            Some(name.to_string())
        }
        None => None,
    };

    // 4. Server-side validation of runtime capability:
    // Verify required external tools are available and trusted
    let tools = tdm_core::v2::ToolCapabilitiesSnapshot::verified_bundled_defaults();
    let missing_tools: Vec<tdm_core::v2::ExternalToolRequirement> = request
        .plan
        .required_tools()
        .iter()
        .copied()
        .filter(|req| !tools.is_tool_trusted_and_available(*req))
        .collect();
    if !missing_tools.is_empty() {
        let names: Vec<&str> = missing_tools
            .iter()
            .map(|t| match t {
                tdm_core::v2::ExternalToolRequirement::YtDlp => "yt-dlp",
                tdm_core::v2::ExternalToolRequirement::Ffmpeg => "FFmpeg",
                tdm_core::v2::ExternalToolRequirement::Ffprobe => "FFprobe",
            })
            .collect();
        return Err(format!(
            "Planned download requires tools that are not trusted/available: {}",
            names.join(", ")
        ));
    }

    // 5. Priority and scheduling
    let prio = match request.priority.as_deref() {
        Some("high") => tdm_core::Priority::High,
        Some("low") => tdm_core::Priority::Low,
        _ => tdm_core::Priority::Normal,
    };

    let parsed_sched = match request
        .scheduled_at
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => {
            let dt = chrono::DateTime::parse_from_rfc3339(raw)
                .map_err(|_| "Invalid scheduled_at timestamp (expected RFC 3339)".to_string())?
                .with_timezone(&chrono::Utc);
            if dt <= chrono::Utc::now() {
                return Err("Scheduled time must be in the future.".to_string());
            }
            Some(dt)
        }
        None => None,
    };

    // 6. Bind explicit stream URLs into format_selection if supplied
    if request.video_stream_url.is_some() || request.audio_stream_url.is_some() {
        let mut draft = tdm_core::v2::TaskPlanDraft::from(request.plan.clone());
        if let Some(v_url) = request.video_stream_url {
            draft.format_selection.video_stream_url = Some(v_url);
        }
        if let Some(a_url) = request.audio_stream_url {
            draft.format_selection.audio_stream_url = Some(a_url);
        }
        if let Ok(updated_plan) = tdm_core::v2::TaskPlan::try_new(draft) {
            request.plan = updated_plan;
        }
    }

    let max_conns_u8 = request.max_connections.map(|c| (c as u8).clamp(1, 32));

    let job = state
        .manager
        .create_download_v2_planned(
            request.plan,
            request.destination.as_deref(),
            clean_filename.as_deref(),
            prio,
            max_conns_u8,
            parsed_sched,
        )
        .await
        .map_err(|e| e.to_string())?;

    if job.state != tdm_core::JobState::Scheduled {
        if request.start_immediately {
            state
                .manager
                .start_download(&job.id)
                .map_err(|e| e.to_string())?;
        } else if job.state != tdm_core::JobState::Paused {
            let _ = state.manager.pause_download(&job.id);
        }
    }

    Ok(job)
}

/// Fetches a remote preview thumbnail safely through TORI's SSRF-hardened, credential-free,
/// memory-bounded HTTP client and verifies image magic bytes (JPEG/PNG/WEBP/GIF only — rejects
/// SVG/HTML/JS and private/loopback endpoints), returning a safe `data:image/...;base64,...` URI.
#[tauri::command]
pub async fn fetch_safe_thumbnail_v2(url: String) -> Result<Option<String>, String> {
    let policy = tdm_core::v2::UrlSecurityPolicy::from_env();
    let validated = match tdm_core::v2::validate_url_with_policy(&url, policy).await {
        Ok(v) => v,
        Err(_) => return Ok(None),
    };
    let client = match tdm_core::v2::build_secure_http_client(policy) {
        Ok(c) => c,
        Err(_) => return Ok(None),
    };
    let resp = match client.get(validated.url.as_str()).send().await {
        Ok(r) if r.status().is_success() => r,
        _ => return Ok(None),
    };
    let cancel = tokio_util::sync::CancellationToken::new();
    let body = match tdm_core::v2::read_bounded_response(
        resp,
        tdm_core::v2::ResponseCategory::Custom(2 * 1024 * 1024),
        &cancel,
        std::time::Duration::from_secs(6),
    )
    .await
    {
        Ok(b) => b,
        Err(_) => return Ok(None),
    };
    let bytes = &body.bytes;
    if bytes.len() < 16 {
        return Ok(None);
    }
    let mime = if bytes.starts_with(b"\xFF\xD8\xFF") {
        "image/jpeg"
    } else if bytes.starts_with(b"\x89PNG\r\n\x1A\n") {
        "image/png"
    } else if bytes.starts_with(b"RIFF") && bytes.len() >= 12 && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        "image/gif"
    } else {
        // Reject SVG, HTML, scripts, or unrecognized payloads.
        return Ok(None);
    };
    Ok(Some(format!(
        "data:{};base64,{}",
        mime,
        tdm_core::engine::thumbnail::base64_encode(bytes)
    )))
}

#[tauri::command]
pub async fn get_tasks_snapshot_v2(
    state: State<'_, AppState>,
) -> Result<Vec<tdm_core::v2::TaskSnapshotV2>, String> {
    state
        .manager
        .get_tasks_snapshot_v2()
        .map_err(|e| e.to_string())
}
