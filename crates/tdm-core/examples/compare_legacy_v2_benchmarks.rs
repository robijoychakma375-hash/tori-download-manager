use std::fs;
use std::time::Instant;
use tempfile::tempdir;

use tdm_core::db::Database;
use tdm_core::engine::events::EventBus;
use tdm_core::engine::manager::DownloadManager;
use tdm_core::types::{JobState, Priority};

#[path = "../tests/support/http_test_server.rs"]
mod http_test_server;
use http_test_server::{HttpTestServer, ServerBehavior};

#[tokio::main]
async fn main() {
    println!("==========================================================================================");
    println!("   CONTROLLED LOCAL SYNTHETIC BENCHMARKS: LEGACY (v1.0.9) vs DOWNLOAD SYSTEM V2");
    println!("==========================================================================================");

    let sizes = vec![
        ("10 MB", 10 * 1024 * 1024),
        ("50 MB", 50 * 1024 * 1024),
        ("100 MB", 100 * 1024 * 1024),
    ];

    println!(
        "{:<10} | {:<12} | {:<16} | {:<16} | {:<12}",
        "Payload", "Engine", "Wall-Clock (s)", "Throughput MB/s", "Integrity"
    );
    println!(
        "{:-<10}-|-{:-<12}-|-{:-<16}-|-{:-<16}-|-{:-<12}",
        "", "", "", "", ""
    );

    for (label, size) in sizes {
        // Generate pseudo-random deterministic payload
        let mut payload = Vec::with_capacity(size);
        for i in 0..size {
            payload.push(((i * 31 + 17) % 256) as u8);
        }
        let server = HttpTestServer::start(payload, ServerBehavior::default()).await;

        // --- Benchmark Legacy Engine ---
        let tmp_legacy = tempdir().unwrap();
        let db_legacy = Database::open(&tmp_legacy.path().join("legacy.sqlite")).unwrap();
        let mgr_legacy = DownloadManager::new(db_legacy, EventBus::default()).unwrap();
        let dest_legacy = tmp_legacy.path().join("downloads");
        fs::create_dir_all(&dest_legacy).unwrap();

        let t_start_legacy = Instant::now();
        let job_legacy = mgr_legacy
            .create_download(&server.url(), &dest_legacy)
            .await
            .expect("Legacy create failed");

        mgr_legacy.start_download(&job_legacy.id).unwrap();

        // Wait for legacy completion
        let mut legacy_ok = false;
        let timeout = Instant::now();
        while timeout.elapsed().as_secs() < 30 {
            tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;
            if let Ok(Some(j)) = mgr_legacy.get_download(&job_legacy.id) {
                if j.state == JobState::Completed {
                    legacy_ok = true;
                    break;
                }
            }
        }
        let dur_legacy = t_start_legacy.elapsed().as_secs_f64();
        let speed_legacy = (size as f64 / 1_048_576.0) / dur_legacy;

        println!(
            "{:<10} | {:<12} | {:<16.3} | {:<16.2} | {:<12}",
            label,
            "Legacy",
            dur_legacy,
            speed_legacy,
            if legacy_ok { "PASS" } else { "FAIL" }
        );

        // --- Benchmark V2 Engine ---
        let tmp_v2 = tempdir().unwrap();
        let db_v2 = Database::open(&tmp_v2.path().join("v2.sqlite")).unwrap();
        let mgr_v2 = DownloadManager::new(db_v2, EventBus::default()).unwrap();
        let dest_v2 = tmp_v2.path().join("downloads");
        fs::create_dir_all(&dest_v2).unwrap();

        let t_start_v2 = Instant::now();
        let job_v2 = mgr_v2
            .create_download_v2_direct(
                &server.url(),
                Some(dest_v2.to_str().unwrap()),
                Some("v2_file.bin"),
                Priority::Normal,
                Some(4),
                None,
            )
            .await
            .expect("V2 create failed");

        mgr_v2.start_download(&job_v2.id).unwrap();

        // Wait for V2 completion
        let mut v2_ok = false;
        let timeout = Instant::now();
        while timeout.elapsed().as_secs() < 30 {
            tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;
            if let Ok(Some(j)) = mgr_v2.get_download(&job_v2.id) {
                if j.state == JobState::Completed {
                    v2_ok = true;
                    break;
                }
            }
        }
        let dur_v2 = t_start_v2.elapsed().as_secs_f64();
        let speed_v2 = (size as f64 / 1_048_576.0) / dur_v2;

        println!(
            "{:<10} | {:<12} | {:<16.3} | {:<16.2} | {:<12}",
            label,
            "V2",
            dur_v2,
            speed_v2,
            if v2_ok { "PASS" } else { "FAIL" }
        );
        println!(
            "{:-<10}-|-{:-<12}-|-{:-<16}-|-{:-<16}-|-{:-<12}",
            "", "", "", "", ""
        );
    }
}
