use crate::error::Result;
use crate::v2::security::{
    build_secure_http_client as v2_build_secure_http_client, normalize_hostname, UrlSecurityPolicy,
};
use reqwest::header::{HeaderMap, HeaderValue, USER_AGENT};
use reqwest::Client;
use std::net::IpAddr;
use std::time::Duration;

/// Builds an SSRF-hardened `reqwest::Client` using `PinnedSsrfDnsResolver` (DNS-rebinding defense)
/// and strict per-hop SSRF redirect validation (max 5 hops) governed by `UrlSecurityPolicy`.
pub fn build_secure_http_client(policy: UrlSecurityPolicy) -> Result<Client> {
    v2_build_secure_http_client(policy)
}

/// Legacy `v1.0.9` HTTP download client preserved for backward compatibility with existing
/// `DownloadManager` integration suites while blocking non-HTTP(S) scheme downgrades and
/// cloud-metadata redirect targets (`169.254.169.254`, `fd00:ec2::254`, `metadata.google.internal`).
/// Full per-transport migration to `build_secure_http_client` is scheduled for Gate 38.5.
pub fn build_http_client() -> Result<Client> {
    let mut default_headers = HeaderMap::new();
    default_headers.insert(
        USER_AGENT,
        HeaderValue::from_static(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) TORI-Download-Manager/1.0",
        ),
    );

    let redirect_policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 10 {
            return attempt.error("Too many HTTP redirects (max 10)");
        }
        let scheme = attempt.url().scheme().to_string();
        if scheme != "http" && scheme != "https" {
            return attempt.error(format!("Redirect to disallowed scheme '{}'", scheme));
        }
        if let Some(raw_host) = attempt.url().host_str() {
            let host = normalize_hostname(raw_host);
            if host == "metadata.google.internal" || host == "metadata" {
                return attempt.error("Redirect to cloud metadata host blocked");
            }
            if let Ok(ip) = host.parse::<IpAddr>() {
                match ip {
                    IpAddr::V4(v4) if v4.octets()[0] == 169 && v4.octets()[1] == 254 => {
                        return attempt.error("Redirect to link-local/cloud metadata IP blocked");
                    }
                    IpAddr::V6(v6) => {
                        let seg = v6.segments();
                        if (seg[0] & 0xffc0) == 0xfe80 || (seg[0] & 0xfe00) == 0xfc00 {
                            return attempt
                                .error("Redirect to IPv6 link-local/ULA metadata address blocked");
                        }
                    }
                    _ => {}
                }
            }
        }
        attempt.follow()
    });

    // Note: Do NOT set `.timeout(...)` on the global Client because in reqwest `.timeout(...)`
    // enforces a hard wall-clock deadline across the entire response body stream, which aborts
    // multi-gigabyte downloads after 60 seconds even while actively transferring bytes.
    // Instead, use `.connect_timeout` + `.read_timeout` (per-read idle timeout) and explicit
    // header/idle-progress timeouts in probe.rs and worker.rs.
    let client = Client::builder()
        .default_headers(default_headers)
        .redirect(redirect_policy)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(45))
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(16)
        .tcp_keepalive(Duration::from_secs(30))
        .build()?;

    Ok(client)
}
