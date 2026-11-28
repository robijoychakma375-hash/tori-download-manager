//! Deterministic Fault-Injection HTTP Test Server (Gate 38.5 Phase 17).
//!
//! Provides a configurable in-process loopback HTTP server for testing
//! Range requests, 200 fallback, 416 conditions, strong/weak ETags, Last-Modified,
//! Retry-After backoff, connection resets, chunked transfer, and throttling.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub enum ContentRangeMode {
    Correct,
    CorruptedStart(u64),
    CorruptedEnd(u64),
    Omit,
}

#[derive(Debug, Clone)]
pub struct ServerBehavior {
    pub default_status: u16,
    pub accept_ranges: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub retry_after: Option<String>,
    pub content_range_mode: ContentRangeMode,
    pub ignore_range_and_send_200: bool,
    pub content_encoding: Option<String>,
    pub truncate_after_bytes: Option<usize>,
    pub delay: Option<Duration>,
    pub connection_reset: bool,
}

impl Default for ServerBehavior {
    fn default() -> Self {
        Self {
            default_status: 200,
            accept_ranges: true,
            etag: Some("\"deterministic-etag-v1\"".to_string()),
            last_modified: Some("Sun, 28 Nov 2026 12:00:00 GMT".to_string()),
            retry_after: None,
            content_range_mode: ContentRangeMode::Correct,
            ignore_range_and_send_200: false,
            content_encoding: None,
            truncate_after_bytes: None,
            delay: None,
            connection_reset: false,
        }
    }
}

pub struct HttpTestServer {
    addr: SocketAddr,
    behavior: Arc<Mutex<ServerBehavior>>,
    payload: Arc<Vec<u8>>,
    cancel_token: CancellationToken,
    request_count: Arc<AtomicUsize>,
}

impl HttpTestServer {
    /// Spawns a test server on 127.0.0.1:0 with `payload` and initial `behavior`.
    pub async fn start(payload: Vec<u8>, behavior: ServerBehavior) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind test server");
        let addr = listener.local_addr().expect("local addr");
        let behavior = Arc::new(Mutex::new(behavior));
        let payload = Arc::new(payload);
        let cancel_token = CancellationToken::new();
        let request_count = Arc::new(AtomicUsize::new(0));

        let srv_behavior = Arc::clone(&behavior);
        let srv_payload = Arc::clone(&payload);
        let srv_cancel = cancel_token.clone();
        let srv_requests = Arc::clone(&request_count);

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = srv_cancel.cancelled() => break,
                    accept_res = listener.accept() => {
                        let (mut stream, _) = match accept_res {
                            Ok(conn) => conn,
                            Err(_) => break,
                        };

                        let b_arc = Arc::clone(&srv_behavior);
                        let p_arc = Arc::clone(&srv_payload);
                        let reqs = Arc::clone(&srv_requests);

                        tokio::spawn(async move {
                            reqs.fetch_add(1, Ordering::SeqCst);
                            let mut buf = vec![0u8; 8192];
                            let n = match stream.read(&mut buf).await {
                                Ok(n) if n > 0 => n,
                                _ => return,
                            };
                            let req_str = String::from_utf8_lossy(&buf[..n]);

                            let behavior = {
                                let g = b_arc.lock().await;
                                g.clone()
                            };

                            if behavior.connection_reset {
                                let _ = stream.shutdown().await;
                                return;
                            }

                            if let Some(d) = behavior.delay {
                                tokio::time::sleep(d).await;
                            }

                            // Parse Range header if present
                            let range_opt = req_str.lines().find(|l| l.to_ascii_lowercase().starts_with("range:")).and_then(|l| {
                                let val = l.split_once(':')?.1.trim();
                                let spec = val.strip_prefix("bytes=")?;
                                let (s_str, e_str) = spec.split_once('-')?;
                                let s = s_str.trim().parse::<u64>().ok()?;
                                let e = if e_str.trim().is_empty() {
                                    None
                                } else {
                                    Some(e_str.trim().parse::<u64>().ok()?)
                                };
                                Some((s, e))
                            });

                            let total_len = p_arc.len() as u64;

                            // Determine status code and body slice
                            let (status, body_slice, content_range_hdr) = if behavior.default_status == 416 {
                                (416, &p_arc[0..0], Some(format!("bytes */{}", total_len)))
                            } else if behavior.default_status == 429 || behavior.default_status >= 500 {
                                (behavior.default_status, &p_arc[0..0], None)
                            } else if let Some((start, end_opt)) = range_opt {
                                if behavior.ignore_range_and_send_200 {
                                    (200, &p_arc[..], None)
                                } else if start >= total_len {
                                    (416, &p_arc[0..0], Some(format!("bytes */{}", total_len)))
                                } else {
                                    let end = end_opt.unwrap_or(total_len.saturating_sub(1)).min(total_len.saturating_sub(1));
                                    let s_idx = start as usize;
                                    let e_idx = (end as usize) + 1;
                                    let slice = if s_idx < p_arc.len() && e_idx <= p_arc.len() && s_idx < e_idx {
                                        &p_arc[s_idx..e_idx]
                                    } else {
                                        &p_arc[0..0]
                                    };

                                    let cr_hdr = match behavior.content_range_mode {
                                        ContentRangeMode::Correct => Some(format!("bytes {}-{}/{}", start, end, total_len)),
                                        ContentRangeMode::CorruptedStart(bad_start) => Some(format!("bytes {}-{}/{}", bad_start, end, total_len)),
                                        ContentRangeMode::CorruptedEnd(bad_end) => Some(format!("bytes {}-{}/{}", start, bad_end, total_len)),
                                        ContentRangeMode::Omit => None,
                                    };

                                    (206, slice, cr_hdr)
                                }
                            } else {
                                (behavior.default_status, &p_arc[..], None)
                            };

                            let status_text = match status {
                                200 => "200 OK",
                                206 => "206 Partial Content",
                                304 => "304 Not Modified",
                                408 => "408 Request Timeout",
                                416 => "416 Range Not Satisfiable",
                                429 => "429 Too Many Requests",
                                500 => "500 Internal Server Error",
                                502 => "502 Bad Gateway",
                                503 => "503 Service Unavailable",
                                504 => "504 Gateway Timeout",
                                _other => "200 OK",
                            };

                            let mut headers = Vec::new();
                            headers.push(format!("HTTP/1.1 {}", status_text));
                            headers.push(format!("Content-Length: {}", body_slice.len()));

                            if behavior.accept_ranges {
                                headers.push("Accept-Ranges: bytes".to_string());
                            }
                            if let Some(et) = &behavior.etag {
                                headers.push(format!("ETag: {}", et));
                            }
                            if let Some(lm) = &behavior.last_modified {
                                headers.push(format!("Last-Modified: {}", lm));
                            }
                            if let Some(ra) = &behavior.retry_after {
                                headers.push(format!("Retry-After: {}", ra));
                            }
                            if let Some(cr) = content_range_hdr {
                                headers.push(format!("Content-Range: {}", cr));
                            }
                            if let Some(enc) = &behavior.content_encoding {
                                headers.push(format!("Content-Encoding: {}", enc));
                            }
                            headers.push("Connection: close\r\n\r\n".to_string());

                            let header_bytes = headers.join("\r\n").into_bytes();
                            let _ = stream.write_all(&header_bytes).await;

                            if let Some(truncate_limit) = behavior.truncate_after_bytes {
                                let send_len = body_slice.len().min(truncate_limit);
                                let _ = stream.write_all(&body_slice[..send_len]).await;
                                let _ = stream.shutdown().await;
                            } else {
                                let _ = stream.write_all(body_slice).await;
                                let _ = stream.flush().await;
                            }
                        });
                    }
                }
            }
        });

        Self {
            addr,
            behavior,
            payload,
            cancel_token,
            request_count,
        }
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.addr.port())
    }

    pub async fn update_behavior(&self, new_behavior: ServerBehavior) {
        let mut g = self.behavior.lock().await;
        *g = new_behavior;
    }

    pub fn request_count(&self) -> usize {
        self.request_count.load(Ordering::SeqCst)
    }
}

impl Drop for HttpTestServer {
    fn drop(&mut self) {
        self.cancel_token.cancel();
    }
}
