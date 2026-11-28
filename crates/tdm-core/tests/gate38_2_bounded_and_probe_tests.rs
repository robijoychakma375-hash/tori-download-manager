//! Gate 38.2 — Bounded Streaming Response & SSRF-Safe Direct Probing Test Suite
//! Covers BND-01..BND-09 and PRB-01..PRB-08 using isolated local loopback servers.

use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use flate2::write::GzEncoder;
use flate2::Compression;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use tdm_core::v2::{
    probe_direct_http_bounded, read_bounded_response, read_bounded_response_text, BoundedHttpError,
    ResourceSize, ResponseCategory, ResumeCapability, UrlSecurityPolicy, DIRECT_PROBE_RANGE_BYTES,
};

async fn serve_once_raw(response_bytes: Vec<u8>) -> (u16, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut req_buf = [0u8; 2048];
            let _ = sock.read(&mut req_buf).await;
            let _ = sock.write_all(&response_bytes).await;
            let _ = sock.shutdown().await;
        }
    });
    (port, handle)
}

// ============================================================================
// BND-01 .. BND-09
// ============================================================================

#[tokio::test]
async fn bnd_01_and_bnd_02_exact_limit_and_one_byte_over() {
    let limit = 4096usize;
    let exact_body = vec![b'A'; limit];
    let exact_resp = [
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            exact_body.len()
        )
        .into_bytes(),
        exact_body.clone(),
    ]
    .concat();
    let (p1, h1) = serve_once_raw(exact_resp).await;
    let client = reqwest::Client::new();
    let resp1 = client
        .get(format!("http://127.0.0.1:{}/exact", p1))
        .send()
        .await
        .unwrap();
    let cancel = CancellationToken::new();
    let body = read_bounded_response(
        resp1,
        ResponseCategory::Custom(limit),
        &cancel,
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    h1.await.unwrap();
    assert_eq!(body.bytes.len(), limit);
    assert_eq!(body.peak_buffer_bytes, limit);

    // BND-02: limit + 1 byte MUST be rejected
    let over_body = vec![b'B'; limit + 1];
    let over_resp = [
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            over_body.len()
        )
        .into_bytes(),
        over_body,
    ]
    .concat();
    let (p2, h2) = serve_once_raw(over_resp).await;
    let resp2 = client
        .get(format!("http://127.0.0.1:{}/over", p2))
        .send()
        .await
        .unwrap();
    let err = read_bounded_response(
        resp2,
        ResponseCategory::Custom(limit),
        &cancel,
        Duration::from_secs(5),
    )
    .await
    .unwrap_err();
    let _ = h2.await;
    assert!(matches!(
        err,
        BoundedHttpError::ResponseTooLarge { limit_bytes, .. } if limit_bytes == limit
    ));
}

#[tokio::test]
async fn bnd_03_and_bnd_04_misleading_content_length_and_chunked() {
    let limit = 1024usize;
    // BND-03: Server lies with `Transfer-Encoding: chunked` (no Content-Length) or tiny payload,
    // and streams 8 KiB -> MUST abort at limit + 1!
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let srv = tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut req_buf = [0u8; 1024];
            let _ = sock.read(&mut req_buf).await;
            let _ = sock
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n",
                )
                .await;
            let chunk = vec![b'X'; 512];
            for _ in 0..16 {
                if sock.write_all(&chunk).await.is_err() {
                    break;
                }
            }
            let _ = sock.shutdown().await;
        }
    });

    let client = reqwest::Client::new();
    let cancel = CancellationToken::new();
    let resp = client
        .get(format!("http://127.0.0.1:{}/no_cl", port))
        .send()
        .await
        .unwrap();
    let err = read_bounded_response(
        resp,
        ResponseCategory::Custom(limit),
        &cancel,
        Duration::from_secs(5),
    )
    .await
    .unwrap_err();
    let _ = srv.await;
    assert!(matches!(err, BoundedHttpError::ResponseTooLarge { .. }));

    // BND-04: Chunked Transfer-Encoding within limit succeeds AND over limit aborts!
    let chunked_ok = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n".to_vec();
    let (p_ok, h_ok) = serve_once_raw(chunked_ok).await;
    let resp_ok = client
        .get(format!("http://127.0.0.1:{}/chunk_ok", p_ok))
        .send()
        .await
        .unwrap();
    let text = read_bounded_response_text(
        resp_ok,
        ResponseCategory::Custom(limit),
        &cancel,
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    let _ = h_ok.await;
    assert_eq!(text, "hello world");

    let big_chunk = "Z".repeat(600);
    let chunked_over = format!(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n{:x}\r\n{}\r\n{:x}\r\n{}\r\n0\r\n\r\n",
        big_chunk.len(),
        big_chunk,
        big_chunk.len(),
        big_chunk
    )
    .into_bytes();
    let (p_over, h_over) = serve_once_raw(chunked_over).await;
    let resp_over = client
        .get(format!("http://127.0.0.1:{}/chunk_over", p_over))
        .send()
        .await
        .unwrap();
    let err_over = read_bounded_response(
        resp_over,
        ResponseCategory::Custom(limit),
        &cancel,
        Duration::from_secs(5),
    )
    .await
    .unwrap_err();
    let _ = h_over.await;
    assert!(matches!(
        err_over,
        BoundedHttpError::ResponseTooLarge { .. }
    ));
}

#[tokio::test]
async fn bnd_05_compressed_oversized_gzip_bomb_rejected_incrementally() {
    // Compress 512 KiB of zeroes into ~600 bytes of gzip!
    // Server declares Content-Length (~600 B), well under limit=8192 B,
    // yet decompressed stream exceeds 8192 B -> MUST fail with DecompressionLimitExceeded!
    let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(&vec![b'0'; 512 * 1024]).unwrap();
    let compressed = encoder.finish().unwrap();
    assert!(
        compressed.len() < 2048,
        "Test precondition: compressed bomb must be tiny ({} B)",
        compressed.len()
    );

    let raw_http = [
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            compressed.len()
        )
        .into_bytes(),
        compressed,
    ]
    .concat();
    let (port, h) = serve_once_raw(raw_http).await;

    let client = reqwest::Client::new();
    let resp = client
        .get(format!("http://127.0.0.1:{}/bomb.m3u8", port))
        .send()
        .await
        .unwrap();
    let cancel = CancellationToken::new();
    let err = read_bounded_response(
        resp,
        ResponseCategory::Custom(8192),
        &cancel,
        Duration::from_secs(5),
    )
    .await
    .unwrap_err();
    let _ = h.await;

    assert!(matches!(
        err,
        BoundedHttpError::DecompressionLimitExceeded {
            limit_bytes: 8192,
            ..
        }
    ));
}

#[tokio::test]
async fn bnd_06_mid_stream_disconnect() {
    // Declare Content-Length: 4096, write only 64 bytes, then abruptly close TCP socket.
    let truncated = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 4096\r\nConnection: close\r\n\r\npartial_payload_before_drop".to_vec();
    let (port, h) = serve_once_raw(truncated).await;

    let client = reqwest::Client::new();
    let resp = client
        .get(format!("http://127.0.0.1:{}/drop", port))
        .send()
        .await
        .unwrap();
    let cancel = CancellationToken::new();
    let err = read_bounded_response(
        resp,
        ResponseCategory::Custom(8192),
        &cancel,
        Duration::from_secs(5),
    )
    .await
    .unwrap_err();
    let _ = h.await;
    assert!(matches!(err, BoundedHttpError::MidStreamDisconnect(_)));
}

#[tokio::test]
async fn bnd_07_slow_response_timeout() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let srv = tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut req_buf = [0u8; 1024];
            let _ = sock.read(&mut req_buf).await;
            let _ = sock
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 100\r\n\r\nfirst")
                .await;
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
    });

    let client = reqwest::Client::new();
    let resp = client
        .get(format!("http://127.0.0.1:{}/slow", port))
        .send()
        .await
        .unwrap();
    let cancel = CancellationToken::new();
    let err = read_bounded_response(
        resp,
        ResponseCategory::Custom(8192),
        &cancel,
        Duration::from_millis(200),
    )
    .await
    .unwrap_err();
    srv.abort();
    assert!(matches!(err, BoundedHttpError::Timeout { .. }));
}

#[tokio::test]
async fn bnd_08_malformed_utf8_and_binary_content_type_rejected() {
    let client = reqwest::Client::new();
    let cancel = CancellationToken::new();

    // 1. Invalid UTF-8 bytes
    let invalid_utf8 = [
        b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 4\r\nConnection: close\r\n\r\n".to_vec(),
        vec![0xFF, 0xFE, 0xFD, 0x80],
    ]
    .concat();
    let (p1, h1) = serve_once_raw(invalid_utf8).await;
    let r1 = client
        .get(format!("http://127.0.0.1:{}/badutf8", p1))
        .send()
        .await
        .unwrap();
    let e1 = read_bounded_response_text(
        r1,
        ResponseCategory::Custom(1024),
        &cancel,
        Duration::from_secs(5),
    )
    .await
    .unwrap_err();
    let _ = h1.await;
    assert!(matches!(e1, BoundedHttpError::InvalidUtf8(_)));

    // 2. Binary Content-Type rejected before text parsing
    let binary_resp = b"HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: 16\r\nConnection: close\r\n\r\n0123456789abcdef".to_vec();
    let (p2, h2) = serve_once_raw(binary_resp).await;
    let r2 = client
        .get(format!("http://127.0.0.1:{}/bin", p2))
        .send()
        .await
        .unwrap();
    let e2 = read_bounded_response_text(
        r2,
        ResponseCategory::Custom(1024),
        &cancel,
        Duration::from_secs(5),
    )
    .await
    .unwrap_err();
    let _ = h2.await;
    assert!(matches!(
        e2,
        BoundedHttpError::UnexpectedBinaryContentType(_)
    ));
}

#[tokio::test]
async fn bnd_09_memory_bound_aborts_multi_megabyte_stream_early() {
    let bytes_written_by_server = Arc::new(AtomicUsize::new(0));
    let counter = bytes_written_by_server.clone();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let srv = tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut req_buf = [0u8; 1024];
            let _ = sock.read(&mut req_buf).await;
            let _ = sock
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n")
                .await;
            let block = vec![b'M'; 16 * 1024];
            // Attempt to send 16 MiB in 16 KiB chunks
            for _ in 0..1024 {
                let frame = format!("{:x}\r\n", block.len());
                if sock.write_all(frame.as_bytes()).await.is_err() {
                    break;
                }
                if sock.write_all(&block).await.is_err() {
                    break;
                }
                if sock.write_all(b"\r\n").await.is_err() {
                    break;
                }
                counter.fetch_add(block.len(), Ordering::SeqCst);
            }
        }
    });

    let client = reqwest::Client::new();
    let cancel = CancellationToken::new();
    let resp = client
        .get(format!("http://127.0.0.1:{}/stream16m", port))
        .send()
        .await
        .unwrap();
    let limit = 32 * 1024;
    let err = read_bounded_response(
        resp,
        ResponseCategory::Custom(limit),
        &cancel,
        Duration::from_secs(5),
    )
    .await
    .unwrap_err();
    tokio::time::sleep(Duration::from_millis(50)).await;
    srv.abort();

    assert!(matches!(
        err,
        BoundedHttpError::ResponseTooLarge { limit_bytes, .. } if limit_bytes == limit
    ));
    assert!(
        bytes_written_by_server.load(Ordering::SeqCst) < 4 * 1024 * 1024,
        "Reader must drop connection well before full 16 MiB payload is transmitted"
    );
}

// ============================================================================
// PRB-01 .. PRB-08
// ============================================================================

#[tokio::test]
async fn prb_01_to_prb_08_direct_probe_suite() {
    let huge_bytes_sent = Arc::new(AtomicUsize::new(0));
    let huge_counter = huge_bytes_sent.clone();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let srv = tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let huge_counter = huge_counter.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or("GET");
                let path = parts.next().unwrap_or("/");

                match (method, path) {
                    // PRB-01: HEAD + Range 206 success
                    ("HEAD", "/ok.iso") => {
                        let _ = sock.write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 1048576\r\nAccept-Ranges: bytes\r\nETag: \"abc123\"\r\nLast-Modified: Wed, 21 Oct 2026 07:28:00 GMT\r\nConnection: close\r\n\r\n"
                        ).await;
                    }
                    ("GET", "/ok.iso") => {
                        let body = vec![0u8; 1024];
                        let hdr = "HTTP/1.1 206 Partial Content\r\nContent-Type: application/octet-stream\r\nContent-Range: bytes 0-1023/1048576\r\nContent-Length: 1024\r\nETag: \"abc123\"\r\nConnection: close\r\n\r\n";
                        let _ = sock.write_all(hdr.as_bytes()).await;
                        let _ = sock.write_all(&body).await;
                    }
                    // PRB-02: HEAD returns 405 -> bounded GET Range fallback succeeds
                    ("HEAD", "/no_head.zip") => {
                        let _ = sock.write_all(
                            b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        ).await;
                    }
                    ("GET", "/no_head.zip") => {
                        let body = vec![b'P', b'K', 3, 4];
                        let hdr = "HTTP/1.1 206 Partial Content\r\nContent-Type: application/zip\r\nContent-Range: bytes 0-3/4096\r\nContent-Length: 4\r\nConnection: close\r\n\r\n";
                        let _ = sock.write_all(hdr.as_bytes()).await;
                        let _ = sock.write_all(&body).await;
                    }
                    // PRB-03: Valid HTTP redirect
                    (_, "/redir_ok") => {
                        let hdr = format!(
                            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{}/ok.iso\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            port
                        );
                        let _ = sock.write_all(hdr.as_bytes()).await;
                    }
                    // PRB-04: Redirect to AWS cloud metadata IP (blocked even in IsolatedLoopbackTest!)
                    (_, "/redir_ssrf") => {
                        let _ = sock.write_all(
                            b"HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest/meta-data/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        ).await;
                    }
                    // PRB-06: Untrusted Content-Disposition sanitization
                    ("HEAD", "/evil_cd") => {
                        let _ = sock.write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 512\r\nContent-Disposition: attachment; filename=\"../../C:/Windows/CON.txt\"\r\nConnection: close\r\n\r\n"
                        ).await;
                    }
                    // PRB-07: Compressed response -> size MUST be ResourceSize::Unknown
                    ("HEAD", "/gzip_unknown") => {
                        let _ = sock.write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Encoding: gzip\r\nContent-Length: 1234\r\nConnection: close\r\n\r\n"
                        ).await;
                    }
                    // PRB-08: 50 MiB 200 OK server ignoring Range -> probe must abort after <= 1 KiB!
                    ("HEAD", "/huge_50mb.bin") => {
                        let _ = sock.write_all(
                            b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        ).await;
                    }
                    ("GET", "/huge_50mb.bin") => {
                        let hdr = "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 52428800\r\nConnection: close\r\n\r\n";
                        let _ = sock.write_all(hdr.as_bytes()).await;
                        let chunk = vec![b'H'; 32 * 1024];
                        for _ in 0..1600 {
                            if sock.write_all(&chunk).await.is_err() {
                                break;
                            }
                            huge_counter.fetch_add(chunk.len(), Ordering::SeqCst);
                        }
                    }
                    _ => {
                        let _ = sock.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        ).await;
                    }
                }
                let _ = sock.shutdown().await;
            });
        }
    });

    let cancel = CancellationToken::new();
    let policy = UrlSecurityPolicy::IsolatedLoopbackTest;

    // PRB-01: HEAD + 206 Range verification
    let p1 = probe_direct_http_bounded(
        &format!("http://127.0.0.1:{}/ok.iso", port),
        policy,
        &cancel,
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert!(p1.head_succeeded);
    assert!(p1.range_probe_verified);
    assert_eq!(p1.size, ResourceSize::Exact(1_048_576));
    assert_eq!(p1.resume_capability, ResumeCapability::ByteExactRange);
    assert!(p1.is_strong_etag);
    assert_eq!(p1.etag.as_deref(), Some("\"abc123\""));

    // PRB-02 & PRB-05: HEAD 405 -> bounded GET Range fallback
    let p2 = probe_direct_http_bounded(
        &format!("http://127.0.0.1:{}/no_head.zip", port),
        policy,
        &cancel,
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert!(!p2.head_succeeded);
    assert!(p2.used_bounded_get_fallback);
    assert_eq!(p2.size, ResourceSize::Exact(4096));
    assert_eq!(p2.resume_capability, ResumeCapability::ByteExactRange);
    assert!(p2.bytes_read_during_probe <= DIRECT_PROBE_RANGE_BYTES);

    // PRB-03: Valid redirect followed cleanly
    let p3 = probe_direct_http_bounded(
        &format!("http://127.0.0.1:{}/redir_ok", port),
        policy,
        &cancel,
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert!(p3.resolved_url.ends_with("/ok.iso"));
    assert_eq!(p3.size, ResourceSize::Exact(1_048_576));

    // PRB-04: Private/metadata redirect blocked!
    let p4 = probe_direct_http_bounded(
        &format!("http://127.0.0.1:{}/redir_ssrf", port),
        policy,
        &cancel,
        Duration::from_secs(5),
    )
    .await
    .unwrap_err();
    assert!(matches!(p4, BoundedHttpError::SsrfOrRedirectBlocked(_)));

    // PRB-06: Content-Disposition traversal & Windows reserved name sanitized!
    let p6 = probe_direct_http_bounded(
        &format!("http://127.0.0.1:{}/evil_cd", port),
        policy,
        &cancel,
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert!(p6.filename_from_content_disposition);
    assert!(!p6.filename.contains(".."));
    assert!(!p6.filename.contains('/'));
    assert!(!p6.filename.contains('\\'));
    assert_eq!(p6.filename, "_CON.txt");

    // PRB-07: Compressed Content-Length MUST report ResourceSize::Unknown
    let p7 = probe_direct_http_bounded(
        &format!("http://127.0.0.1:{}/gzip_unknown", port),
        policy,
        &cancel,
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert_eq!(p7.size, ResourceSize::Unknown);
    assert_eq!(p7.resume_capability, ResumeCapability::RestartOnly);

    // PRB-08: 50 MiB 200 OK resource MUST NOT be downloaded during probe
    let p8 = probe_direct_http_bounded(
        &format!("http://127.0.0.1:{}/huge_50mb.bin", port),
        policy,
        &cancel,
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert_eq!(p8.size, ResourceSize::Exact(52_428_800));
    assert_eq!(p8.resume_capability, ResumeCapability::RestartOnly);
    assert!(p8.bytes_read_during_probe <= DIRECT_PROBE_RANGE_BYTES);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        huge_bytes_sent.load(Ordering::SeqCst) < 4 * 1024 * 1024,
        "Probe must abort connection without downloading full 50 MiB body"
    );

    srv.abort();
}
