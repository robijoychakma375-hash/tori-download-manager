use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{HeaderMap, HeaderValue, USER_AGENT};
use reqwest::Client;
use url::Url;

use crate::v2::error::V2Error;

pub const DEFAULT_DNS_TIMEOUT: Duration = Duration::from_secs(3);
pub const DEFAULT_MAX_REDIRECT_HOPS: usize = 5;

const SENSITIVE_QUERY_KEYS: &[&str] = &[
    "token",
    "access_token",
    "refresh_token",
    "auth",
    "authorization",
    "sig",
    "signature",
    "key",
    "api_key",
    "apikey",
    "secret",
    "password",
    "passwd",
    "pwd",
    "cookie",
    "session",
    "session_id",
    "sid",
    "expires",
    "x-amz-signature",
    "x-amz-credential",
    "x-amz-security-token",
    "x-goog-signature",
    "x-goog-credential",
];

/// Security policy governing URL, IP, DNS, and redirect validation (Gate 38.1 Phase 8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UrlSecurityPolicy {
    /// Strict production policy: blocks ALL loopback, link-local, RFC 1918, cloud metadata
    /// (`169.254.169.254`), CGNAT, ULA, benchmarking, multicast, reserved, and internal hosts.
    #[default]
    Production,
    /// Isolated local-test override (`TORI_ALLOW_LOOPBACK=1`): permits ONLY canonical loopback
    /// (`127.0.0.1`, `::1`, or literal `localhost` resolving exclusively to `127.0.0.1`/`::1`).
    /// NEVER authorizes `169.254.169.254`, link-local, RFC 1918, ULA, or other restricted ranges!
    IsolatedLoopbackTest,
}

impl UrlSecurityPolicy {
    pub fn from_env() -> Self {
        if std::env::var("TORI_ALLOW_LOOPBACK")
            .map(|v| v.trim() == "1")
            .unwrap_or(false)
        {
            Self::IsolatedLoopbackTest
        } else {
            Self::Production
        }
    }

    /// True ONLY for canonical loopback literals `127.0.0.1` or `::1` under `IsolatedLoopbackTest`.
    pub fn is_ip_allowed(self, ip: &IpAddr) -> bool {
        if !is_restricted_ip_v2(ip) {
            return true;
        }
        match self {
            Self::Production => false,
            Self::IsolatedLoopbackTest => is_canonical_loopback_ip(ip),
        }
    }

    pub fn is_hostname_allowed(self, host: &str) -> bool {
        let normalized = normalize_hostname(host);
        if normalized.is_empty() {
            return false;
        }
        if !is_restricted_hostname_v2(&normalized) {
            return true;
        }
        match self {
            Self::Production => false,
            Self::IsolatedLoopbackTest => normalized == "localhost",
        }
    }
}

/// Canonical loopback check: strictly `127.0.0.1` (IPv4) or `::1` (IPv6).
/// Explicitly excludes `127.0.0.2`, `0.0.0.0`, `169.254.169.254`, `fe80::1`, and IPv4-mapped ranges.
pub fn is_canonical_loopback_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => *v4 == Ipv4Addr::LOCALHOST,
        IpAddr::V6(v6) => *v6 == Ipv6Addr::LOCALHOST,
    }
}

/// Normalizes a hostname by trimming whitespace, brackets (`[::1]`), and trailing DNS root dots.
pub fn normalize_hostname(host: &str) -> String {
    host.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

/// Checks whether a normalized hostname targets local/internal/metadata infrastructure.
pub fn is_restricted_hostname_v2(host: &str) -> bool {
    let h = normalize_hostname(host);
    h == "localhost"
        || h.ends_with(".localhost")
        || h == "broadcasthost"
        || h == "metadata.google.internal"
        || h == "metadata"
        || h.ends_with(".local")
        || h.ends_with(".internal")
        || h.ends_with(".home.arpa")
}

/// Comprehensive restricted IP check (IPv4 & IPv6) covering loopback, RFC 1918, link-local,
/// cloud metadata (`169.254.169.254`, `fd00:ec2::254`), CGNAT, benchmarking (`198.18.0.0/15`),
/// TEST-NET, multicast, reserved, unspecified, ULA, 6to4 (`2002::/16`), NAT64 (`64:ff9b::/96`),
/// and IPv4-mapped IPv6 (`::ffff:0:0/96`).
pub fn is_restricted_ip_v2(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_restricted_ipv4_v2(v4),
        IpAddr::V6(v6) => is_restricted_ipv6_v2(v6),
    }
}

fn is_restricted_ipv4_v2(ip: &Ipv4Addr) -> bool {
    let o = ip.octets();
    // 0.0.0.0/8 (This host / unspecified)
    if o[0] == 0 {
        return true;
    }
    // 10.0.0.0/8 (RFC 1918)
    if o[0] == 10 {
        return true;
    }
    // 100.64.0.0/10 (Carrier-grade NAT RFC 6598)
    if o[0] == 100 && (64..=127).contains(&o[1]) {
        return true;
    }
    // 127.0.0.0/8 (Loopback)
    if o[0] == 127 {
        return true;
    }
    // 169.254.0.0/16 (Link-local & Cloud Metadata 169.254.169.254)
    if o[0] == 169 && o[1] == 254 {
        return true;
    }
    // 172.16.0.0/12 (RFC 1918)
    if o[0] == 172 && (16..=31).contains(&o[1]) {
        return true;
    }
    // 192.0.0.0/24 (IETF Protocol Assignments) & 192.0.2.0/24 (TEST-NET-1)
    if o[0] == 192 && o[1] == 0 && (o[2] == 0 || o[2] == 2) {
        return true;
    }
    // 192.168.0.0/16 (RFC 1918)
    if o[0] == 192 && o[1] == 168 {
        return true;
    }
    // 198.18.0.0/15 (Benchmarking RFC 2544) & 198.51.100.0/24 (TEST-NET-2)
    if (o[0] == 198 && (o[1] == 18 || o[1] == 19)) || (o[0] == 198 && o[1] == 51 && o[2] == 100) {
        return true;
    }
    // 203.0.113.0/24 (TEST-NET-3)
    if o[0] == 203 && o[1] == 0 && o[2] == 113 {
        return true;
    }
    // 224.0.0.0/4 (Multicast) & 240.0.0.0/4 (Reserved / Broadcast 255.255.255.255)
    if o[0] >= 224 {
        return true;
    }
    false
}

fn is_restricted_ipv6_v2(ip: &Ipv6Addr) -> bool {
    let seg = ip.segments();
    if ip.is_loopback() || ip.is_unspecified() {
        return true;
    }
    // fe80::/10 (Link-local unicast)
    if (seg[0] & 0xffc0) == 0xfe80 {
        return true;
    }
    // fc00::/7 (Unique local address RFC 4193, incl. AWS IPv6 metadata fd00:ec2::254)
    if (seg[0] & 0xfe00) == 0xfc00 {
        return true;
    }
    // ff00::/8 (Multicast)
    if (seg[0] & 0xff00) == 0xff00 {
        return true;
    }
    // 2002::/16 (6to4 — can embed arbitrary IPv4 private addresses)
    if seg[0] == 0x2002 {
        return true;
    }
    // 64:ff9b::/96 & 64:ff9b:1::/48 (NAT64 — can synthesize IPv4 private addresses)
    if seg[0] == 0x0064 && seg[1] == 0xff9b {
        return true;
    }
    // 2001:db8::/32 (Documentation)
    if seg[0] == 0x2001 && seg[1] == 0x0db8 {
        return true;
    }
    // ::ffff:0:0/96 (IPv4-mapped IPv6)
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_restricted_ipv4_v2(&v4);
    }
    // ::/96 (Deprecated IPv4-compatible IPv6)
    if seg[0] == 0 && seg[1] == 0 && seg[2] == 0 && seg[3] == 0 && seg[4] == 0 && seg[5] == 0 {
        return true;
    }
    false
}

/// Validates HTTP/HTTPS syntax strictly (no network I/O).
pub fn validate_http_url_strict(raw_url: &str) -> Result<Url, V2Error> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Err(V2Error::InputValidation(
            "URL must not be empty".to_string(),
        ));
    }
    if trimmed.starts_with('-') {
        return Err(V2Error::SecurityPolicyRejected(
            "URL must not start with '-' (CLI flag injection rejected)".to_string(),
        ));
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(V2Error::InputValidation(
            "URL must not contain whitespace or control characters".to_string(),
        ));
    }
    let parsed =
        Url::parse(trimmed).map_err(|e| V2Error::InputValidation(format!("invalid URL: {}", e)))?;
    let scheme = parsed.scheme().to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(V2Error::SecurityPolicyRejected(format!(
            "unsupported HTTP scheme '{}'; only http and https are allowed",
            scheme
        )));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| V2Error::InputValidation("URL missing host".to_string()))?;
    if host.is_empty() {
        return Err(V2Error::InputValidation("URL missing host".to_string()));
    }
    Ok(parsed)
}

/// Validated URL and pinned resolved IP addresses (prevents DNS-rebinding TOCTOU).
#[derive(Debug, Clone)]
pub struct ValidatedUrlTarget {
    pub url: Url,
    pub pinned_ips: Vec<IpAddr>,
}

/// Validates an HTTP/HTTPS URL against `UrlSecurityPolicy` using a bounded async DNS lookup,
/// returning the parsed URL alongside all validated IP addresses.
pub async fn validate_url_with_policy(
    raw_url: &str,
    policy: UrlSecurityPolicy,
) -> Result<ValidatedUrlTarget, V2Error> {
    let parsed = validate_http_url_strict(raw_url)?;
    let raw_host = parsed
        .host_str()
        .ok_or_else(|| V2Error::InputValidation("URL missing host".to_string()))?;
    let host = normalize_hostname(raw_host);

    if !policy.is_hostname_allowed(&host) {
        return Err(V2Error::SecurityPolicyRejected(format!(
            "target host '{}' is blocked by SSRF policy",
            host
        )));
    }

    // Direct IP literal (handles bracketed IPv6 like "[::1]" cleanly).
    if let Ok(ip) = host.parse::<IpAddr>() {
        if !policy.is_ip_allowed(&ip) {
            return Err(V2Error::SecurityPolicyRejected(format!(
                "target IP '{}' is in a restricted network range (SSRF protection)",
                ip
            )));
        }
        return Ok(ValidatedUrlTarget {
            url: parsed,
            pinned_ips: vec![ip],
        });
    }

    // Bounded async DNS resolution.
    let port = parsed.port_or_known_default().unwrap_or(80);
    let lookup_target = format!("{}:{}", raw_host, port);
    let addrs = tokio::time::timeout(
        DEFAULT_DNS_TIMEOUT,
        tokio::net::lookup_host(lookup_target.as_str()),
    )
    .await
    .map_err(|_| {
        V2Error::SecurityPolicyRejected(format!(
            "DNS lookup timed out after {}s for '{}'",
            DEFAULT_DNS_TIMEOUT.as_secs(),
            host
        ))
    })?
    .map_err(|e| {
        V2Error::SecurityPolicyRejected(format!("DNS lookup failed for '{}': {}", host, e))
    })?;

    let mut pinned = Vec::new();
    for addr in addrs {
        let ip = addr.ip();
        if !policy.is_ip_allowed(&ip) {
            return Err(V2Error::SecurityPolicyRejected(format!(
                "hostname '{}' resolved to restricted IP '{}' (SSRF protection)",
                host, ip
            )));
        }
        if !pinned.contains(&ip) {
            pinned.push(ip);
        }
    }

    if pinned.is_empty() {
        return Err(V2Error::SecurityPolicyRejected(format!(
            "hostname '{}' resolved to zero usable IP addresses",
            host
        )));
    }

    Ok(ValidatedUrlTarget {
        url: parsed,
        pinned_ips: pinned,
    })
}

/// Optional deterministic lookup hook used in tests (e.g. `SEC-06` DNS-rebinding defense)
/// without depending on external DNS servers.
pub type CustomDnsLookupFn = Arc<dyn Fn(&str) -> std::io::Result<Vec<IpAddr>> + Send + Sync>;

/// Custom `reqwest::dns::Resolve` implementation that validates EVERY resolved IP at connection
/// time under `UrlSecurityPolicy` and returns only approved socket addresses directly to `reqwest`,
/// eliminating DNS-rebinding TOCTOU between validation and TCP connect.
#[derive(Clone)]
pub struct PinnedSsrfDnsResolver {
    policy: UrlSecurityPolicy,
    timeout: Duration,
    custom_lookup: Option<CustomDnsLookupFn>,
}

impl PinnedSsrfDnsResolver {
    pub fn new(policy: UrlSecurityPolicy) -> Self {
        Self {
            policy,
            timeout: DEFAULT_DNS_TIMEOUT,
            custom_lookup: None,
        }
    }

    pub fn with_custom_lookup(policy: UrlSecurityPolicy, lookup: CustomDnsLookupFn) -> Self {
        Self {
            policy,
            timeout: DEFAULT_DNS_TIMEOUT,
            custom_lookup: Some(lookup),
        }
    }

    /// Resolves and validates IPs directly (also used by unit/integration tests for `SEC-06`).
    pub async fn resolve_and_validate(&self, host: &str) -> Result<Vec<IpAddr>, V2Error> {
        let normalized = normalize_hostname(host);
        if !self.policy.is_hostname_allowed(&normalized) {
            return Err(V2Error::SecurityPolicyRejected(format!(
                "DNS connect blocked for restricted host '{}'",
                normalized
            )));
        }
        if let Ok(ip) = normalized.parse::<IpAddr>() {
            if !self.policy.is_ip_allowed(&ip) {
                return Err(V2Error::SecurityPolicyRejected(format!(
                    "DNS connect blocked for restricted IP '{}'",
                    ip
                )));
            }
            return Ok(vec![ip]);
        }

        let ips: Vec<IpAddr> = if let Some(ref custom) = self.custom_lookup {
            custom(&normalized).map_err(|e| {
                V2Error::SecurityPolicyRejected(format!(
                    "DNS resolution failed for '{}': {}",
                    normalized, e
                ))
            })?
        } else {
            let addrs = tokio::time::timeout(
                self.timeout,
                tokio::net::lookup_host((normalized.as_str(), 0)),
            )
            .await
            .map_err(|_| {
                V2Error::SecurityPolicyRejected(format!(
                    "DNS lookup timed out for '{}'",
                    normalized
                ))
            })?
            .map_err(|e| {
                V2Error::SecurityPolicyRejected(format!(
                    "DNS lookup failed for '{}': {}",
                    normalized, e
                ))
            })?;
            addrs.map(|a| a.ip()).collect()
        };

        if ips.is_empty() {
            return Err(V2Error::SecurityPolicyRejected(format!(
                "DNS lookup returned zero addresses for '{}'",
                normalized
            )));
        }

        for ip in &ips {
            if !self.policy.is_ip_allowed(ip) {
                return Err(V2Error::SecurityPolicyRejected(format!(
                    "DNS rebinding / SSRF blocked: host '{}' resolved to restricted IP '{}'",
                    normalized, ip
                )));
            }
        }
        Ok(ips)
    }
}

impl Resolve for PinnedSsrfDnsResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let resolver = self.clone();
        let host = name.as_str().to_string();
        Box::pin(async move {
            let ips = resolver.resolve_and_validate(&host).await.map_err(
                |e| -> Box<dyn std::error::Error + Send + Sync> {
                    Box::new(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        e.to_string(),
                    ))
                },
            )?;
            let addrs: Vec<SocketAddr> = ips.into_iter().map(|ip| SocketAddr::new(ip, 0)).collect();
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}

/// Validates a single HTTP redirect hop target (scheme, hop limit, hostname, IP literal,
/// and DNS resolution) under `UrlSecurityPolicy`.
pub fn validate_redirect_target(
    target: &Url,
    previous_hops: usize,
    max_hops: usize,
    policy: UrlSecurityPolicy,
) -> Result<(), V2Error> {
    if previous_hops >= max_hops {
        return Err(V2Error::SecurityPolicyRejected(format!(
            "too many HTTP redirects (max {})",
            max_hops
        )));
    }
    let scheme = target.scheme().to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(V2Error::SecurityPolicyRejected(format!(
            "redirect to disallowed scheme '{}' blocked",
            scheme
        )));
    }
    let raw_host = target.host_str().ok_or_else(|| {
        V2Error::SecurityPolicyRejected("redirect target missing host".to_string())
    })?;
    let host = normalize_hostname(raw_host);
    if !policy.is_hostname_allowed(&host) {
        return Err(V2Error::SecurityPolicyRejected(format!(
            "redirect to restricted host '{}' blocked (SSRF protection)",
            host
        )));
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        if !policy.is_ip_allowed(&ip) {
            return Err(V2Error::SecurityPolicyRejected(format!(
                "redirect to restricted IP '{}' blocked (SSRF protection)",
                ip
            )));
        }
        return Ok(());
    }

    let port = target.port_or_known_default().unwrap_or(80);
    let addrs = (host.as_str(), port).to_socket_addrs().map_err(|_| {
        V2Error::SecurityPolicyRejected(format!(
            "redirect host '{}' could not be resolved safely",
            host
        ))
    })?;
    let mut seen_any = false;
    for addr in addrs {
        seen_any = true;
        if !policy.is_ip_allowed(&addr.ip()) {
            return Err(V2Error::SecurityPolicyRejected(format!(
                "redirect host '{}' resolved to restricted IP '{}' (SSRF protection)",
                host,
                addr.ip()
            )));
        }
    }
    if !seen_any {
        return Err(V2Error::SecurityPolicyRejected(format!(
            "redirect host '{}' resolved to zero addresses",
            host
        )));
    }
    Ok(())
}

/// Builds a `reqwest` redirect policy enforcing `UrlSecurityPolicy` and hop limit on every hop.
pub fn ssrf_safe_redirect_policy_with(
    policy: UrlSecurityPolicy,
    max_hops: usize,
) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        match validate_redirect_target(attempt.url(), attempt.previous().len(), max_hops, policy) {
            Ok(()) => attempt.follow(),
            Err(err) => attempt.error(err.to_string()),
        }
    })
}

/// Builds an SSRF-hardened `reqwest::Client` using both `PinnedSsrfDnsResolver` (preventing
/// DNS-rebinding TOCTOU at connect time) and `ssrf_safe_redirect_policy_with` (max 5 hops).
pub fn build_secure_http_client(policy: UrlSecurityPolicy) -> crate::error::Result<Client> {
    let mut default_headers = HeaderMap::new();
    default_headers.insert(
        USER_AGENT,
        HeaderValue::from_static(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) TORI-Download-Manager/1.0",
        ),
    );
    let resolver = Arc::new(PinnedSsrfDnsResolver::new(policy));
    let client = Client::builder()
        .default_headers(default_headers)
        .dns_resolver(resolver)
        .redirect(ssrf_safe_redirect_policy_with(
            policy,
            DEFAULT_MAX_REDIRECT_HOPS,
        ))
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(45))
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(16)
        .tcp_keepalive(Duration::from_secs(30))
        .build()?;
    Ok(client)
}

/// Redacts embedded URL credentials and sensitive query parameters (`token`, `sig`, `key`,
/// `auth`, `password`, `cookie`, `expires`, `x-amz-*`, etc.) before logging or persistence.
pub fn redact_url_for_log(raw_url: &str) -> String {
    let Ok(mut parsed) = Url::parse(raw_url.trim()) else {
        return redact_sensitive_text(raw_url);
    };

    if !parsed.username().is_empty() || parsed.password().is_some() {
        let _ = parsed.set_username("[redacted]");
        let _ = parsed.set_password(None);
    }

    if parsed.query().is_some() {
        let pairs: Vec<(String, String)> = parsed
            .query_pairs()
            .map(|(k, v)| {
                let lower_k = k.to_ascii_lowercase();
                let is_sensitive = SENSITIVE_QUERY_KEYS.iter().any(|&sk| {
                    lower_k == sk
                        || lower_k.contains("token")
                        || lower_k.contains("secret")
                        || lower_k.contains("sig")
                        || lower_k.contains("auth")
                });
                if is_sensitive {
                    (k.into_owned(), "[redacted]".to_string())
                } else {
                    (k.into_owned(), v.into_owned())
                }
            })
            .collect();
        parsed.query_pairs_mut().clear().extend_pairs(pairs);
    }

    parsed.to_string()
}

/// Redacts `tori_*` tokens, `Bearer ...` tokens, `Cookie:` / `Authorization:` header values,
/// and embedded/prefixed URLs (e.g. `url=https://user:pass@host?token=...`) from free-form text.
pub fn redact_sensitive_text(input: &str) -> String {
    const URL_SCHEMES: &[&str] = &[
        "https://", "http://", "rtmps://", "rtmp://", "rtsp://", "srt://", "mmsh://", "mms://",
    ];

    // 1. Redact bare or prefixed/quoted URLs within whitespace-separated slices
    let mut out = String::with_capacity(input.len());
    for (idx, token) in input.split(' ').enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        let lower = token.to_ascii_lowercase();
        let found = URL_SCHEMES
            .iter()
            .filter_map(|scheme| lower.find(scheme))
            .min();
        if let Some(start) = found {
            let prefix = &token[..start];
            let rest = &token[start..];
            let trimmed_end = rest.trim_end_matches(['"', '\'', ')', ',', ';']);
            let suffix = &rest[trimmed_end.len()..];
            out.push_str(prefix);
            out.push_str(&redact_url_for_log(trimmed_end));
            out.push_str(suffix);
        } else {
            out.push_str(token);
        }
    }

    // 2. Redact `tori_<token>` secrets
    let mut pass2 = String::with_capacity(out.len());
    let mut rem = out.as_str();
    while let Some(pos) = rem.find("tori_") {
        pass2.push_str(&rem[..pos]);
        pass2.push_str("tori_[redacted]");
        let after = &rem[pos + 5..];
        let skip: usize = after
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .map(char::len_utf8)
            .sum();
        rem = &after[skip..];
    }
    pass2.push_str(rem);

    // 3. Redact Bearer / Authorization / Cookie secrets
    let mut result = redact_marker_value(&pass2, "Bearer ");
    result = redact_marker_value(&result, "Authorization: ");
    result = redact_marker_value(&result, "Cookie: ");
    result = redact_marker_value(&result, "X-Tori-Token: ");
    result
}

fn redact_marker_value(text: &str, marker: &str) -> String {
    if !text.contains(marker) {
        return text.to_string();
    }
    text.split(marker)
        .enumerate()
        .map(|(i, part)| {
            if i == 0 {
                part.to_string()
            } else {
                let end = part
                    .find(|c: char| c.is_whitespace() || c == ',' || c == ';' || c == '"')
                    .unwrap_or(part.len());
                format!("[redacted]{}", &part[end..])
            }
        })
        .collect::<Vec<_>>()
        .join(marker)
}
