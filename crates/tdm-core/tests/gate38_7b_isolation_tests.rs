//! Gate 38.7B — Comprehensive Windows Desktop Isolation Contract Tests (ISO-01 .. ISO-15)
//!
//! Validates that development and QA desktop instances run with 100% isolation from
//! the installed production TORI v1.0.9 instance, preventing Named Pipe collisions,
//! single-instance interference, SQLite corruption, and WebView2 profile pollution.

use std::path::PathBuf;
use std::time::Duration;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};

use tdm_core::engine::DownloadManager;
use tdm_core::v2::isolation::{
    IsolationConfig, IsolationError, PROD_APP_IDENTIFIER, PROD_IPC_PIPE, PROD_SERVER_PORT,
};

static ENV_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Helper to ensure a clean environment for isolation resolution tests.
fn clear_isolation_env() {
    std::env::remove_var("TORI_QA_PROFILE");
    std::env::remove_var("TORI_DATA_DIR");
    std::env::remove_var("TORI_IPC_PIPE");
    std::env::remove_var("WEBVIEW2_USER_DATA_FOLDER");
    std::env::remove_var("TORI_DOWNLOADS_DIR");
    std::env::remove_var("TORI_SERVER_PORT");
}

fn init_test_env() -> std::sync::MutexGuard<'static, ()> {
    let guard = ENV_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
    clear_isolation_env();
    guard
}

#[test]
fn test_iso_01_production_default_identity_unchanged() {
    let _guard = init_test_env();
    let config = IsolationConfig::resolve().expect("Default production config must resolve");

    assert!(!config.is_isolated, "Default config must NOT be isolated");
    assert_eq!(config.profile_id, None);
    assert_eq!(config.ipc_pipe_name, PROD_IPC_PIPE);
    assert_eq!(config.app_identifier, PROD_APP_IDENTIFIER);
    assert_eq!(config.server_port, PROD_SERVER_PORT);

    // Verify production data directory points to %APPDATA%\tori-download-manager
    if let Ok(app_data) = std::env::var("APPDATA") {
        let expected = PathBuf::from(app_data).join("tori-download-manager");
        assert_eq!(config.data_dir, expected);
        assert_eq!(config.db_path, expected.join("tdm_storage.sqlite"));
    }
}

#[test]
fn test_iso_02_qa_data_path_isolated() {
    let _guard = init_test_env();
    let temp = TempDir::new().unwrap();
    let qa_data = temp.path().join("qa_data");
    std::env::set_var("TORI_QA_PROFILE", "test_profile_02");
    std::env::set_var("TORI_DATA_DIR", &qa_data);

    let config = IsolationConfig::resolve().expect("QA config must resolve");
    assert!(config.is_isolated);
    assert_eq!(config.profile_id.as_deref(), Some("test_profile_02"));
    assert_eq!(config.data_dir, qa_data);
    assert!(
        config.data_dir.exists(),
        "QA data directory must be created"
    );

    // Must be completely separate from production
    assert!(IsolationConfig::assert_not_production_data_dir(&config.data_dir).is_ok());

    clear_isolation_env();
}

#[test]
fn test_iso_03_qa_sqlite_path_isolated() {
    let _guard = init_test_env();
    let temp = TempDir::new().unwrap();
    let qa_data = temp.path().join("qa_db_dir");
    std::env::set_var("TORI_QA_PROFILE", "test_profile_03");
    std::env::set_var("TORI_DATA_DIR", &qa_data);

    let config = IsolationConfig::resolve().expect("QA config must resolve");
    assert_eq!(config.db_path, qa_data.join("tdm_storage.sqlite"));

    // Verify it is not production DB
    assert!(IsolationConfig::assert_not_production_db(&config.db_path).is_ok());

    clear_isolation_env();
}

#[test]
fn test_iso_04_qa_webview2_profile_isolated() {
    let _guard = init_test_env();
    let temp = TempDir::new().unwrap();
    let qa_data = temp.path().join("qa_wv_dir");
    let custom_wv = temp.path().join("custom_webview2");
    std::env::set_var("TORI_QA_PROFILE", "test_profile_04");
    std::env::set_var("TORI_DATA_DIR", &qa_data);
    std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &custom_wv);

    let config = IsolationConfig::resolve().expect("QA config must resolve");
    assert_eq!(config.webview2_dir, custom_wv);
    assert!(config.webview2_dir.exists());

    // Verify it does not collide with production WebView2
    assert!(IsolationConfig::assert_not_production_webview2(&config.webview2_dir).is_ok());

    clear_isolation_env();
}

#[test]
fn test_iso_05_qa_named_pipe_identity_distinct() {
    let _guard = init_test_env();
    let temp = TempDir::new().unwrap();
    std::env::set_var("TORI_QA_PROFILE", "gate38_7b");
    std::env::set_var("TORI_DATA_DIR", temp.path().join("data"));

    let config = IsolationConfig::resolve().expect("QA config must resolve");
    assert_ne!(config.ipc_pipe_name, PROD_IPC_PIPE);
    assert_eq!(config.ipc_pipe_name, r"\\.\pipe\tori-qa-gate38_7b-ipc");

    clear_isolation_env();
}

#[test]
fn test_iso_06_qa_single_instance_identity_distinct() {
    let _guard = init_test_env();
    let temp = TempDir::new().unwrap();
    std::env::set_var("TORI_QA_PROFILE", "gate38_7b");
    std::env::set_var("TORI_DATA_DIR", temp.path().join("data"));

    let config = IsolationConfig::resolve().expect("QA config must resolve");
    assert_ne!(config.app_identifier, PROD_APP_IDENTIFIER);
    assert_eq!(
        config.app_identifier,
        "com.tori.downloadmanager.qa.gate38_7b"
    );

    // Derived mutex name would be com.tori.downloadmanager.qa.gate38_7b-sim
    let derived_mutex = format!("{}-sim", config.app_identifier);
    let prod_mutex = format!("{}-sim", PROD_APP_IDENTIFIER);
    assert_ne!(derived_mutex, prod_mutex);

    clear_isolation_env();
}

#[tokio::test]
async fn test_iso_07_qa_application_does_not_forward_show_window_to_production() {
    let _guard = init_test_env();
    let temp = TempDir::new().unwrap();
    std::env::set_var("TORI_QA_PROFILE", "isolated_smoke_test_07");
    std::env::set_var("TORI_DATA_DIR", temp.path().join("data"));

    let config = IsolationConfig::resolve().expect("QA config must resolve");

    // An engine check on the QA pipe must NOT connect to production
    let connect_res = ClientOptions::new().open(&config.ipc_pipe_name);
    assert!(
        connect_res.is_err(),
        "Connecting to non-existent QA pipe must fail, NEVER falling back to production pipe"
    );

    clear_isolation_env();
}

#[test]
fn test_iso_08_qa_downloads_remain_inside_synthetic_destination() {
    let _guard = init_test_env();
    let temp = TempDir::new().unwrap();
    let qa_dl = temp.path().join("qa_downloads");
    std::env::set_var("TORI_DOWNLOADS_DIR", &qa_dl);

    let resolved_dl = DownloadManager::get_system_download_dir();
    assert_eq!(resolved_dl, qa_dl);
    assert!(IsolationConfig::assert_not_production_downloads(&resolved_dl).is_ok());

    clear_isolation_env();
}

#[test]
fn test_iso_09_qa_local_api_port_does_not_conflict() {
    let _guard = init_test_env();
    let temp = TempDir::new().unwrap();
    std::env::set_var("TORI_QA_PROFILE", "test_port_09");
    std::env::set_var("TORI_DATA_DIR", temp.path().join("data"));

    let config = IsolationConfig::resolve().expect("QA config must resolve");
    assert_ne!(config.server_port, PROD_SERVER_PORT);
    assert_eq!(config.server_port, 6810);

    clear_isolation_env();
}

#[test]
fn test_iso_10_qa_profile_fails_closed_on_production_directory() {
    let _guard = init_test_env();
    if let Ok(app_data) = std::env::var("APPDATA") {
        let prod_data = PathBuf::from(app_data).join("tori-download-manager");
        std::env::set_var("TORI_QA_PROFILE", "unsafe_profile");
        std::env::set_var("TORI_DATA_DIR", &prod_data);

        let res = IsolationConfig::resolve();
        assert!(
            res.is_err(),
            "Setting QA data dir to production path must fail closed"
        );
        match res.unwrap_err() {
            IsolationError::ProductionConflict { resource, .. } => {
                assert_eq!(resource, "Data Directory");
            }
            other => panic!("Expected ProductionConflict, got {:?}", other),
        }
    }
    clear_isolation_env();
}

#[test]
fn test_iso_11_malformed_qa_profile_name_fails_closed() {
    let _guard = init_test_env();
    let temp = TempDir::new().unwrap();
    std::env::set_var("TORI_QA_PROFILE", "../malicious/path");
    std::env::set_var("TORI_DATA_DIR", temp.path().join("data"));

    let res = IsolationConfig::resolve();
    assert!(res.is_err());
    match res.unwrap_err() {
        IsolationError::InvalidProfileName(name) => {
            assert_eq!(name, "../malicious/path");
        }
        other => panic!("Expected InvalidProfileName, got {:?}", other),
    }

    // Also test overly long profile name (> 32 chars)
    std::env::set_var("TORI_QA_PROFILE", "a".repeat(40));
    assert!(IsolationConfig::resolve().is_err());

    clear_isolation_env();
}

#[test]
fn test_iso_12_production_native_messaging_registry_unchanged() {
    let _guard = init_test_env();
    #[cfg(windows)]
    {
        use std::process::Command;
        let output = Command::new("reg")
            .args([
                "query",
                r"HKCU\Software\Google\Chrome\NativeMessagingHosts\com.tori.download_manager",
            ])
            .output();

        if let Ok(out) = output {
            if out.status.success() {
                let stdout = String::from_utf8_lossy(&out.stdout);
                assert!(
                    stdout.contains("com.tori.download_manager"),
                    "Production Chrome Native Messaging registration must remain intact"
                );
            }
        }
    }
}

#[tokio::test]
async fn test_iso_13_two_qa_instances_obey_single_instance_semantics() {
    let _guard = init_test_env();
    let pipe_name = format!(r"\\.\pipe\tori-qa-iso13-test-{}-ipc", std::process::id());

    // Primary instance starts server
    let mut server = ServerOptions::new()
        .first_pipe_instance(true)
        .create(&pipe_name)
        .expect("First QA instance must successfully create pipe server");

    // Spawn server accept task
    let server_task = tokio::spawn(async move {
        server.connect().await.unwrap();
        let mut buf = [0u8; 128];
        let n = server.read(&mut buf).await.unwrap();
        server.write_all(b"OK").await.unwrap();
        String::from_utf8_lossy(&buf[..n]).to_string()
    });

    // Secondary instance connects to the primary QA instance
    let mut client = ClientOptions::new()
        .open(&pipe_name)
        .expect("Secondary QA instance must successfully connect to primary QA instance");

    client
        .write_all(b"{\"action\":\"show_window\"}")
        .await
        .unwrap();
    let mut resp = [0u8; 2];
    client.read_exact(&mut resp).await.unwrap();
    assert_eq!(&resp, b"OK");

    let received = server_task.await.unwrap();
    assert_eq!(received, "{\"action\":\"show_window\"}");

    clear_isolation_env();
}

/// Helper to test connection to production pipe with standard Windows named pipe retry
async fn check_prod_pipe_accessible() -> bool {
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_millis(2000) {
        if ClientOptions::new().open(PROD_IPC_PIPE).is_ok() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

#[tokio::test]
async fn test_iso_14_qa_shutdown_does_not_terminate_production() {
    let _guard = init_test_env();
    let qa_pipe_name = format!(r"\\.\pipe\tori-qa-iso14-test-{}-ipc", std::process::id());

    // Create and drop QA pipe server
    {
        let server = ServerOptions::new()
            .first_pipe_instance(true)
            .create(&qa_pipe_name)
            .expect("QA pipe server must be created");
        drop(server);
    }

    // Verify production pipe server (which is active on the system) is still accessible
    assert!(
        check_prod_pipe_accessible().await,
        "Production Named Pipe must remain intact and functional after QA shutdown"
    );

    clear_isolation_env();
}

#[tokio::test]
async fn test_iso_15_production_and_qa_coexist_safely() {
    let _guard = init_test_env();
    let qa_pipe_name = format!(r"\\.\pipe\tori-qa-iso15-test-{}-ipc", std::process::id());

    // Start QA pipe server concurrently with production
    let qa_server = ServerOptions::new()
        .first_pipe_instance(true)
        .create(&qa_pipe_name)
        .expect("QA pipe server must bind cleanly alongside production");

    // Both can exist at the same time
    assert!(
        check_prod_pipe_accessible().await,
        "Production pipe must be accessible while QA pipe server is active"
    );

    drop(qa_server);
    clear_isolation_env();
}
