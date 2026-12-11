use std::net::IpAddr;
use url::Url;

use crate::error::{EngineError, Result};
use crate::v2::security::{
    is_restricted_hostname_v2, is_restricted_ip_v2, ssrf_safe_redirect_policy_with,
    validate_http_url_strict, validate_url_with_policy, UrlSecurityPolicy,
    DEFAULT_MAX_REDIRECT_HOPS,
};

/// Strictly validates HTTP/HTTPS URL syntax without network I/O.
/// Rejects control characters, whitespace, leading `-` (CLI flag injection), non-HTTP(S) schemes,
/// and URLs without a valid host.
pub fn validate_http_url_syntax(raw_url: &str) -> Result<Url> {
    validate_http_url_strict(raw_url).map_err(EngineError::from)
}

/// Checks whether a hostname string is a restricted local/internal name.
pub fn is_restricted_hostname(host_str: &str) -> bool {
    is_restricted_hostname_v2(host_str)
}

/// Builds a `reqwest` redirect policy (max 5 hops) that enforces SSRF protections on every
/// redirect target so an external URL cannot redirect into loopback, RFC 1918, or cloud metadata.
///
/// Gate 38.1 security hardening: when `TORI_ALLOW_LOOPBACK=1` is set in isolated tests, ONLY
/// canonical loopback (`127.0.0.1`, `::1`, and `localhost` resolving strictly to loopback) is
/// permitted; cloud metadata (`169.254.169.254`), link-local, and RFC 1918 remain strictly blocked.
pub fn ssrf_safe_redirect_policy() -> reqwest::redirect::Policy {
    ssrf_safe_redirect_policy_with(UrlSecurityPolicy::from_env(), DEFAULT_MAX_REDIRECT_HOPS)
}

/// Validates that an extraction URL is safe against Server-Side Request Forgery (SSRF),
/// port-scanning, loopback access, link-local metadata leaks, and private network probing.
///
/// Gate 38.1 security hardening: enforces 3s async DNS timeout, IPv6 bracket normalization,
/// expanded IPv4/IPv6 CIDR blocklists, and strict `TORI_ALLOW_LOOPBACK` narrowing.
pub async fn validate_safe_media_url(raw_url: &str) -> Result<Url> {
    let validated = validate_url_with_policy(raw_url, UrlSecurityPolicy::from_env())
        .await
        .map_err(EngineError::from)?;
    Ok(validated.url)
}

/// Checks whether an IP address belongs to loopback, private RFC 1918, link-local,
/// cloud metadata (169.254.169.254), multicast, or reserved ranges.
pub fn is_restricted_ip(ip: &IpAddr) -> bool {
    is_restricted_ip_v2(ip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_restricted_ips() {
        assert!(is_restricted_ip(&"127.0.0.1".parse().unwrap()));
        assert!(is_restricted_ip(&"127.1.2.3".parse().unwrap()));
        assert!(is_restricted_ip(&"10.0.0.1".parse().unwrap()));
        assert!(is_restricted_ip(&"172.20.0.1".parse().unwrap()));
        assert!(is_restricted_ip(&"192.168.1.1".parse().unwrap()));
        assert!(is_restricted_ip(&"169.254.169.254".parse().unwrap())); // AWS metadata
        assert!(is_restricted_ip(&"0.0.0.0".parse().unwrap()));
        assert!(is_restricted_ip(&"::1".parse().unwrap()));
        assert!(is_restricted_ip(&"fe80::1".parse().unwrap()));
        assert!(is_restricted_ip(&"fc00::1".parse().unwrap()));
        assert!(is_restricted_ip(&"198.18.0.1".parse().unwrap()));
        assert!(is_restricted_ip(&"2002::1".parse().unwrap()));
        assert!(is_restricted_ip(&"64:ff9b::1".parse().unwrap()));

        // Public IPs must not be restricted
        assert!(!is_restricted_ip(&"8.8.8.8".parse().unwrap()));
        assert!(!is_restricted_ip(&"1.1.1.1".parse().unwrap()));
        assert!(!is_restricted_ip(&"142.250.190.46".parse().unwrap()));
    }

    #[tokio::test]
    async fn test_validate_safe_url_rejections() {
        assert!(validate_safe_media_url("http://127.0.0.1/test")
            .await
            .is_err());
        assert!(validate_safe_media_url("http://[::1]:8080/test")
            .await
            .is_err());
        assert!(validate_safe_media_url("http://localhost:8080/test")
            .await
            .is_err());
        assert!(
            validate_safe_media_url("http://169.254.169.254/latest/meta-data/")
                .await
                .is_err()
        );
        assert!(validate_safe_media_url("http://192.168.1.100/video.mp4")
            .await
            .is_err());
        assert!(validate_safe_media_url("file:///C:/Windows/win.ini")
            .await
            .is_err());
    }
}
