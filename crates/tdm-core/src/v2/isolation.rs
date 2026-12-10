//! Gate 38.7B — Windows Desktop Isolation Subsystem
//!
//! Enforces strict separation between installed production TORI v1.0.9 and isolated
//! QA/development desktop instances, eliminating single-instance Named Pipe collisions,
//! Mutex conflicts, WebView2 user-data sharing, and SQLite corruption.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

pub const PROD_IPC_PIPE: &str = r"\\.\pipe\tori-download-manager-ipc";
pub const PROD_APP_IDENTIFIER: &str = "com.tori.downloadmanager";
pub const PROD_SERVER_PORT: u16 = 6800;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IsolationConfig {
    pub is_isolated: bool,
    pub profile_id: Option<String>,
    pub data_dir: PathBuf,
    pub webview2_dir: PathBuf,
    pub db_path: PathBuf,
    pub downloads_dir: PathBuf,
    pub ipc_pipe_name: String,
    pub app_identifier: String,
    pub server_port: u16,
}

#[derive(Debug, PartialEq, Eq)]
pub enum IsolationError {
    ProductionConflict {
        resource: &'static str,
        path: String,
    },
    JunctionViolation {
        path: String,
        target: String,
    },
    InvalidProfileName(String),
    DirectoryCreationFailed {
        path: String,
        error: String,
    },
}

impl fmt::Display for IsolationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ProductionConflict { resource, path } => {
                write!(
                    f,
                    "Production conflict: isolated QA mode cannot use production {} ('{}')",
                    resource, path
                )
            }
            Self::JunctionViolation { path, target } => {
                write!(
                    f,
                    "Junction security violation: QA directory '{}' points to protected target '{}'",
                    path, target
                )
            }
            Self::InvalidProfileName(name) => {
                write!(
                    f,
                    "Invalid QA profile name '{}': must be 1-32 alphanumeric or hyphen characters",
                    name
                )
            }
            Self::DirectoryCreationFailed { path, error } => {
                write!(f, "Failed to create QA directory '{}': {}", path, error)
            }
        }
    }
}

impl std::error::Error for IsolationError {}

impl IsolationConfig {
    /// Returns true if isolated QA environment variables (`TORI_QA_PROFILE` or `TORI_DATA_DIR`)
    /// are currently set and non-empty.
    pub fn is_env_active() -> bool {
        let has_profile = std::env::var("TORI_QA_PROFILE")
            .ok()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        let has_data_dir = std::env::var("TORI_DATA_DIR")
            .ok()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        has_profile || has_data_dir
    }

    /// Resolves the effective isolation configuration based on environment variables.
    ///
    /// If neither `TORI_QA_PROFILE` nor `TORI_DATA_DIR` is set, returns standard production configuration.
    /// If an isolated QA profile is active, enforces strict fail-closed safety checks.
    pub fn resolve() -> Result<Self, IsolationError> {
        let qa_profile_var = std::env::var("TORI_QA_PROFILE")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let data_dir_var = std::env::var("TORI_DATA_DIR")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let is_qa_profile = qa_profile_var.is_some();
        let is_custom_data = data_dir_var.is_some();

        // Determine if isolated mode is requested
        let is_isolated = is_qa_profile || is_custom_data;

        if !is_isolated {
            // Standard 100% production configuration
            let app_data = std::env::var("APPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from(".tdm-data"));
            let data_dir = app_data.join("tori-download-manager");
            let db_path = data_dir.join("tdm_storage.sqlite");
            let webview2_dir = std::env::var("WEBVIEW2_USER_DATA_FOLDER")
                .map(PathBuf::from)
                .unwrap_or_else(|_| {
                    std::env::var("LOCALAPPDATA")
                        .map(|l| {
                            PathBuf::from(l)
                                .join("com.tori.downloadmanager")
                                .join("EBWebView")
                        })
                        .unwrap_or_else(|_| data_dir.join("EBWebView"))
                });
            let downloads_dir = std::env::var("USERPROFILE")
                .map(|p| PathBuf::from(p).join("Downloads"))
                .unwrap_or_else(|_| PathBuf::from("."));

            return Ok(Self {
                is_isolated: false,
                profile_id: None,
                data_dir,
                webview2_dir,
                db_path,
                downloads_dir,
                ipc_pipe_name: PROD_IPC_PIPE.to_string(),
                app_identifier: PROD_APP_IDENTIFIER.to_string(),
                server_port: PROD_SERVER_PORT,
            });
        }

        // Isolated QA / Development mode
        let profile_id = if let Some(ref prof) = qa_profile_var {
            Self::validate_profile_id(prof)?;
            prof.clone()
        } else {
            // Derive deterministic profile ID from custom data dir hash
            let custom_dir = data_dir_var.as_ref().unwrap();
            let mut hash: u64 = 0xcbf29ce484222325;
            for byte in custom_dir.to_lowercase().as_bytes() {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x100000001b3);
            }
            format!("dir-{:012x}", hash & 0x0000_ffff_ffff_ffff)
        };

        // Resolve QA Data Directory
        let data_dir = if let Some(custom) = data_dir_var {
            PathBuf::from(custom)
        } else {
            PathBuf::from(r"F:\TORI\qa")
                .join(&profile_id)
                .join("appdata")
        };

        // Fail-closed: Verify data_dir does not collide with production
        Self::assert_not_production_data_dir(&data_dir)?;

        // Ensure QA data directory exists
        if !data_dir.exists() {
            fs::create_dir_all(&data_dir).map_err(|e| IsolationError::DirectoryCreationFailed {
                path: data_dir.to_string_lossy().to_string(),
                error: e.to_string(),
            })?;
        }

        // Resolve SQLite DB path
        let db_path = data_dir.join("tdm_storage.sqlite");
        Self::assert_not_production_db(&db_path)?;

        // Resolve WebView2 Profile Directory
        let webview2_dir = if let Ok(wv) = std::env::var("WEBVIEW2_USER_DATA_FOLDER") {
            let p = PathBuf::from(wv.trim());
            Self::assert_not_production_webview2(&p)?;
            p
        } else {
            PathBuf::from(r"F:\TORI\qa")
                .join(&profile_id)
                .join("webview2")
        };
        if !webview2_dir.exists() {
            fs::create_dir_all(&webview2_dir).map_err(|e| {
                IsolationError::DirectoryCreationFailed {
                    path: webview2_dir.to_string_lossy().to_string(),
                    error: e.to_string(),
                }
            })?;
        }

        // Resolve Downloads Directory
        let downloads_dir = if let Ok(dl) = std::env::var("TORI_DOWNLOADS_DIR") {
            let p = PathBuf::from(dl.trim());
            Self::assert_not_production_downloads(&p)?;
            p
        } else {
            PathBuf::from(r"F:\TORI\qa")
                .join(&profile_id)
                .join("downloads")
        };
        if !downloads_dir.exists() {
            fs::create_dir_all(&downloads_dir).map_err(|e| {
                IsolationError::DirectoryCreationFailed {
                    path: downloads_dir.to_string_lossy().to_string(),
                    error: e.to_string(),
                }
            })?;
        }

        // Resolve Named Pipe Name
        let ipc_pipe_name = if let Ok(pipe) = std::env::var("TORI_IPC_PIPE") {
            let trimmed = pipe.trim().to_string();
            if trimmed == PROD_IPC_PIPE {
                return Err(IsolationError::ProductionConflict {
                    resource: "Named Pipe",
                    path: trimmed,
                });
            }
            trimmed
        } else {
            format!(r"\\.\pipe\tori-qa-{}-ipc", profile_id)
        };

        // Resolve App Identifier (for single-instance mutex and window class isolation)
        let app_identifier = format!("{}.qa.{}", PROD_APP_IDENTIFIER, profile_id);

        // Resolve Server Port (avoid production 6800)
        let server_port = if let Ok(port_str) = std::env::var("TORI_SERVER_PORT") {
            port_str.trim().parse::<u16>().unwrap_or(6810)
        } else {
            6810
        };

        // Export environment variables so child threads and crates inherit the isolation contract
        std::env::set_var("TORI_DATA_DIR", &data_dir);
        std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &webview2_dir);
        std::env::set_var("TORI_IPC_PIPE", &ipc_pipe_name);
        std::env::set_var("TORI_DOWNLOADS_DIR", &downloads_dir);
        std::env::set_var("TORI_SERVER_PORT", server_port.to_string());

        Ok(Self {
            is_isolated: true,
            profile_id: Some(profile_id),
            data_dir,
            webview2_dir,
            db_path,
            downloads_dir,
            ipc_pipe_name,
            app_identifier,
            server_port,
        })
    }

    pub fn validate_profile_id(id: &str) -> Result<(), IsolationError> {
        if id.is_empty() || id.len() > 32 {
            return Err(IsolationError::InvalidProfileName(id.to_string()));
        }
        if !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(IsolationError::InvalidProfileName(id.to_string()));
        }
        Ok(())
    }

    pub fn normalize_path_for_comparison(p: &Path) -> String {
        let canonical = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        canonical
            .to_string_lossy()
            .to_lowercase()
            .replace('/', "\\")
    }

    pub fn assert_not_production_data_dir(dir: &Path) -> Result<(), IsolationError> {
        if let Ok(app_data) = std::env::var("APPDATA") {
            let prod_data = PathBuf::from(app_data).join("tori-download-manager");
            let norm_target = Self::normalize_path_for_comparison(dir);
            let norm_prod = Self::normalize_path_for_comparison(&prod_data);

            if norm_target == norm_prod || norm_target.starts_with(&norm_prod) {
                return Err(IsolationError::ProductionConflict {
                    resource: "Data Directory",
                    path: dir.to_string_lossy().to_string(),
                });
            }
        }
        Ok(())
    }

    pub fn assert_not_production_db(db_path: &Path) -> Result<(), IsolationError> {
        if let Ok(app_data) = std::env::var("APPDATA") {
            let prod_db = PathBuf::from(app_data)
                .join("tori-download-manager")
                .join("tdm_storage.sqlite");
            let norm_target = Self::normalize_path_for_comparison(db_path);
            let norm_prod = Self::normalize_path_for_comparison(&prod_db);

            if norm_target == norm_prod {
                return Err(IsolationError::ProductionConflict {
                    resource: "SQLite Database",
                    path: db_path.to_string_lossy().to_string(),
                });
            }
        }
        Ok(())
    }

    pub fn assert_not_production_webview2(dir: &Path) -> Result<(), IsolationError> {
        if let Ok(local_data) = std::env::var("LOCALAPPDATA") {
            let prod_wv = PathBuf::from(local_data)
                .join("com.tori.downloadmanager")
                .join("EBWebView");
            let norm_target = Self::normalize_path_for_comparison(dir);
            let norm_prod = Self::normalize_path_for_comparison(&prod_wv);

            if norm_target == norm_prod || norm_target.starts_with(&norm_prod) {
                return Err(IsolationError::ProductionConflict {
                    resource: "WebView2 User Data",
                    path: dir.to_string_lossy().to_string(),
                });
            }
        }
        Ok(())
    }

    pub fn assert_not_production_downloads(dir: &Path) -> Result<(), IsolationError> {
        if let Ok(profile) = std::env::var("USERPROFILE") {
            let prod_dl = PathBuf::from(profile).join("Downloads");
            let norm_target = Self::normalize_path_for_comparison(dir);
            let norm_prod = Self::normalize_path_for_comparison(&prod_dl);

            if norm_target == norm_prod {
                return Err(IsolationError::ProductionConflict {
                    resource: "Downloads Directory",
                    path: dir.to_string_lossy().to_string(),
                });
            }
        }
        Ok(())
    }
}
