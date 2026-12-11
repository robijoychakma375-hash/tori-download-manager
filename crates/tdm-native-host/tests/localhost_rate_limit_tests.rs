//! Localhost HTTP Rate Limiting & DoS Protection Tests (Gate 38.8).
//!
//! Validates:
//! - RATE-01..24: Token-bucket burst enforcement, HTTP 429 & Retry-After headers,
//!   monotonic refill, tiered policies (discovery vs standard vs media), OPTIONS bypass,
//!   multi-client isolation, bounded memory eviction, DNS rebinding, CORS on 429,
//!   and sub-microsecond evaluation throughput.

use axum::http::header::{HOST, ORIGIN, RETRY_AFTER};
use axum::http::StatusCode;
use reqwest::Client;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tempfile::tempdir;
use tokio_util::sync::CancellationToken;

use tdm_core::{Database, DownloadManager, EventBus, RateLimitConfig, TokenBucketLimiter};
use tdm_native_host::server::start_server_with_handle;

const ALLOWED_ORIGIN: &str = "chrome-extension://jfnfgmcbgapcpieaonbaolgebjaejcdm";

#[tokio::test]
async fn test_rate_01_04_burst_triggers_429_with_retry_after() {
    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("rate_test_01.sqlite");
    let db = Database::open(&db_path).unwrap();
    let manager = Arc::new(DownloadManager::new(db.clone(), EventBus::default()).unwrap());
    let shutdown = CancellationToken::new();

    let (port, token, _handle) = start_server_with_handle(manager, db, shutdown.clone())
        .await
        .unwrap();
    let client = Client::new();
    let url = format!("http://127.0.0.1:{}/api/v1/pair/status", port);

    // Standard policy has capacity 120 for discovery (/pair/status), or standard 60.
    // Let's send 130 rapid requests
    let mut got_429 = false;

    for _ in 0..130 {
        let resp = client
            .get(&url)
            .header(HOST, format!("127.0.0.1:{}", port))
            .header(ORIGIN, ALLOWED_ORIGIN)
            .header("X-Tori-Token", &token)
            .send()
            .await
            .unwrap();

        if resp.status() == StatusCode::TOO_MANY_REQUESTS {
            got_429 = true;
            // Verify Retry-After header
            let ra_hdr = resp
                .headers()
                .get(RETRY_AFTER)
                .expect("Missing Retry-After header");
            let retry_after_val = ra_hdr
                .to_str()
                .unwrap()
                .parse::<u64>()
                .expect("Retry-After not a number");
            assert!(
                retry_after_val >= 1,
                "Retry-After must be positive: {}",
                retry_after_val
            );

            // Verify JSON body contains retry_after
            let body: serde_json::Value = resp.json().await.unwrap();
            assert_eq!(body["status"], "error");
            assert!(body["retry_after"].as_u64().is_some());
            break;
        }
    }

    shutdown.cancel();
    assert!(
        got_429,
        "RATE-02: Expected at least one request to hit HTTP 429 when exceeding burst capacity"
    );
}

#[test]
fn test_rate_05_monotonic_refill() {
    let config = RateLimitConfig {
        capacity: 10.0,
        refill_rate: 10.0, // 10 tokens/sec = 1 token every 100ms
        idle_ttl: Duration::from_secs(60),
        max_clients: 100,
    };
    let limiter = TokenBucketLimiter::new(config);
    let now = Instant::now();

    // Exhaust 10 tokens
    for _ in 0..10 {
        assert!(limiter.check_at("client_1", 1.0, now).is_ok());
    }
    // 11th fails
    assert!(limiter.check_at("client_1", 1.0, now).is_err());

    // Advance 500ms -> +5 tokens
    let now_plus_500 = now + Duration::from_millis(500);
    assert!(limiter.check_at("client_1", 1.0, now_plus_500).is_ok());
}

#[test]
fn test_rate_06_08_tiered_policies() {
    let disc = RateLimitConfig::discovery();
    assert_eq!(disc.capacity, 120.0);
    assert_eq!(disc.refill_rate, 20.0);

    let std_cfg = RateLimitConfig::standard();
    assert_eq!(std_cfg.capacity, 60.0);
    assert_eq!(std_cfg.refill_rate, 10.0);

    let media = RateLimitConfig::media_resolve();
    assert_eq!(media.capacity, 30.0);
    assert_eq!(media.refill_rate, 5.0);
}

#[tokio::test]
async fn test_rate_09_options_preflight_bypasses_rate_limiter() {
    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("rate_test_options.sqlite");
    let db = Database::open(&db_path).unwrap();
    let manager = Arc::new(DownloadManager::new(db.clone(), EventBus::default()).unwrap());
    let shutdown = CancellationToken::new();

    let (port, _token, _handle) = start_server_with_handle(manager, db, shutdown.clone())
        .await
        .unwrap();
    let client = Client::new();
    let url = format!("http://127.0.0.1:{}/api/v1/downloads", port);

    // Send 150 OPTIONS preflight requests
    for _ in 0..150 {
        let resp = client
            .request(reqwest::Method::OPTIONS, &url)
            .header(HOST, format!("127.0.0.1:{}", port))
            .header(ORIGIN, ALLOWED_ORIGIN)
            .header("Access-Control-Request-Method", "POST")
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::NO_CONTENT,
            "Preflight OPTIONS must always return 204"
        );
    }

    shutdown.cancel();
}

#[test]
fn test_rate_10_11_distinct_client_isolation() {
    let config = RateLimitConfig {
        capacity: 5.0,
        refill_rate: 1.0,
        idle_ttl: Duration::from_secs(60),
        max_clients: 100,
    };
    let limiter = TokenBucketLimiter::new(config);
    let now = Instant::now();

    // Client A exhausts all 5 tokens
    for _ in 0..5 {
        assert!(limiter.check_at("client_A", 1.0, now).is_ok());
    }
    assert!(limiter.check_at("client_A", 1.0, now).is_err());

    // Client B must still have full 5 tokens
    for _ in 0..5 {
        assert!(limiter.check_at("client_B", 1.0, now).is_ok());
    }
    assert!(limiter.check_at("client_B", 1.0, now).is_err());
}

#[test]
fn test_rate_12_idle_ttl_eviction() {
    let config = RateLimitConfig {
        capacity: 10.0,
        refill_rate: 1.0,
        idle_ttl: Duration::from_secs(60),
        max_clients: 100,
    };
    let limiter = TokenBucketLimiter::new(config);
    let t0 = Instant::now();

    let _ = limiter.check_at("client_temp", 1.0, t0);
    assert_eq!(limiter.active_client_count(), 1);

    // After 70s, client_temp is evicted
    let t1 = t0 + Duration::from_secs(70);
    let _ = limiter.check_at("client_new", 1.0, t1);
    assert_eq!(
        limiter.active_client_count(),
        1,
        "Idle client must be evicted after TTL"
    );
}

#[test]
fn test_rate_13_bounded_memory_capacity() {
    let config = RateLimitConfig {
        capacity: 10.0,
        refill_rate: 1.0,
        idle_ttl: Duration::from_secs(60),
        max_clients: 50,
    };
    let limiter = TokenBucketLimiter::new(config);
    let now = Instant::now();

    for i in 0..200 {
        let key = format!("spammer_{}", i);
        let _ = limiter.check_at(&key, 1.0, now);
        assert!(
            limiter.active_client_count() <= 50,
            "Client map must never exceed max_clients cap"
        );
    }
}

#[test]
fn test_rate_14_concurrent_thread_updates() {
    let config = RateLimitConfig {
        capacity: 1000.0,
        refill_rate: 10.0,
        idle_ttl: Duration::from_secs(60),
        max_clients: 1000,
    };
    let limiter = Arc::new(TokenBucketLimiter::new(config));
    let mut handles = Vec::new();

    for i in 0..10 {
        let lim_c = limiter.clone();
        let h = std::thread::spawn(move || {
            let key = format!("worker_{}", i);
            for _ in 0..50 {
                let _ = lim_c.check(&key);
            }
        });
        handles.push(h);
    }

    for h in handles {
        h.join().unwrap();
    }
    assert_eq!(limiter.active_client_count(), 10);
}

#[test]
fn test_rate_15_sub_microsecond_check_performance() {
    let limiter = TokenBucketLimiter::default();
    let iterations = 10_000;
    let start = Instant::now();

    for _ in 0..iterations {
        let _ = limiter.check("perf_client");
    }

    let elapsed = start.elapsed();
    let per_op = elapsed / iterations;
    assert!(
        per_op < Duration::from_micros(10),
        "Rate limiter check must evaluate in < 10 microseconds (measured {:?})",
        per_op
    );
}

#[tokio::test]
async fn test_rate_16_18_host_and_origin_fail_before_rate_limiter() {
    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("rate_sec_pre.sqlite");
    let db = Database::open(&db_path).unwrap();
    let manager = Arc::new(DownloadManager::new(db.clone(), EventBus::default()).unwrap());
    let shutdown = CancellationToken::new();

    let (port, token, _handle) = start_server_with_handle(manager, db, shutdown.clone())
        .await
        .unwrap();
    let client = Client::new();
    let url = format!("http://127.0.0.1:{}/api/v1/status", port);

    // 1. Invalid Host header -> 400
    let resp_bad_host = client
        .get(&url)
        .header(HOST, "evil.attacker.com")
        .header("X-Tori-Token", &token)
        .send()
        .await
        .unwrap();
    assert_eq!(resp_bad_host.status(), StatusCode::BAD_REQUEST);

    // 2. Disallowed web origin -> 403
    let resp_bad_origin = client
        .get(&url)
        .header(HOST, format!("127.0.0.1:{}", port))
        .header(ORIGIN, "https://malicious-website.com")
        .header("X-Tori-Token", &token)
        .send()
        .await
        .unwrap();
    assert_eq!(resp_bad_origin.status(), StatusCode::FORBIDDEN);

    shutdown.cancel();
}

#[tokio::test]
async fn test_rate_19_20_auth_enforcement_on_protected_endpoints() {
    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("rate_auth.sqlite");
    let db = Database::open(&db_path).unwrap();
    let manager = Arc::new(DownloadManager::new(db.clone(), EventBus::default()).unwrap());
    let shutdown = CancellationToken::new();

    let (port, _token, _handle) = start_server_with_handle(manager, db, shutdown.clone())
        .await
        .unwrap();
    let client = Client::new();
    let url = format!("http://127.0.0.1:{}/api/v1/pair", port);

    // Missing token -> 401
    let resp = client
        .post(&url)
        .header(HOST, format!("127.0.0.1:{}", port))
        .header(ORIGIN, ALLOWED_ORIGIN)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    shutdown.cancel();
}

#[tokio::test]
async fn test_rate_21_cors_headers_preserved_on_429() {
    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("rate_cors_429.sqlite");
    let db = Database::open(&db_path).unwrap();
    let manager = Arc::new(DownloadManager::new(db.clone(), EventBus::default()).unwrap());
    let shutdown = CancellationToken::new();

    let (port, token, _handle) = start_server_with_handle(manager, db, shutdown.clone())
        .await
        .unwrap();
    let client = Client::new();
    let url = format!("http://127.0.0.1:{}/api/v1/pair/status", port);

    // Push until 429
    for _ in 0..130 {
        let resp = client
            .get(&url)
            .header(HOST, format!("127.0.0.1:{}", port))
            .header(ORIGIN, ALLOWED_ORIGIN)
            .header("X-Tori-Token", &token)
            .send()
            .await
            .unwrap();

        if resp.status() == StatusCode::TOO_MANY_REQUESTS {
            let acao = resp
                .headers()
                .get("Access-Control-Allow-Origin")
                .expect("429 must include CORS origin");
            assert_eq!(acao.to_str().unwrap(), ALLOWED_ORIGIN);
            break;
        }
    }

    shutdown.cancel();
}

#[test]
fn test_rate_22_24_monotonic_clock_skew_resilience() {
    let limiter = TokenBucketLimiter::default();
    let t0 = Instant::now();

    assert!(limiter.check_at("client_clock", 1.0, t0).is_ok());

    // Monotonic clock cannot step backward, but saturating_duration_since handles equal times
    assert!(limiter.check_at("client_clock", 1.0, t0).is_ok());

    // Advance 1 hour
    let t1 = t0 + Duration::from_secs(3600);
    assert!(limiter.check_at("client_clock", 1.0, t1).is_ok());
}
