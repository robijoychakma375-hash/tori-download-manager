use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{
    sse::{Event, KeepAlive, Sse},
    IntoResponse, Json, Response,
};
use axum::routing::{get, post};
use axum::Router;
use futures_util::stream::Stream;
use serde::{Deserialize, Serialize};
use tdm_core::{Database, DownloadManager, Priority};
use tokio::net::TcpListener;
use tokio::sync::RwLock;
use tokio_util::sync::CancellationToken;

pub const DEFAULT_PORT: u16 = 6800;
pub const SERVER_NAME: &str = "TORI Download Manager";
pub const API_VERSION: &str = "2.0.0";

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub port: u16,
    pub token: String,
    pub allowed_extension_ids: Vec<String>,
}

#[derive(Clone)]
pub struct ServerTokenHandle {
    config: Arc<RwLock<ServerConfig>>,
}

impl ServerTokenHandle {
    /// Immediately rotates the live in-memory pairing token of the running local HTTP/SSE server.
    pub async fn update_token(&self, new_token: String) {
        let mut guard = self.config.write().await;
        guard.token = new_token;
    }
}

pub struct ServerState {
    pub manager: Arc<DownloadManager>,
    pub db: Database,
    pub config: Arc<RwLock<ServerConfig>>,
    pub resolver: Arc<tdm_core::MediaResolver>,
    pub discovery_limiter: tdm_core::TokenBucketLimiter,
    pub standard_limiter: tdm_core::TokenBucketLimiter,
    pub media_limiter: tdm_core::TokenBucketLimiter,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct StatusResponse {
    pub status: String,
    pub name: String,
    pub version: String,
    pub authenticated: bool,
    pub port: u16,
    pub engine_active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protocol_version: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<serde_json::Value>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PairResponse {
    pub status: String,
    pub paired: bool,
    pub message: String,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protocol_version: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
pub struct CreateDownloadReq {
    pub url: String,
    pub filename: Option<String>,
    pub destination: Option<String>,
    pub priority: Option<String>,
    pub user_agent: Option<String>,
    pub thumbnail_url: Option<String>,
    pub referer: Option<String>,
    pub scheduled_at: Option<String>,
    #[serde(default)]
    pub handoff_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RescheduleReq {
    pub scheduled_at: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct CreateDownloadResp {
    pub status: String,
    pub job_id: Option<String>,
    pub filename: Option<String>,
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ResolveMediaReq {
    pub url: String,
    #[allow(dead_code)]
    pub force_refresh: Option<bool>,
    pub candidates: Option<Vec<String>>,
    pub page_title: Option<String>,
    pub thumbnail_url: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateMediaDownloadReq {
    pub url: String,
    pub format_id: String,
    pub filename: Option<String>,
    pub destination: Option<String>,
    pub priority: Option<String>,
    pub thumbnail_url: Option<String>,
    pub direct_stream_url: Option<String>,
    pub referer: Option<String>,
    pub user_agent: Option<String>,
    pub scheduled_at: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct OpenPlaylistReq {
    pub url: String,
}

#[derive(Debug, Deserialize)]
pub struct ResolvePlaylistReq {
    pub url: String,
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub struct EnqueuePlaylistItem {
    pub url: String,
    pub title: String,
    pub thumbnail_url: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct EnqueuePlaylistReq {
    pub items: Vec<EnqueuePlaylistItem>,
    pub destination: Option<String>,
    pub format_id: Option<String>,
    pub playlist_title: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct EnqueuePlaylistResp {
    pub status: String,
    pub enqueued_count: usize,
    pub job_ids: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct JobListResp {
    pub status: String,
    pub jobs: Vec<JobSummary>,
}

#[derive(Debug, Serialize)]
pub struct JobSummary {
    pub id: String,
    pub url: String,
    pub filename: String,
    pub total_bytes: Option<u64>,
    pub downloaded_bytes: u64,
    pub state: String,
    pub job_type: String,
    pub priority: String,
    pub created_at: String,
    pub thumbnail_url: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct EventQuery {
    pub token: Option<String>,
}

// ---------------------------------------------------------------------------
// Security Helpers
// ---------------------------------------------------------------------------

pub fn is_valid_host(host_str: &str) -> bool {
    let clean = host_str
        .split(':')
        .next()
        .unwrap_or("")
        .trim()
        .to_lowercase();
    clean == "127.0.0.1" || clean == "localhost"
}

pub fn is_allowed_origin(origin_str: &str, allowed_ids: &[String]) -> bool {
    let trimmed = origin_str.trim();
    if trimmed.is_empty() {
        return false;
    }

    let lower = trimmed.to_lowercase();

    // 1. Browser extension validation (Chrome, Edge, Chromium)
    let ext_id_opt = lower
        .strip_prefix("chrome-extension://")
        .or_else(|| lower.strip_prefix("edge-extension://"));

    if let Some(rest) = ext_id_opt {
        // Strip single optional trailing slash
        let clean_id = rest.strip_suffix('/').unwrap_or(rest);

        // Extension ID must be non-empty, pure alphanumeric, and contain no path, port, credentials, or query
        if clean_id.is_empty() || !clean_id.chars().all(|c| c.is_ascii_alphanumeric()) {
            return false;
        }

        // If allowlist is empty, deny all extensions (never default-allow)
        if allowed_ids.is_empty() {
            return false;
        }

        // Exact match against authorized extension IDs (case-insensitive)
        return allowed_ids
            .iter()
            .any(|allowed| allowed.trim().eq_ignore_ascii_case(clean_id));
    }

    // 2. Firefox extension validation (moz-extension://<uuid>)
    if let Some(rest) = lower.strip_prefix("moz-extension://") {
        let clean_id = rest.strip_suffix('/').unwrap_or(rest);

        // Reject empty or allowlist-empty configurations
        if allowed_ids.is_empty() || clean_id.is_empty() {
            return false;
        }

        // Firefox assigns an internal UUID for each installed extension: exactly 36 chars (8-4-4-4-12 hex format)
        if clean_id.len() == 36 {
            let bytes = clean_id.as_bytes();
            let is_uuid = bytes[8] == b'-'
                && bytes[13] == b'-'
                && bytes[18] == b'-'
                && bytes[23] == b'-'
                && bytes.iter().enumerate().all(|(i, &b)| {
                    if i == 8 || i == 13 || i == 18 || i == 23 {
                        b == b'-'
                    } else {
                        b.is_ascii_hexdigit()
                    }
                });
            if is_uuid {
                return true;
            }
        }
        return false;
    }

    // 3. Trusted local desktop app / Tauri origins (exact match, with optional trailing slash).
    // Explicitly NEVER allow `Origin: null` because sandboxed iframes, data: URLs, and opaque
    // web contexts emit `Origin: null` and would bypass CORS origin isolation.
    let clean_origin = lower.strip_suffix('/').unwrap_or(&lower);
    if clean_origin == "tauri://localhost"
        || clean_origin == "tauri://"
        || clean_origin == "http://tauri.localhost"
        || clean_origin == "https://tauri.localhost"
    {
        return true;
    }

    // 4. Explicitly reject all other origins (arbitrary websites, `null`, spoofed schemes, etc.)
    false
}

/// Constant-time byte-slice equality to prevent token timing side channels.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff: u8 = (a.len() ^ b.len()) as u8;
    let len = a.len().min(b.len());
    for i in 0..len {
        diff |= a[i] ^ b[i];
    }
    diff == 0 && a.len() == b.len()
}

fn check_auth(headers: &HeaderMap, query_token: Option<&str>, expected_token: &str) -> bool {
    if expected_token.is_empty() {
        return false;
    }
    let expected = expected_token.as_bytes();

    // 1. Check X-Tori-Token header
    if let Some(val) = headers.get("x-tori-token") {
        if let Ok(s) = val.to_str() {
            if constant_time_eq(s.trim().as_bytes(), expected) {
                return true;
            }
        }
    }

    // 2. Check Authorization: Bearer <token>
    if let Some(val) = headers.get(header::AUTHORIZATION) {
        if let Ok(s) = val.to_str() {
            let s = s.trim();
            if let Some(tok) = s.strip_prefix("Bearer ") {
                if constant_time_eq(tok.trim().as_bytes(), expected) {
                    return true;
                }
            }
        }
    }

    // 3. Check query param (for EventSource SSE)
    if let Some(qt) = query_token {
        if constant_time_eq(qt.trim().as_bytes(), expected) {
            return true;
        }
    }

    false
}

/// Checks authentication against the live token and immediately releases the read lock
/// so concurrent token rotations (`ServerTokenHandle::update_token`) are never blocked by
/// long-running handlers or open SSE streams.
async fn authorize(state: &ServerState, headers: &HeaderMap, query_token: Option<&str>) -> bool {
    let expected = {
        let config = state.config.read().await;
        config.token.clone()
    };
    check_auth(headers, query_token, &expected)
}

// ---------------------------------------------------------------------------
// Security Middleware: Host Header Validation & Origin-Scoped CORS
// ---------------------------------------------------------------------------

async fn security_middleware(
    State(state): State<Arc<ServerState>>,
    req: Request,
    next: Next,
) -> Response {
    // 1. DNS Rebinding Defense: Validate Host header strictly
    let host_valid = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .map(is_valid_host)
        .unwrap_or(false);

    if !host_valid {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "status": "error",
                "message": "Invalid Host header. Local integration requires 127.0.0.1 or localhost."
            })),
        )
            .into_response();
    }

    // 2. Origin Validation & Scoped CORS
    let origin_opt = req
        .headers()
        .get(header::ORIGIN)
        .and_then(|o| o.to_str().ok())
        .map(|s| s.to_string());

    if let Some(ref origin) = origin_opt {
        let origin_allowed = {
            let config = state.config.read().await;
            is_allowed_origin(origin, &config.allowed_extension_ids)
        };
        if !origin_allowed {
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({
                    "status": "error",
                    "message": "Origin not permitted. Web page origins are blocked from TORI local API."
                })),
            )
                .into_response();
        }
    }

    // 3. Handle Preflight OPTIONS request
    if req.method() == Method::OPTIONS {
        let mut resp = StatusCode::NO_CONTENT.into_response();
        if let Some(ref origin) = origin_opt {
            let h = resp.headers_mut();
            if let Ok(val) = HeaderValue::from_str(origin) {
                h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, val);
            }
            h.insert(
                header::ACCESS_CONTROL_ALLOW_METHODS,
                HeaderValue::from_static("GET, POST, OPTIONS"),
            );
            h.insert(
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                HeaderValue::from_static("Content-Type, Authorization, X-Tori-Token"),
            );
            h.insert(
                header::ACCESS_CONTROL_MAX_AGE,
                HeaderValue::from_static("86400"),
            );
        }
        return resp;
    }

    // 4. Rate Limiting Enforcement
    let path = req.uri().path().to_string();
    let client_key = req
        .headers()
        .get(header::ORIGIN)
        .and_then(|o| o.to_str().ok())
        .map(|s| s.to_string())
        .or_else(|| {
            req.headers()
                .get("x-tori-token")
                .and_then(|t| t.to_str().ok())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| "127.0.0.1".to_string());

    let limit_check = if path.starts_with("/api/v1/ping")
        || path.starts_with("/api/v1/status")
        || path.starts_with("/api/v1/pair/status")
    {
        state.discovery_limiter.check(&client_key)
    } else if path.starts_with("/api/v1/media/resolve")
        || path.starts_with("/api/v1/media/playlist/resolve")
    {
        state.media_limiter.check(&client_key)
    } else {
        state.standard_limiter.check(&client_key)
    };

    if let Err(retry_after) = limit_check {
        let mut resp = (
            StatusCode::TOO_MANY_REQUESTS,
            Json(serde_json::json!({
                "status": "error",
                "message": format!("Rate limit exceeded. Retry after {} seconds.", retry_after),
                "retry_after": retry_after
            })),
        )
            .into_response();
        resp.headers_mut().insert(
            header::RETRY_AFTER,
            HeaderValue::from_str(&retry_after.to_string())
                .unwrap_or_else(|_| HeaderValue::from_static("1")),
        );
        if let Some(ref origin) = origin_opt {
            if let Ok(val) = HeaderValue::from_str(origin) {
                resp.headers_mut()
                    .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, val);
            }
        }
        return resp;
    }

    // 5. Execute downstream handler and append CORS headers to allowed origin
    let mut resp = next.run(req).await;
    if let Some(ref origin) = origin_opt {
        if let Ok(val) = HeaderValue::from_str(origin) {
            resp.headers_mut()
                .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, val);
        }
        resp.headers_mut().insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("Content-Type, Authorization, X-Tori-Token"),
        );
    }

    resp
}

// ---------------------------------------------------------------------------
// Route Handlers
// ---------------------------------------------------------------------------

async fn handle_status(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
) -> Json<StatusResponse> {
    let (auth, port) = {
        let config = state.config.read().await;
        (check_auth(&headers, None, &config.token), config.port)
    };
    if auth {
        let _ = state
            .db
            .set_setting("last_extension_ping", &chrono::Utc::now().to_rfc3339());
    }

    Json(StatusResponse {
        status: "ok".to_string(),
        name: SERVER_NAME.to_string(),
        version: API_VERSION.to_string(),
        authenticated: auth,
        port,
        engine_active: true,
        protocol_version: Some(2),
        capabilities: Some(serde_json::json!({
            "v2_engine": true,
            "v2_progress": true,
            "named_pipe_acl": true,
            "rate_limiting": true,
            "stream_muxing": true,
            "audio_extraction": true,
            "hls_dash_transcode": true
        })),
    })
}

async fn handle_pair_status(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
) -> Json<serde_json::Value> {
    let (auth, port) = {
        let config = state.config.read().await;
        (check_auth(&headers, None, &config.token), config.port)
    };
    if auth {
        let _ = state
            .db
            .set_setting("last_extension_ping", &chrono::Utc::now().to_rfc3339());
    }

    Json(serde_json::json!({
        "status": "ok",
        "desktop_running": true,
        "paired": auth,
        "port": port,
        "version": API_VERSION
    }))
}

async fn handle_pair(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
) -> Result<Json<PairResponse>, (StatusCode, Json<serde_json::Value>)> {
    if !authorize(&state, &headers, None).await {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({
                "status": "error",
                "message": "Invalid pairing token"
            })),
        ));
    }

    let _ = state
        .db
        .set_setting("last_extension_ping", &chrono::Utc::now().to_rfc3339());

    Ok(Json(PairResponse {
        status: "ok".to_string(),
        paired: true,
        message: "Extension successfully paired with TORI Download Manager".to_string(),
        version: API_VERSION.to_string(),
        protocol_version: Some(2),
        capabilities: Some(serde_json::json!({
            "v2_engine": true,
            "v2_progress": true,
            "named_pipe_acl": true,
            "rate_limiting": true,
            "stream_muxing": true,
            "audio_extraction": true,
            "hls_dash_transcode": true
        })),
    }))
}

async fn handle_create_download(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(payload): Json<CreateDownloadReq>,
) -> Result<Json<CreateDownloadResp>, (StatusCode, Json<serde_json::Value>)> {
    if !authorize(&state, &headers, None).await {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({
                "status": "error",
                "message": "Authentication required. Provide X-Tori-Token or Authorization Bearer header."
            })),
        ));
    }

    let raw_url = payload.url.trim();
    if raw_url.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "status": "error",
                "message": "Missing download URL"
            })),
        ));
    }

    // Protocol check
    let lower_url = raw_url.to_lowercase();
    let is_valid_proto = lower_url.starts_with("http://")
        || lower_url.starts_with("https://")
        || lower_url.starts_with("magnet:")
        || lower_url.starts_with("rtsp://")
        || lower_url.starts_with("rtmp://")
        || lower_url.starts_with("rtmps://")
        || lower_url.starts_with("srt://")
        || lower_url.starts_with("rist://")
        || lower_url.starts_with("rtp://")
        || lower_url.starts_with("udp://")
        || lower_url.starts_with("mms://")
        || lower_url.starts_with("mmsh://");

    if !is_valid_proto {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "status": "error",
                "message": "Unsupported URL protocol. Only HTTP, HTTPS, Magnet, and live streams are accepted."
            })),
        ));
    }

    // Video portal watch page rejection: webpage URLs are not direct media downloads
    if (lower_url.contains("youtube.com/watch") || lower_url.contains("youtu.be/"))
        && !lower_url.contains(".mp4")
        && !lower_url.contains(".m3u8")
        && !lower_url.contains(".mpd")
    {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "status": "error",
                "message": "Video watch page URLs cannot be downloaded directly. TORI requires a direct playable media stream, HLS (.m3u8), or DASH (.mpd) URL."
            })),
        ));
    }

    // Sanitize destination path if provided
    if let Some(ref d) = payload.destination {
        if let Err(e) = tdm_core::DownloadManager::validate_destination_path(d) {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({
                    "status": "error",
                    "message": e.to_string()
                })),
            ));
        }
    }

    let prio = match payload.priority.as_deref() {
        Some("high") => Priority::High,
        Some("low") => Priority::Low,
        _ => Priority::Normal,
    };

    let clean_referer = payload
        .referer
        .as_deref()
        .and_then(|r| tdm_core::sanitize_and_validate_referer(r, raw_url));

    let clean_user_agent = payload
        .user_agent
        .as_deref()
        .and_then(tdm_core::sanitize_and_validate_user_agent);

    let parsed_sched = payload
        .scheduled_at
        .as_deref()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.with_timezone(&chrono::Utc));

    let state_clone = state.clone();
    let url_owned = raw_url.to_string();
    let dest_owned = payload.destination.clone();
    let handoff_owned = payload.handoff_id.clone();
    let thumb_owned = payload.thumbnail_url.clone();
    let filename_owned = payload.filename.clone();

    let create_res = tokio::spawn(async move {
        let res = state_clone
            .manager
            .create_or_coalesce_download_to_destination(
                &url_owned,
                dest_owned.as_deref(),
                prio,
                clean_referer,
                clean_user_agent,
                parsed_sched,
                handoff_owned.as_deref(),
                filename_owned.as_deref(),
            )
            .await;

        if let Ok((ref job, already_existed)) = res {
            let job_id = job.id.clone();
            if let Some(ref thumb) = thumb_owned {
                let _ = state_clone.db.update_thumbnail_url(&job_id, thumb);
            }
            if (!already_existed && job.state != tdm_core::JobState::Scheduled)
                || (already_existed && job.state == tdm_core::JobState::Queued)
            {
                let _ = state_clone.manager.start_download(&job_id);
            }
        }
        res
    })
    .await
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({
                "status": "error",
                "message": format!("Internal task join error: {}", e)
            })),
        )
    })?;

    match create_res {
        Ok((job, already_existed)) => {
            let v2_stage = state
                .db
                .get_task_v2(&job.id)
                .ok()
                .flatten()
                .map(|t| t.stage.as_str().to_string())
                .or_else(|| Some("queued".to_string()));

            if already_existed {
                return Ok(Json(CreateDownloadResp {
                    status: "already_exists".to_string(),
                    job_id: Some(job.id),
                    filename: Some(job.filename),
                    state: Some(format!("{:?}", job.state).to_lowercase()),
                    stage: v2_stage,
                    message: Some("Download already exists in TORI".to_string()),
                }));
            }
            Ok(Json(CreateDownloadResp {
                status: "ok".to_string(),
                job_id: Some(job.id),
                filename: Some(job.filename),
                state: Some(format!("{:?}", job.state).to_lowercase()),
                stage: v2_stage,
                message: Some(if job.state == tdm_core::JobState::Scheduled {
                    "Download scheduled in TORI".to_string()
                } else {
                    "Download created and started in TORI".to_string()
                }),
            }))
        }
        Err(e) => {
            let status = match e {
                tdm_core::EngineError::InvalidUrl(_) => StatusCode::BAD_REQUEST,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            };
            Err((
                status,
                Json(serde_json::json!({
                    "status": "error",
                    "message": format!("Failed to create download: {}", e)
                })),
            ))
        }
    }
}

async fn handle_media_status(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
) -> Result<Json<tdm_core::ResolverStatus>, (StatusCode, Json<serde_json::Value>)> {
    if !authorize(&state, &headers, None).await {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({
                "status": "error",
                "message": "Authentication required."
            })),
        ));
    }
    Ok(Json(tdm_core::resolver::get_resolver_status()))
}

pub fn categorize_resolver_error(
    err: &tdm_core::EngineError,
) -> (StatusCode, &'static str, String) {
    if let tdm_core::EngineError::InvalidUrl(msg) = err {
        return (StatusCode::BAD_REQUEST, "invalid_url", msg.clone());
    }

    let msg = match err {
        tdm_core::EngineError::Other(m) => m.clone(),
        e => e.to_string(),
    };
    let lower = msg.to_lowercase();

    if lower.contains("drm")
        || lower.contains("protected")
        || lower.contains("plex.tv")
        || lower.contains("widevine")
        || lower.contains("playready")
        || lower.contains("fairplay")
    {
        return (StatusCode::UNPROCESSABLE_ENTITY, "protected_media", msg);
    }

    if lower.contains("unsupported url")
        || lower.contains("no supported media extractor")
        || lower.contains("no suitable extractor")
        || lower.contains("unsupported extractor")
    {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            "unsupported_extractor",
            msg,
        );
    }

    if lower.contains("private video")
        || lower.contains("sign in")
        || lower.contains("login required")
        || lower.contains("requires authentication")
        || lower.contains("forbidden")
        || lower.contains("403")
        || lower.contains("members-only")
        || lower.contains("age-restricted")
    {
        return (StatusCode::FORBIDDEN, "access_restricted", msg);
    }

    if lower.contains("timed out") || lower.contains("timeout") {
        return (StatusCode::GATEWAY_TIMEOUT, "timed_out", msg);
    }

    if lower.contains("connection")
        || lower.contains("network")
        || lower.contains("unreachable")
        || lower.contains("reset")
        || lower.contains("econnreset")
    {
        return (StatusCode::BAD_GATEWAY, "network_error", msg);
    }

    if lower.contains("no video formats")
        || lower.contains("no formats found")
        || lower.contains("no downloadable media")
    {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            "no_downloadable_media",
            msg,
        );
    }

    (StatusCode::INTERNAL_SERVER_ERROR, "other_error", msg)
}

async fn handle_media_resolve(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(payload): Json<ResolveMediaReq>,
) -> Result<Json<tdm_core::MediaMetadata>, (StatusCode, Json<serde_json::Value>)> {
    if !authorize(&state, &headers, None).await {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({
                "status": "error",
                "message": "Authentication required. Provide X-Tori-Token or Authorization Bearer header."
            })),
        ));
    }

    let raw_url = payload.url.trim();
    if raw_url.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "status": "error",
                "message": "Missing media URL to resolve"
            })),
        ));
    }

    let resolve_req = tdm_core::ResolveRequest {
        url: raw_url.to_string(),
        force_refresh: payload.force_refresh.unwrap_or(false),
        candidates: payload.candidates.unwrap_or_default(),
        page_title: payload.page_title,
        thumbnail_url: payload.thumbnail_url,
    };

    match state.resolver.resolve_with_request(&resolve_req).await {
        Ok(metadata) => Ok(Json(metadata)),
        Err(e) => {
            let (status, category, msg) = categorize_resolver_error(&e);
            Err((
                status,
                Json(serde_json::json!({
                    "status": "error",
                    "error_category": category,
                    "message": msg,
                    "url": raw_url
                })),
            ))
        }
    }
}

async fn handle_create_media_download(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(payload): Json<CreateMediaDownloadReq>,
) -> Result<Json<CreateDownloadResp>, (StatusCode, Json<serde_json::Value>)> {
    if !authorize(&state, &headers, None).await {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({
                "status": "error",
                "message": "Authentication required."
            })),
        ));
    }

    let raw_url = payload.url.trim();
    if raw_url.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "status": "error",
                "message": "Missing media URL"
            })),
        ));
    }

    let format_id = match tdm_core::resolver::validate_format_id(&payload.format_id) {
        Ok(f) => f,
        Err(e) => {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({
                    "status": "error",
                    "message": e.to_string()
                })),
            ));
        }
    };
    let format_id = format_id.as_str();

    // Enforce full destination path validation (traversal, control chars, UNC/device, symlinks)
    if let Some(ref d) = payload.destination {
        if let Err(e) = tdm_core::DownloadManager::validate_destination_path(d) {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({
                    "status": "error",
                    "message": e.to_string()
                })),
            ));
        }
    }

    let initial_filename = payload
        .filename
        .unwrap_or_else(|| "media_download.mp4".to_string());

    let dest_path = state
        .manager
        .resolve_destination_folder(&initial_filename, payload.destination.as_deref());

    let prio = match payload.priority.as_deref() {
        Some("high") => Priority::High,
        Some("low") => Priority::Low,
        _ => Priority::Normal,
    };

    let raw_target_media_url = payload
        .direct_stream_url
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(raw_url);

    let validated_media_url =
        match tdm_core::resolver::validate_http_url_syntax(raw_target_media_url) {
            Ok(u) => u.to_string(),
            Err(e) => {
                return Err((
                    StatusCode::BAD_REQUEST,
                    Json(serde_json::json!({
                        "status": "error",
                        "message": e.to_string()
                    })),
                ));
            }
        };

    let normalized_media_url =
        tdm_core::resolver::pipeline::normalize_platform_media_url(&validated_media_url)
            .unwrap_or(validated_media_url);
    let target_media_url = normalized_media_url.as_str();

    // Duplicate check for media download: match by canonical URL and format identifier
    if let Ok(jobs) = state.db.list_jobs() {
        if let Some(existing) = jobs.iter().find(|j| {
            let url_matches = j.url == raw_url || j.url == target_media_url;
            let format_matches = match j.resolved_url.as_deref() {
                Some(existing_fmt) => existing_fmt == format_id,
                None => format_id == "best" || format_id.is_empty(),
            };
            url_matches
                && format_matches
                && (j.state != tdm_core::JobState::Failed
                    && j.state != tdm_core::JobState::Cancelled)
        }) {
            let v2_stage = state
                .db
                .get_task_v2(&existing.id)
                .ok()
                .flatten()
                .map(|t| t.stage.as_str().to_string())
                .or_else(|| Some("queued".to_string()));

            return Ok(Json(CreateDownloadResp {
                status: "already_exists".to_string(),
                job_id: Some(existing.id.clone()),
                filename: Some(existing.filename.clone()),
                state: Some(format!("{:?}", existing.state).to_lowercase()),
                stage: v2_stage,
                message: Some("Media download already exists in TORI".to_string()),
            }));
        }
    }

    let clean_referer = payload
        .referer
        .as_deref()
        .and_then(|r| tdm_core::sanitize_and_validate_referer(r, target_media_url))
        .or_else(|| {
            if target_media_url.contains("player.vimeo.com") {
                Some("https://vimeo.com/".to_string())
            } else {
                None
            }
        });

    let clean_user_agent = payload
        .user_agent
        .as_deref()
        .and_then(tdm_core::sanitize_and_validate_user_agent);

    let parsed_sched = payload
        .scheduled_at
        .as_deref()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.with_timezone(&chrono::Utc));

    match state
        .manager
        .create_managed_media_download_with_all_options_scheduled(
            target_media_url,
            format_id,
            &initial_filename,
            &dest_path,
            prio,
            payload.thumbnail_url,
            clean_referer,
            clean_user_agent,
            parsed_sched,
        )
        .await
    {
        Ok(job) => {
            let job_id = job.id.clone();
            let fname = job.filename.clone();
            if job.state != tdm_core::JobState::Scheduled {
                let _ = state.manager.start_download(&job_id);
            }

            let v2_stage = state
                .db
                .get_task_v2(&job_id)
                .ok()
                .flatten()
                .map(|t| t.stage.as_str().to_string())
                .or_else(|| Some("queued".to_string()));

            Ok(Json(CreateDownloadResp {
                status: "ok".to_string(),
                job_id: Some(job_id),
                filename: Some(fname),
                state: Some(format!("{:?}", job.state).to_lowercase()),
                stage: v2_stage,
                message: Some(if job.state == tdm_core::JobState::Scheduled {
                    "Managed media download scheduled in TORI".to_string()
                } else {
                    "Managed media download started in TORI".to_string()
                }),
            }))
        }
        Err(e) => {
            let status = match e {
                tdm_core::EngineError::InvalidUrl(_) => StatusCode::BAD_REQUEST,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            };
            Err((
                status,
                Json(serde_json::json!({
                    "status": "error",
                    "message": format!("Failed to create media download: {}", e)
                })),
            ))
        }
    }
}

async fn handle_playlist_resolve(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(payload): Json<ResolvePlaylistReq>,
) -> Result<Json<tdm_core::PlaylistMetadata>, (StatusCode, Json<serde_json::Value>)> {
    if !authorize(&state, &headers, None).await {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({
                "status": "error",
                "message": "Authentication required."
            })),
        ));
    }

    let raw_url = payload.url.trim();
    if raw_url.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "status": "error",
                "message": "Missing playlist URL to resolve"
            })),
        ));
    }

    match state
        .resolver
        .resolve_playlist(raw_url, payload.limit)
        .await
    {
        Ok(metadata) => Ok(Json(metadata)),
        Err(e) => {
            let (status, msg) = match e {
                tdm_core::EngineError::InvalidUrl(msg) => (StatusCode::BAD_REQUEST, msg),
                tdm_core::EngineError::Other(msg) => (StatusCode::UNPROCESSABLE_ENTITY, msg),
                err => (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
            };
            Err((
                status,
                Json(serde_json::json!({
                    "status": "error",
                    "message": msg
                })),
            ))
        }
    }
}

async fn handle_open_playlist(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(payload): Json<OpenPlaylistReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    if !authorize(&state, &headers, None).await {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({
                "status": "error",
                "message": "Authentication required."
            })),
        ));
    }

    let timeout = std::time::Duration::from_secs(12);
    match state
        .manager
        .request_open_playlist_modal(&payload.url, timeout)
        .await
    {
        Ok(conf) => {
            let msg = if conf.confirmed {
                "Playlist selection dialog opened in TORI Desktop"
            } else {
                "Playlist modal request queued (headless engine mode)"
            };
            Ok(Json(serde_json::json!({
                "status": "ok",
                "confirmed": conf.confirmed,
                "gui_attached": state.manager.is_desktop_gui_attached(),
                "request_id": conf.request_id,
                "url": conf.url,
                "message": msg
            })))
        }
        Err(e) => {
            let (status, msg) = match e {
                tdm_core::EngineError::InvalidUrl(msg) => (StatusCode::BAD_REQUEST, msg),
                tdm_core::EngineError::Other(msg) => {
                    if msg.contains("Mix/Radio") {
                        (StatusCode::UNPROCESSABLE_ENTITY, msg)
                    } else {
                        (StatusCode::GATEWAY_TIMEOUT, msg)
                    }
                }
                err => (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
            };
            Err((
                status,
                Json(serde_json::json!({
                    "status": "error",
                    "confirmed": false,
                    "message": msg
                })),
            ))
        }
    }
}

async fn handle_playlist_enqueue(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(payload): Json<EnqueuePlaylistReq>,
) -> Result<Json<EnqueuePlaylistResp>, (StatusCode, Json<serde_json::Value>)> {
    if !authorize(&state, &headers, None).await {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({
                "status": "error",
                "message": "Authentication required."
            })),
        ));
    }

    if let Some(ref d) = payload.destination {
        if let Err(e) = tdm_core::DownloadManager::validate_destination_path(d) {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({
                    "status": "error",
                    "message": e.to_string()
                })),
            ));
        }
    }

    let raw_format = payload.format_id.as_deref().unwrap_or("best");
    let validated_format = match tdm_core::resolver::validate_format_id(raw_format) {
        Ok(f) => f,
        Err(e) => {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({
                    "status": "error",
                    "message": e.to_string()
                })),
            ));
        }
    };
    let format = validated_format.as_str();
    let ext = tdm_core::playlist_format_ext(Some(format));
    let sample_name = format!("playlist.{}", ext);
    let dest_path = state
        .manager
        .resolve_destination_folder(&sample_name, payload.destination.as_deref());
    let mut job_ids = Vec::new();

    let existing_jobs = state.db.list_jobs().unwrap_or_default();

    for item in payload.items {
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
            job_ids.push(existing.id.clone());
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
                job_ids.push(id);
            }
            Err(e) => {
                eprintln!(
                    "[TORI] Failed to enqueue playlist item '{}': {}",
                    item.title, e
                );
            }
        }
    }

    let count = job_ids.len();
    Ok(Json(EnqueuePlaylistResp {
        status: "ok".to_string(),
        enqueued_count: count,
        job_ids,
    }))
}

async fn handle_list_downloads(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
) -> Result<Json<JobListResp>, (StatusCode, Json<serde_json::Value>)> {
    if !authorize(&state, &headers, None).await {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({
                "status": "error",
                "message": "Authentication required."
            })),
        ));
    }

    match state.manager.list_downloads() {
        Ok(jobs) => {
            let summaries = jobs
                .into_iter()
                .map(|j| JobSummary {
                    id: j.id,
                    url: j.url,
                    filename: j.filename,
                    total_bytes: j.total_bytes,
                    downloaded_bytes: j.downloaded_bytes,
                    state: format!("{:?}", j.state).to_lowercase(),
                    job_type: format!("{:?}", j.job_type),
                    priority: format!("{:?}", j.priority).to_lowercase(),
                    created_at: j.created_at.to_rfc3339(),
                    thumbnail_url: j.thumbnail_url,
                })
                .collect();

            Ok(Json(JobListResp {
                status: "ok".to_string(),
                jobs: summaries,
            }))
        }
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({
                "status": "error",
                "message": e.to_string()
            })),
        )),
    }
}

async fn handle_get_download(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    if !authorize(&state, &headers, None).await {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({
                "status": "error",
                "message": "Authentication required."
            })),
        ));
    }

    match state.manager.get_download(&id) {
        Ok(Some(job)) => {
            let mut val = serde_json::to_value(&job).unwrap_or_default();
            if let Some(obj) = val.as_object_mut() {
                if let Ok(Some(task)) = state.db.get_task_v2(&id) {
                    obj.insert(
                        "stage".to_string(),
                        serde_json::Value::String(task.stage.as_str().to_string()),
                    );
                }
            }
            Ok(Json(val))
        }
        Ok(None) => Err((
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "status": "error",
                "message": "Download not found"
            })),
        )),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({
                "status": "error",
                "message": e.to_string()
            })),
        )),
    }
}

async fn handle_pause_download(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    if !authorize(&state, &headers, None).await {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"status": "error"})),
        ));
    }

    match state.manager.pause_download(&id) {
        Ok(_) => Ok(Json(serde_json::json!({"status": "ok", "job_id": id}))),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"status": "error", "message": e.to_string()})),
        )),
    }
}

async fn handle_resume_download(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    if !authorize(&state, &headers, None).await {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"status": "error"})),
        ));
    }

    match state.manager.resume_download(&id) {
        Ok(_) => Ok(Json(serde_json::json!({"status": "ok", "job_id": id}))),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"status": "error", "message": e.to_string()})),
        )),
    }
}

async fn handle_cancel_download(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    if !authorize(&state, &headers, None).await {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"status": "error"})),
        ));
    }

    match state.manager.cancel_download(&id) {
        Ok(_) => Ok(Json(serde_json::json!({"status": "ok", "job_id": id}))),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"status": "error", "message": e.to_string()})),
        )),
    }
}

async fn handle_retry_download(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    if !authorize(&state, &headers, None).await {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"status": "error"})),
        ));
    }

    match state.manager.get_download(&id) {
        Ok(Some(_)) => {
            let _ = state.manager.retry_download(&id);
            Ok(Json(serde_json::json!({"status": "ok", "job_id": id})))
        }
        Ok(None) => Err((
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"status": "error", "message": "Download not found"})),
        )),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"status": "error", "message": e.to_string()})),
        )),
    }
}

async fn handle_reschedule_download(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(payload): Json<RescheduleReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    if !authorize(&state, &headers, None).await {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"status": "error", "message": "Authentication required."})),
        ));
    }

    let parsed_time = match payload.scheduled_at {
        Some(ref s) if !s.trim().is_empty() => {
            match chrono::DateTime::parse_from_rfc3339(s.trim()) {
                Ok(dt) => Some(dt.with_timezone(&chrono::Utc)),
                Err(_) => {
                    return Err((
                        StatusCode::BAD_REQUEST,
                        Json(serde_json::json!({
                            "status": "error",
                            "message": "Invalid scheduled_at format. RFC 3339 UTC string required."
                        })),
                    ));
                }
            }
        }
        _ => None,
    };

    match state.manager.reschedule_download(&id, parsed_time) {
        Ok(_) => Ok(Json(serde_json::json!({
            "status": "ok",
            "job_id": id,
            "scheduled_at": parsed_time.map(|t| t.to_rfc3339())
        }))),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"status": "error", "message": e.to_string()})),
        )),
    }
}

async fn handle_delete_download(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    if !authorize(&state, &headers, None).await {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"status": "error"})),
        ));
    }

    match state.manager.delete_download(&id, false) {
        Ok(_) => Ok(Json(serde_json::json!({"status": "ok", "job_id": id}))),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"status": "error", "message": e.to_string()})),
        )),
    }
}

async fn handle_open_progress(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    if !authorize(&state, &headers, None).await {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"status": "error", "message": "Authentication required"})),
        ));
    }

    match state.manager.get_download(&id) {
        Ok(Some(_)) => {
            state
                .manager
                .event_bus()
                .emit(tdm_core::DownloadEvent::OpenProgressWindow { id: id.clone() });
            Ok(Json(serde_json::json!({
                "status": "ok",
                "action": "open_progress",
                "job_id": id,
                "message": "Progress window requested"
            })))
        }
        Ok(None) => Err((
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"status": "error", "message": "Download not found"})),
        )),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"status": "error", "message": e.to_string()})),
        )),
    }
}

async fn handle_show_window(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    if !authorize(&state, &headers, None).await {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"status": "error"})),
        ));
    }

    state
        .manager
        .event_bus()
        .emit(tdm_core::DownloadEvent::ShowWindow);
    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": "Window focus request emitted"
    })))
}

async fn handle_hide_window(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    if !authorize(&state, &headers, None).await {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"status": "error"})),
        ));
    }

    state
        .manager
        .event_bus()
        .emit(tdm_core::DownloadEvent::HideWindow);
    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": "Window hide request emitted"
    })))
}

async fn handle_events(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(query): Query<EventQuery>,
) -> Result<
    Sse<impl Stream<Item = Result<Event, std::convert::Infallible>>>,
    (StatusCode, Json<serde_json::Value>),
> {
    if !authorize(&state, &headers, query.token.as_deref()).await {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"status": "error", "message": "Authentication required."})),
        ));
    }

    let mut rx = state.manager.event_bus().subscribe();
    let stream = async_stream::stream! {
        loop {
            match rx.recv().await {
                Ok(event) => match event {
                    tdm_core::DownloadEvent::Progress(p) => {
                        if let Ok(data) = serde_json::to_string(&p) {
                            yield Ok(Event::default().event("progress").data(data));
                        }
                    }
                    tdm_core::DownloadEvent::V2Progress(p) => {
                        if let Ok(data) = serde_json::to_string(&p) {
                            yield Ok(Event::default().event("v2_progress").data(data));
                        }
                    }
                    tdm_core::DownloadEvent::StateChanged { id, state: s, error } => {
                        let payload = serde_json::json!({
                            "id": id,
                            "state": format!("{:?}", s).to_lowercase(),
                            "error": error
                        });
                        yield Ok(Event::default().event("state_changed").data(payload.to_string()));
                    }
                    tdm_core::DownloadEvent::ShowWindow => {
                        yield Ok(Event::default().event("show_window").data("{}"));
                    }
                    tdm_core::DownloadEvent::HideWindow => {
                        yield Ok(Event::default().event("hide_window").data("{}"));
                    }
                    tdm_core::DownloadEvent::OpenProgressWindow { id } => {
                        let payload = serde_json::json!({ "id": id });
                        yield Ok(Event::default().event("open_progress").data(payload.to_string()));
                    }
                    tdm_core::DownloadEvent::Deleted { id } => {
                        let payload = serde_json::json!({ "id": id });
                        yield Ok(Event::default().event("deleted").data(payload.to_string()));
                    }
                    tdm_core::DownloadEvent::OpenPlaylistModal { url } => {
                        let payload = serde_json::json!({ "url": url });
                        yield Ok(Event::default().event("open_playlist").data(payload.to_string()));
                    }
                },
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    yield Ok(Event::default().event("resync_required").data("{}"));
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    break;
                }
            }
        }
    };

    Ok(Sse::new(stream).keep_alive(KeepAlive::default().interval(Duration::from_secs(15))))
}

// ---------------------------------------------------------------------------
// Configuration & Lifecycle
// ---------------------------------------------------------------------------

pub fn get_or_create_token(db: &Database) -> String {
    if let Ok(Some(tok)) = db.get_setting("browser_integration_token") {
        let trimmed = tok.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }

    // Check if key exists in app_settings JSON
    if let Ok(Some(saved)) = db.get_setting("app_settings") {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&saved) {
            if let Some(key) = val.get("key").and_then(|k| k.as_str()) {
                let trimmed = key.trim();
                if !trimmed.is_empty() {
                    let _ = db.set_setting("browser_integration_token", trimmed);
                    return trimmed.to_string();
                }
            }
        }
    }

    // Generate secure pairing token: tori_<hex32>
    let u1 = uuid::Uuid::new_v4();
    let u2 = uuid::Uuid::new_v4();
    let token = format!(
        "tori_{}{}",
        hex::encode(&u1.as_bytes()[..8]),
        hex::encode(&u2.as_bytes()[..8])
    );
    let _ = db.set_setting("browser_integration_token", &token);
    token
}

pub fn get_configured_port(db: &Database) -> u16 {
    if let Ok(env_port) = std::env::var("TORI_SERVER_PORT") {
        if let Ok(p) = env_port.trim().parse::<u16>() {
            if p > 0 {
                return p;
            }
        }
    }
    if let Ok(Some(saved)) = db.get_setting("app_settings") {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&saved) {
            if let Some(p) = val.get("port").and_then(|p| p.as_u64()) {
                if (1024..=65535).contains(&p) {
                    return p as u16;
                }
            }
        }
    }
    if std::env::var("TORI_QA_PROFILE").is_ok() {
        return 6810;
    }
    DEFAULT_PORT
}

pub fn build_router(state: Arc<ServerState>) -> Router {
    Router::new()
        .route("/api/v1/ping", get(handle_status))
        .route("/api/v1/status", get(handle_status))
        .route("/api/v1/pair", post(handle_pair))
        .route("/api/v1/pair/status", get(handle_pair_status))
        .route(
            "/api/v1/downloads",
            post(handle_create_download).get(handle_list_downloads),
        )
        .route("/api/v1/downloads/{id}", get(handle_get_download))
        .route("/api/v1/downloads/{id}/pause", post(handle_pause_download))
        .route(
            "/api/v1/downloads/{id}/resume",
            post(handle_resume_download),
        )
        .route(
            "/api/v1/downloads/{id}/cancel",
            post(handle_cancel_download),
        )
        .route("/api/v1/downloads/{id}/retry", post(handle_retry_download))
        .route(
            "/api/v1/downloads/{id}/reschedule",
            post(handle_reschedule_download),
        )
        .route(
            "/api/v1/downloads/{id}/delete",
            post(handle_delete_download),
        )
        .route(
            "/api/v1/downloads/{id}/progress",
            post(handle_open_progress),
        )
        .route("/api/v1/window/show", post(handle_show_window))
        .route("/api/v1/window/hide", post(handle_hide_window))
        .route("/api/v1/events", get(handle_events))
        .route("/api/v1/media/status", get(handle_media_status))
        .route("/api/v1/media/resolve", post(handle_media_resolve))
        .route("/api/v1/media/download", post(handle_create_media_download))
        .route(
            "/api/v1/media/playlist/resolve",
            post(handle_playlist_resolve),
        )
        .route(
            "/api/v1/media/playlist/enqueue",
            post(handle_playlist_enqueue),
        )
        .route("/api/v1/media/playlist/open", post(handle_open_playlist))
        .route("/api/v1/thumbnails/{id}", get(handle_get_thumbnail))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security_middleware,
        ))
        .with_state(state)
}

async fn handle_get_thumbnail(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(query): Query<EventQuery>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, (StatusCode, &'static str)> {
    if !authorize(&state, &headers, query.token.as_deref()).await {
        return Err((StatusCode::UNAUTHORIZED, "Authentication required"));
    }
    let clean_id = id
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '-')
        .collect::<String>();
    if clean_id.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "Invalid thumbnail id"));
    }
    let cache_dir = tdm_core::engine::get_thumbnail_cache_dir();
    let file_path = cache_dir.join(format!("{}.jpg", clean_id));
    if file_path.exists() {
        if let Ok(bytes) = tokio::fs::read(&file_path).await {
            let mut headers = HeaderMap::new();
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
            headers.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=86400"),
            );
            return Ok((headers, bytes));
        }
    }
    Err((StatusCode::NOT_FOUND, "Thumbnail not found"))
}

pub async fn start_server(
    manager: Arc<DownloadManager>,
    db: Database,
    shutdown: CancellationToken,
) -> Result<(u16, String), String> {
    let (port, token, _handle) = start_server_with_handle(manager, db, shutdown).await?;
    Ok((port, token))
}

pub async fn start_server_with_handle(
    manager: Arc<DownloadManager>,
    db: Database,
    shutdown: CancellationToken,
) -> Result<(u16, String, ServerTokenHandle), String> {
    let port = get_configured_port(&db);
    let token = get_or_create_token(&db);

    let mut allowed_extension_ids = vec![
        "jfnfgmcbgapcpieaonbaolgebjaejcdm".to_string(), // Deterministic Chrome/Edge extension ID
        "bflchfddfgkfglmjapohkjmldepflkbe".to_string(),
        crate::registry::DEFAULT_FIREFOX_EXTENSION_ID.to_string(), // Firefox Gecko Add-on ID
    ];

    // Support trusted development extension ID from database setting or environment variable
    if let Ok(Some(custom_id)) = db.get_setting("custom_extension_id") {
        let trimmed = custom_id.trim();
        if !trimmed.is_empty()
            && !allowed_extension_ids
                .iter()
                .any(|id| id.eq_ignore_ascii_case(trimmed))
        {
            allowed_extension_ids.push(trimmed.to_string());
        }
    }

    if let Ok(env_ids) = std::env::var("TORI_ALLOWED_EXTENSION_ID") {
        for env_id in env_ids.split(',') {
            let trimmed = env_id.trim();
            if !trimmed.is_empty()
                && !allowed_extension_ids
                    .iter()
                    .any(|id| id.eq_ignore_ascii_case(trimmed))
            {
                allowed_extension_ids.push(trimmed.to_string());
            }
        }
    }

    // Try preferred port, and if conflict, try next available ports
    let mut bound_listener = None;
    let mut bound_port = port;

    for candidate in [port, 6801, 6802, 6803, 0] {
        let addr = SocketAddr::from(([127, 0, 0, 1], candidate));
        match TcpListener::bind(addr).await {
            Ok(l) => {
                bound_port = l.local_addr().map(|a| a.port()).unwrap_or(candidate);
                bound_listener = Some(l);
                break;
            }
            Err(e) => {
                eprintln!(
                    "[TORI Server] Port {} unavailable ({}). Checking next candidate...",
                    candidate, e
                );
            }
        }
    }

    let listener = bound_listener
        .ok_or_else(|| "Failed to bind to any 127.0.0.1 port for integration server".to_string())?;

    let _ = db.set_setting("active_server_port", &bound_port.to_string());

    let config = ServerConfig {
        port: bound_port,
        token: token.clone(),
        allowed_extension_ids,
    };

    let shared_config = Arc::new(RwLock::new(config));
    let token_handle = ServerTokenHandle {
        config: shared_config.clone(),
    };

    let server_state = Arc::new(ServerState {
        manager,
        db: db.clone(),
        config: shared_config,
        resolver: Arc::new(tdm_core::MediaResolver::new().with_database(db)),
        discovery_limiter: tdm_core::TokenBucketLimiter::new(tdm_core::RateLimitConfig::discovery()),
        standard_limiter: tdm_core::TokenBucketLimiter::new(tdm_core::RateLimitConfig::standard()),
        media_limiter: tdm_core::TokenBucketLimiter::new(tdm_core::RateLimitConfig::media_resolve()),
    });

    let app = build_router(server_state);

    eprintln!(
        "[TORI Server] Integration HTTP/SSE server listening on http://127.0.0.1:{}",
        bound_port
    );

    tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                shutdown.cancelled().await;
                eprintln!("[TORI Server] Shutting down integration server cleanly");
            })
            .await
            .unwrap_or_else(|e| eprintln!("[TORI Server] Server error: {}", e));
    });

    Ok((bound_port, token, token_handle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_allowed_origin_authorized_chrome() {
        let allowed = vec!["jfnfgmcbgapcpieaonbaolgebjaejcdm".to_string()];
        assert!(is_allowed_origin(
            "chrome-extension://jfnfgmcbgapcpieaonbaolgebjaejcdm",
            &allowed
        ));
        assert!(is_allowed_origin(
            "chrome-extension://jfnfgmcbgapcpieaonbaolgebjaejcdm/",
            &allowed
        ));
        assert!(is_allowed_origin(
            "CHROME-EXTENSION://JFNFGMCBGAPCPIEAONBAOLGEBJAEJCDM",
            &allowed
        ));
    }

    #[test]
    fn test_is_allowed_origin_authorized_edge() {
        let allowed = vec!["bflchfddfgkfglmjapohkjmldepflkbe".to_string()];
        assert!(is_allowed_origin(
            "edge-extension://bflchfddfgkfglmjapohkjmldepflkbe",
            &allowed
        ));
        assert!(is_allowed_origin(
            "edge-extension://bflchfddfgkfglmjapohkjmldepflkbe/",
            &allowed
        ));
    }

    #[test]
    fn test_is_allowed_origin_unauthorized_extension() {
        let allowed = vec!["jfnfgmcbgapcpieaonbaolgebjaejcdm".to_string()];
        assert!(!is_allowed_origin(
            "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            &allowed
        ));
        assert!(!is_allowed_origin(
            "edge-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            &allowed
        ));
    }

    #[test]
    fn test_is_allowed_origin_spoofed_substring() {
        let allowed = vec!["jfnfgmcbgapcpieaonbaolgebjaejcdm".to_string()];
        // Substring prefix or suffix attacks
        assert!(!is_allowed_origin(
            "chrome-extension://jfnfgmcbgapcpieaonbaolgebjaejcdm_extra",
            &allowed
        ));
        assert!(!is_allowed_origin(
            "chrome-extension://fake_jfnfgmcbgapcpieaonbaolgebjaejcdm",
            &allowed
        ));
        assert!(!is_allowed_origin(
            "chrome-extension://jfnfgmcbgapcpieaonbaolgebjaejcdm.attacker.com",
            &allowed
        ));
        assert!(!is_allowed_origin(
            "https://jfnfgmcbgapcpieaonbaolgebjaejcdm",
            &allowed
        ));
    }

    #[test]
    fn test_is_allowed_origin_malformed() {
        let allowed = vec!["jfnfgmcbgapcpieaonbaolgebjaejcdm".to_string()];
        assert!(!is_allowed_origin("chrome-extension://", &allowed));
        assert!(!is_allowed_origin("chrome-extension:///", &allowed));
        assert!(!is_allowed_origin(
            "chrome-extension://jfnfgmcbgapcpieaonbaolgebjaejcdm:8080",
            &allowed
        ));
        assert!(!is_allowed_origin(
            "chrome-extension://jfnfgmcbgapcpieaonbaolgebjaejcdm@attacker.com",
            &allowed
        ));
        assert!(!is_allowed_origin(
            "chrome-extension://jfnfgmcbgapcpieaonbaolgebjaejcdm/path/page.html",
            &allowed
        ));
        assert!(!is_allowed_origin("", &allowed));
        assert!(!is_allowed_origin("   ", &allowed));
    }

    #[test]
    fn test_is_allowed_origin_empty_allowlist() {
        let empty: Vec<String> = vec![];
        assert!(!is_allowed_origin(
            "chrome-extension://jfnfgmcbgapcpieaonbaolgebjaejcdm",
            &empty
        ));
        assert!(!is_allowed_origin(
            "edge-extension://bflchfddfgkfglmjapohkjmldepflkbe",
            &empty
        ));
    }

    #[test]
    fn test_is_allowed_origin_trusted_desktop_and_tauri() {
        let allowed = vec!["jfnfgmcbgapcpieaonbaolgebjaejcdm".to_string()];
        assert!(is_allowed_origin("tauri://localhost", &allowed));
        assert!(is_allowed_origin("tauri://localhost/", &allowed));
        assert!(is_allowed_origin("http://tauri.localhost", &allowed));
        assert!(is_allowed_origin("http://tauri.localhost/", &allowed));
        assert!(is_allowed_origin("https://tauri.localhost", &allowed));
        // `Origin: null` must be rejected (sandboxed iframes / data: URIs emit null origin)
        assert!(!is_allowed_origin("null", &allowed));

        // Reject spoofed desktop domains
        assert!(!is_allowed_origin(
            "http://tauri.localhost.attacker.com",
            &allowed
        ));
        assert!(!is_allowed_origin(
            "https://tauri.localhost.attacker.com",
            &allowed
        ));
        assert!(!is_allowed_origin("http://tauri.localhost:3000", &allowed));
    }

    #[test]
    fn test_is_allowed_origin_rejects_websites() {
        let allowed = vec!["jfnfgmcbgapcpieaonbaolgebjaejcdm".to_string()];
        assert!(!is_allowed_origin("https://google.com", &allowed));
        assert!(!is_allowed_origin("https://youtube.com", &allowed));
        assert!(!is_allowed_origin("http://localhost:3000", &allowed));
        assert!(!is_allowed_origin("http://127.0.0.1:8080", &allowed));
    }

    #[test]
    fn test_is_allowed_origin_firefox() {
        let allowed = vec![
            "jfnfgmcbgapcpieaonbaolgebjaejcdm".to_string(),
            "tori-download-manager@toridm.org".to_string(),
        ];
        // Standard Firefox UUID origin
        assert!(is_allowed_origin(
            "moz-extension://a1b2c3d4-e5f6-7a8b-9c0d-1e2f3a4b5c6d",
            &allowed
        ));
        assert!(is_allowed_origin(
            "moz-extension://a1b2c3d4-e5f6-7a8b-9c0d-1e2f3a4b5c6d/",
            &allowed
        ));
        assert!(is_allowed_origin(
            "MOZ-EXTENSION://A1B2C3D4-E5F6-7A8B-9C0D-1E2F3A4B5C6D",
            &allowed
        ));

        // Empty allowlist rejects Firefox origins
        let empty: Vec<String> = vec![];
        assert!(!is_allowed_origin(
            "moz-extension://a1b2c3d4-e5f6-7a8b-9c0d-1e2f3a4b5c6d",
            &empty
        ));

        // Malformed or spoofed Firefox origins
        assert!(!is_allowed_origin("moz-extension://", &allowed));
        assert!(!is_allowed_origin(
            "moz-extension://invalid-uuid-too-short",
            &allowed
        ));
        assert!(!is_allowed_origin(
            "moz-extension://a1b2c3d4-e5f6-7a8b-9c0d-1e2f3a4b5c6d@attacker.com",
            &allowed
        ));
    }
}
