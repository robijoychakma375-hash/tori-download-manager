//! Gate 38.1 — Security Foundation Test Suite (SEC-01 .. SEC-12).
//!
//! Verifies URL/SSRF policy, `TORI_ALLOW_LOOPBACK` restriction to canonical `127.0.0.1`/`::1`,
//! cloud metadata blocking (`169.254.169.254`), redirect revalidation, DNS-rebinding defense,
//! redirect hop limits, Windows path/reserved-name/reparse-point safety, and secret redaction.

use std::net::IpAddr;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Mutex;
use url::Url;

use tdm_core::resolver::validate_safe_media_url;
use tdm_core::v2::{
    build_secure_http_client, is_canonical_loopback_ip, is_restricted_ip_v2, redact_sensitive_text,
    redact_url_for_log, validate_confined_output_path, validate_http_url_strict,
    validate_redirect_target, validate_safe_destination_root, validate_safe_output_filename,
    validate_supported_scheme, validate_url_with_policy, FailureCategory, FailureInfo,
    PinnedSsrfDnsResolver, TaskStage, UrlSecurityPolicy, DEFAULT_MAX_REDIRECT_HOPS,
};

static ENV_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

#[test]
fn sec_01_public_https_url_and_syntax() {
    let parsed = validate_http_url_strict("https://cdn.example.com/media/video.mp4?id=123")
        .expect("public https URL valid");
    assert_eq!(parsed.scheme(), "https");
    assert!(!is_restricted_ip_v2(&"8.8.8.8".parse().unwrap()));
    assert!(!is_restricted_ip_v2(&"1.1.1.1".parse().unwrap()));
    assert!(!is_restricted_ip_v2(&"142.250.190.46".parse().unwrap()));
    assert!(UrlSecurityPolicy::Production.is_ip_allowed(&"93.184.216.34".parse().unwrap()));
}

#[tokio::test]
async fn sec_02_loopback_denied_by_default() {
    for target in [
        "http://127.0.0.1:8080/secret",
        "http://127.0.0.2/secret",
        "http://[::1]:6800/api/v1/status",
        "http://localhost:6800/api/v1/status",
        "http://api.localhost/internal",
    ] {
        assert!(
            validate_url_with_policy(target, UrlSecurityPolicy::Production)
                .await
                .is_err(),
            "Production policy MUST reject loopback URL {}",
            target
        );
    }
}

#[tokio::test]
async fn sec_03_explicit_isolated_localhost_test_permission() {
    let _guard = ENV_LOCK.get_or_init(|| Mutex::new(())).lock().await;
    let prev = std::env::var("TORI_ALLOW_LOOPBACK").ok();
    std::env::set_var("TORI_ALLOW_LOOPBACK", "1");

    // Canonical IPv4 and IPv6 loopback are allowed under explicit isolated test override
    assert!(
        validate_safe_media_url("http://127.0.0.1:18080/fixture.mp4")
            .await
            .is_ok()
    );
    assert!(validate_safe_media_url("http://[::1]:18080/fixture.mp4")
        .await
        .is_ok());
    assert!(is_canonical_loopback_ip(&"127.0.0.1".parse().unwrap()));
    assert!(is_canonical_loopback_ip(&"::1".parse().unwrap()));

    // Non-canonical loopback (127.0.0.2), unspecified (0.0.0.0), and RFC 1918 MUST STILL BE BLOCKED!
    for forbidden in [
        "http://127.0.0.2:8080/nope",
        "http://0.0.0.0:8080/nope",
        "http://10.0.0.1/internal",
        "http://172.16.0.1/internal",
        "http://192.168.1.1/router",
        "http://[fe80::1]/linklocal",
        "http://[fc00::1]/ula",
    ] {
        assert!(
            validate_safe_media_url(forbidden).await.is_err(),
            "TORI_ALLOW_LOOPBACK=1 must NEVER permit {}",
            forbidden
        );
    }

    match prev {
        Some(v) => std::env::set_var("TORI_ALLOW_LOOPBACK", v),
        None => std::env::remove_var("TORI_ALLOW_LOOPBACK"),
    }
}

#[tokio::test]
async fn sec_04_link_local_metadata_address_rejected() {
    // Cloud metadata endpoints MUST be rejected under BOTH Production and IsolatedLoopbackTest!
    let metadata_targets = [
        "http://169.254.169.254/latest/meta-data/",
        "http://169.254.0.1/link-local",
        "http://[fd00:ec2::254]/latest/meta-data/",
        "http://[::ffff:169.254.169.254]/latest/meta-data/",
        "http://metadata.google.internal/computeMetadata/v1/",
    ];
    for policy in [
        UrlSecurityPolicy::Production,
        UrlSecurityPolicy::IsolatedLoopbackTest,
    ] {
        for url in metadata_targets {
            assert!(
                validate_url_with_policy(url, policy).await.is_err(),
                "Policy {:?} MUST block cloud metadata URL {}",
                policy,
                url
            );
        }
    }
}

#[tokio::test]
async fn sec_05_private_network_redirect_rejected() {
    // Direct redirect-target validation
    for bad_target in [
        "http://10.0.0.5/admin",
        "http://192.168.1.10/secret",
        "http://169.254.169.254/latest/meta-data/",
        "http://127.0.0.1:6800/api/v1/downloads",
        "http://[::1]:6800/api/v1/downloads",
        "file:///C:/Windows/win.ini",
    ] {
        let u = Url::parse(bad_target).unwrap();
        assert!(
            validate_redirect_target(
                &u,
                0,
                DEFAULT_MAX_REDIRECT_HOPS,
                UrlSecurityPolicy::Production
            )
            .is_err(),
            "Redirect target {} MUST be rejected under Production policy",
            bad_target
        );
    }

    // Live local HTTP redirect to 169.254.169.254 blocked even under IsolatedLoopbackTest!
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let srv = tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf).await;
            let resp = "HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest/meta-data/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
    });

    let client = build_secure_http_client(UrlSecurityPolicy::IsolatedLoopbackTest).unwrap();
    let res = client
        .get(format!("http://127.0.0.1:{}/redirect-to-metadata", port))
        .send()
        .await;
    assert!(
        res.is_err(),
        "302 redirect to 169.254.169.254 MUST fail closed even in isolated loopback mode"
    );
    let _ = srv.await;
}

#[tokio::test]
async fn sec_06_dns_rebinding_defense() {
    // Simulate a DNS-rebinding attack where the first resolution returns a public IP (93.184.216.34)
    // and the second (connect-time) resolution flips to AWS metadata / private / loopback IP.
    let call_count = Arc::new(AtomicUsize::new(0));
    let counter = call_count.clone();

    let resolver = PinnedSsrfDnsResolver::with_custom_lookup(
        UrlSecurityPolicy::Production,
        Arc::new(move |_host: &str| {
            let n = counter.fetch_add(1, Ordering::SeqCst);
            match n {
                0 => Ok(vec!["93.184.216.34".parse::<IpAddr>().unwrap()]),
                1 => Ok(vec!["169.254.169.254".parse::<IpAddr>().unwrap()]),
                2 => Ok(vec!["127.0.0.1".parse::<IpAddr>().unwrap()]),
                _ => Ok(vec!["10.0.0.9".parse::<IpAddr>().unwrap()]),
            }
        }),
    );

    // Call 1 (public IP) succeeds and pins 93.184.216.34
    let first = resolver
        .resolve_and_validate("rebind.example.com")
        .await
        .unwrap();
    assert_eq!(first, vec!["93.184.216.34".parse::<IpAddr>().unwrap()]);

    // Calls 2, 3, 4 (rebound to metadata, loopback, RFC 1918) MUST all fail closed!
    assert!(resolver
        .resolve_and_validate("rebind.example.com")
        .await
        .is_err());
    assert!(resolver
        .resolve_and_validate("rebind.example.com")
        .await
        .is_err());
    assert!(resolver
        .resolve_and_validate("rebind.example.com")
        .await
        .is_err());
}

#[tokio::test]
async fn sec_07_redirect_hop_limit() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let srv = tokio::spawn(async move {
        for _ in 0..16 {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let resp = if let Some(rest) = path.strip_prefix("/hop/") {
                    let rem: usize = rest.parse().unwrap_or(0);
                    if rem > 0 {
                        format!(
                            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{}/hop/{}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            port,
                            rem - 1
                        )
                    } else {
                        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
                            .to_string()
                    }
                } else {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                };
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });

    let client = build_secure_http_client(UrlSecurityPolicy::IsolatedLoopbackTest).unwrap();

    // 4 hops <= max 5 -> succeeds
    let ok_resp = client
        .get(format!("http://127.0.0.1:{}/hop/4", port))
        .send()
        .await
        .expect("4-hop redirect should succeed");
    assert_eq!(ok_resp.status().as_u16(), 200);

    // 6 hops > max 5 -> fails closed
    let too_many = client
        .get(format!("http://127.0.0.1:{}/hop/6", port))
        .send()
        .await;
    assert!(too_many.is_err(), "6-hop redirect must exceed max 5 hops");
    srv.abort();
}

#[test]
fn sec_08_unsupported_scheme_rejection() {
    for bad in [
        "file:///C:/Windows/win.ini",
        "javascript:alert(1)",
        "data:text/html,<h1>x</h1>",
        "blob:https://example.com/123",
        "ftp://example.com/file.bin",
        "gopher://127.0.0.1:70/",
        "--exec=calc.exe",
        "https://example.com/a b",
    ] {
        assert!(
            validate_supported_scheme(bad).is_err(),
            "Scheme/input '{}' MUST be rejected",
            bad
        );
    }
    assert!(validate_supported_scheme("https://example.com/v.mp4").is_ok());
    assert!(validate_supported_scheme(
        "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567"
    )
    .is_ok());
    assert!(validate_supported_scheme("rtsp://stream.example.com/live").is_ok());
}

#[test]
fn sec_09_path_traversal_and_unc_rejection() {
    let dir = tempdir().unwrap();

    for bad_root in [
        r"\\attacker\share\dir",
        "//attacker/share/dir",
        r"\\.\PhysicalDrive0",
        r"\\?\C:\Windows",
        r"C:\Downloads\..\Windows",
        "C:\\Downloads\0evil",
        r"C:\Downloads\video.mp4:ads.exe",
    ] {
        assert!(
            validate_safe_destination_root(Path::new(bad_root)).is_err(),
            "Destination root '{}' MUST be rejected",
            bad_root
        );
    }

    for bad_rel in [
        "../outside.mp4",
        r"..\..\Windows\System32\evil.dll",
        r"C:\Windows\evil.exe",
        "/etc/passwd",
        "sub/video.mp4:stream",
        "evil\u{202E}gpj.exe",
    ] {
        assert!(
            validate_confined_output_path(dir.path(), bad_rel).is_err(),
            "Confined output '{}' MUST be rejected",
            bad_rel
        );
    }

    assert!(validate_confined_output_path(dir.path(), "valid_video.mp4").is_ok());
}

#[test]
fn sec_10_windows_reserved_names_and_trailing_chars() {
    for reserved in [
        "CON",
        "con.mp4",
        "PRN.txt",
        "AUX",
        "NUL.mkv",
        "COM1.bin",
        "LPT9.zip",
        "trailing_dot.",
        "trailing_space ",
        " leading_space.mp4",
        "bad*char.mp4",
        "bad?char.mp4",
    ] {
        assert!(
            validate_safe_output_filename(reserved).is_err(),
            "Reserved/invalid Windows filename '{}' MUST be rejected",
            reserved
        );
    }
    assert!(validate_safe_output_filename("normal_video_1080p.mp4").is_ok());
}

#[cfg(windows)]
#[test]
fn sec_11_reparse_point_escape_handling() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("downloads_root");
    let outside = dir.path().join("outside_secret");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    // Create a real Windows NTFS directory junction (requires zero admin privileges)
    let junction = root.join("escape_link");
    let status = std::process::Command::new("cmd")
        .args([
            "/C",
            "mklink",
            "/J",
            &junction.to_string_lossy(),
            &outside.to_string_lossy(),
        ])
        .status()
        .expect("run mklink /J");
    assert!(status.success(), "mklink /J must succeed inside TempDir");

    // Both direct root check and confined output check MUST reject NTFS junctions / reparse points!
    assert!(
        validate_safe_destination_root(&junction).is_err(),
        "NTFS junction destination root MUST be rejected"
    );
    assert!(
        validate_confined_output_path(&root, r"escape_link\pwn.mp4").is_err(),
        "Confined path traversing NTFS junction MUST be rejected"
    );

    // Clean up junction cleanly before TempDir drops
    let _ = std::fs::remove_dir(&junction);
}

#[test]
fn sec_12_no_secret_leakage() {
    let raw_url = "https://alice:topsecret@cdn.example.com/media.mp4?id=42&token=abc999&sig=deadbeef&X-Amz-Signature=112233";
    let redacted = redact_url_for_log(raw_url);
    assert!(!redacted.contains("topsecret"));
    assert!(!redacted.contains("abc999"));
    assert!(!redacted.contains("deadbeef"));
    assert!(!redacted.contains("112233"));
    assert!(redacted.contains("id=42"));

    let raw_log = format!(
        "Auth failed: Bearer eyJhbGciOiJIUzI1NiJ9 X-Tori-Token: tori_abcdef0123456789 Cookie: sid=secretval url={}",
        raw_url
    );
    let clean = redact_sensitive_text(&raw_log);
    assert!(!clean.contains("eyJhbGciOiJIUzI1NiJ9"));
    assert!(!clean.contains("abcdef0123456789"));
    assert!(!clean.contains("secretval"));
    assert!(!clean.contains("topsecret"));
    assert!(!clean.contains("abc999"));

    // FailureInfo automatically sanitizes user_message and sanitized_context
    let fi = FailureInfo::new(
        FailureCategory::AuthenticationRequired,
        "Rejected token tori_deadbeef12345 on https://user:pass@cdn.example.com/v.mp4?token=xyz",
        Some(TaskStage::Resolving),
    )
    .with_context("Authorization: Bearer super_secret_jwt_token");
    assert!(!fi.user_message.contains("deadbeef12345"));
    assert!(!fi.user_message.contains("pass"));
    assert!(!fi.user_message.contains("xyz"));
    assert!(!fi
        .sanitized_context
        .as_deref()
        .unwrap()
        .contains("super_secret_jwt_token"));
}
