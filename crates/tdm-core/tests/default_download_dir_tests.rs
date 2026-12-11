//! Regression Suite: Clean-Install Default Download Directory Resolution,
//! Legacy Placeholder Filtering, Isolated QA Overrides, and Real Transfer Execution.
//!
//! Strictly uses disposable `TempDir` directories, local loopback HTTP, and mutex-guarded
//! environment overrides; never inspects or mutates production TORI data.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use sha2::{Digest, Sha256};
use tempfile::TempDir;

use tdm_core::v2::isolation::IsolationConfig;
use tdm_core::{Database, DownloadManager, EventBus, JobState};

static ENV_MUTEX: Mutex<()> = Mutex::new(());

struct EnvRestoreGuard {
    _lock: MutexGuard<'static, ()>,
    saved: BTreeMap<&'static str, Option<OsString>>,
}

impl EnvRestoreGuard {
    fn clean(keys: &[&'static str]) -> Self {
        let lock = ENV_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        let mut saved = BTreeMap::new();
        for &k in keys {
            saved.insert(k, std::env::var_os(k));
            std::env::remove_var(k);
        }
        Self { _lock: lock, saved }
    }
}

impl Drop for EnvRestoreGuard {
    fn drop(&mut self) {
        for (k, v) in &self.saved {
            match v {
                Some(val) => std::env::set_var(k, val),
                None => std::env::remove_var(k),
            }
        }
    }
}

const ENV_KEYS: &[&str] = &[
    "TORI_DOWNLOADS_DIR",
    "USERPROFILE",
    "HOME",
    "TORI_QA_PROFILE",
    "TORI_DATA_DIR",
];

fn serve_once_loopback(payload: Vec<u8>) -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("http://{}/sample.bin", addr);

    let handle = std::thread::spawn(move || {
        for _ in 0..4 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut buf = [0u8; 2048];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let is_head = req.starts_with("HEAD ");
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nAccept-Ranges: none\r\nConnection: close\r\n\r\n",
                payload.len()
            );
            let _ = stream.write_all(header.as_bytes());
            if !is_head {
                let _ = stream.write_all(&payload);
            }
            let _ = stream.flush();
        }
    });

    (url, handle)
}

#[test]
fn default_dir_01_resolves_non_user_profile_downloads() {
    let _guard = EnvRestoreGuard::clean(ENV_KEYS);
    let temp = TempDir::new().unwrap();
    let alice_profile = temp.path().join("Users").join("Alice");
    std::fs::create_dir_all(&alice_profile).unwrap();

    std::env::set_var("USERPROFILE", &alice_profile);

    let resolved = DownloadManager::try_get_system_download_dir()
        .expect("Non-User USERPROFILE must resolve cleanly");
    assert_eq!(resolved, alice_profile.join("Downloads"));
}

#[test]
fn default_dir_02_isolated_qa_override_takes_precedence_and_protects_production() {
    let _guard = EnvRestoreGuard::clean(ENV_KEYS);
    let temp = TempDir::new().unwrap();
    let user_profile = temp.path().join("Users").join("ProdPerson");
    let prod_dl = user_profile.join("Downloads");
    let qa_data = temp.path().join("qa").join("appdata");
    let qa_dl = temp.path().join("qa").join("downloads");
    std::fs::create_dir_all(&prod_dl).unwrap();
    std::fs::create_dir_all(&qa_data).unwrap();
    std::fs::create_dir_all(&qa_dl).unwrap();

    std::env::set_var("USERPROFILE", &user_profile);
    std::env::set_var("TORI_QA_PROFILE", "defdir_iso");
    std::env::set_var("TORI_DATA_DIR", &qa_data);
    std::env::set_var("TORI_DOWNLOADS_DIR", &qa_dl);

    let resolved = DownloadManager::try_get_system_download_dir()
        .expect("TORI_DOWNLOADS_DIR override must resolve");
    assert_eq!(resolved, qa_dl);
    assert!(IsolationConfig::assert_not_production_downloads(&resolved).is_ok());

    // Isolated QA must reject pointing TORI_DOWNLOADS_DIR at production Downloads
    std::env::set_var("TORI_DOWNLOADS_DIR", &prod_dl);
    assert!(DownloadManager::try_get_system_download_dir().is_err());
}

#[test]
fn default_dir_03_handles_legacy_placeholder_and_preserves_valid_user_path() {
    let _guard = EnvRestoreGuard::clean(ENV_KEYS);
    let temp = TempDir::new().unwrap();
    let bob_profile = temp.path().join("Users").join("Bob");
    let bob_dl = bob_profile.join("Downloads");
    std::fs::create_dir_all(&bob_dl).unwrap();
    std::env::set_var("USERPROFILE", &bob_profile);

    let legacy_placeholder = ["C:", "Users", "User", "Downloads"].join("\\");
    assert!(DownloadManager::is_legacy_placeholder_download_dir(
        &legacy_placeholder
    ));

    if !PathBuf::from(&legacy_placeholder).is_dir() {
        assert!(DownloadManager::should_ignore_persisted_download_dir(
            &legacy_placeholder,
            Some(&bob_dl),
            false
        ));
    }

    // Valid custom v1.0.9 path MUST NOT be ignored or overwritten
    let custom_v109 = temp.path().join("CustomV109Archive").join("Downloads");
    assert!(!DownloadManager::should_ignore_persisted_download_dir(
        custom_v109.to_str().unwrap(),
        Some(&bob_dl),
        false
    ));

    // If the actual OS user genuinely resolves to C:\Users\User\Downloads, preserve it
    let genuine_user_sys = PathBuf::from(&legacy_placeholder);
    assert!(!DownloadManager::should_ignore_persisted_download_dir(
        &legacy_placeholder,
        Some(&genuine_user_sys),
        false
    ));
}

#[test]
fn default_dir_04_errors_explicitly_when_unresolvable_or_invalid() {
    let _guard = EnvRestoreGuard::clean(ENV_KEYS);

    // No TORI_DOWNLOADS_DIR, USERPROFILE, or HOME -> explicit Err rather than '.' fallback
    let err = DownloadManager::try_get_system_download_dir()
        .expect_err("Missing env dirs must return an explicit error");
    assert!(err
        .to_string()
        .contains("Could not resolve a default Downloads directory"));

    // Explicit invalid '.' override rejected cleanly
    std::env::set_var("TORI_DOWNLOADS_DIR", ".");
    assert!(DownloadManager::try_get_system_download_dir().is_err());

    // Parent traversal rejected cleanly
    std::env::set_var("TORI_DOWNLOADS_DIR", r"C:\Temp\..\Escape");
    assert!(DownloadManager::try_get_system_download_dir().is_err());
}

#[tokio::test]
async fn default_dir_05_persists_across_restart_and_completes_real_download() {
    let _guard = EnvRestoreGuard::clean(ENV_KEYS);
    let temp = TempDir::new().unwrap();
    let alice_profile = temp.path().join("Users").join("Alice");
    let alice_dl = alice_profile.join("Downloads");
    std::fs::create_dir_all(&alice_profile).unwrap();
    std::env::set_var("USERPROFILE", &alice_profile);

    let db_path = temp.path().join("tdm_storage.sqlite");
    {
        let db = Database::open(&db_path).unwrap();
        let resolved_sys = DownloadManager::try_get_system_download_dir().unwrap();
        assert_eq!(resolved_sys, alice_dl);
        let custom_dir = temp.path().join("AliceCustomFolder");
        db.set_setting(
            "app_settings",
            &serde_json::json!({ "dir": custom_dir.to_string_lossy().to_string(), "con": 8 })
                .to_string(),
        )
        .unwrap();
    }

    // Reopen on restart and verify persisted custom dir + fresh manager fallback behavior
    let db = Database::open(&db_path).unwrap();
    let saved = db.get_setting("app_settings").unwrap().unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&saved).unwrap();
    let custom_dir = PathBuf::from(parsed["dir"].as_str().unwrap());
    assert!(!DownloadManager::should_ignore_persisted_download_dir(
        custom_dir.to_str().unwrap(),
        Some(&alice_dl),
        false
    ));

    // Also verify fresh manager resolving default USERPROFILE\Downloads completes a real HTTP download
    let mgr = DownloadManager::new(db, EventBus::default()).unwrap();
    mgr.set_use_category_by_default(false);
    let payload: Vec<u8> = (0..65536).map(|i| (i % 251) as u8).collect();
    let expected_hash = hex::encode(Sha256::digest(&payload));
    let (url, _srv) = serve_once_loopback(payload.clone());

    let resolved_dir = DownloadManager::try_get_system_download_dir().unwrap();
    let job = mgr
        .create_download_v2_direct(
            &url,
            Some(resolved_dir.to_str().unwrap()),
            None,
            tdm_core::Priority::Normal,
            Some(1),
            None,
        )
        .await
        .expect("Direct V2 download using resolved USERPROFILE\\Downloads must succeed");
    assert!(PathBuf::from(&job.target_path).starts_with(&alice_dl));

    mgr.start_download(&job.id).unwrap();

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if let Ok(Some(cur)) = mgr.get_download(&job.id) {
            if cur.state == JobState::Completed {
                let bytes = std::fs::read(&cur.target_path).unwrap();
                assert_eq!(bytes.len(), payload.len());
                assert_eq!(hex::encode(Sha256::digest(&bytes)), expected_hash);
                break;
            }
            if cur.state == JobState::Failed {
                panic!("Download failed unexpectedly: {:?}", cur.error_message);
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "Timed out waiting for completed download"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}
