//! Lightweight, bounded Token-Bucket Rate Limiter (Gate 38.8).
//!
//! Enforces per-client and per-endpoint request limits using monotonic clock timing (`Instant`).
//! When traffic exceeds capacity, returns an explicit `Retry-After` duration for HTTP 429 responses.
//!
//! Memory bounded: entries idle for longer than `idle_ttl` (default 60s) are automatically evicted.
//! Max cardinality: caps the map at `max_clients` to prevent memory exhaustion under burst attacks.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Configuration parameters for the token bucket rate limiter.
#[derive(Debug, Clone)]
pub struct RateLimitConfig {
    /// Maximum burst capacity of tokens in the bucket.
    pub capacity: f64,
    /// Refill rate in tokens per second.
    pub refill_rate: f64,
    /// Inactivity TTL before client entry is evicted from memory.
    pub idle_ttl: Duration,
    /// Maximum number of distinct client entries stored simultaneously.
    pub max_clients: usize,
}

impl Default for RateLimitConfig {
    fn default() -> Self {
        Self {
            capacity: 60.0,
            refill_rate: 10.0,
            idle_ttl: Duration::from_secs(60),
            max_clients: 5_000,
        }
    }
}

impl RateLimitConfig {
    /// High-throughput policy for discovery & ping polling endpoints (`/api/v1/ping`, `/api/v1/status`).
    pub fn discovery() -> Self {
        Self {
            capacity: 120.0,
            refill_rate: 20.0,
            idle_ttl: Duration::from_secs(60),
            max_clients: 5_000,
        }
    }

    /// Standard policy for regular downloads and pairing actions (`/api/v1/downloads`, `/api/v1/pair`).
    pub fn standard() -> Self {
        Self {
            capacity: 60.0,
            refill_rate: 10.0,
            idle_ttl: Duration::from_secs(60),
            max_clients: 5_000,
        }
    }

    /// Tighter policy for resource-intensive media extraction/resolve endpoints (`/api/v1/media/resolve`).
    pub fn media_resolve() -> Self {
        Self {
            capacity: 30.0,
            refill_rate: 5.0,
            idle_ttl: Duration::from_secs(60),
            max_clients: 5_000,
        }
    }
}

#[derive(Debug, Clone)]
struct TokenBucket {
    tokens: f64,
    last_refill: Instant,
    last_access: Instant,
}

impl TokenBucket {
    fn new(capacity: f64, now: Instant) -> Self {
        Self {
            tokens: capacity,
            last_refill: now,
            last_access: now,
        }
    }

    fn try_acquire(
        &mut self,
        capacity: f64,
        refill_rate: f64,
        cost: f64,
        now: Instant,
    ) -> Result<f64, Duration> {
        self.last_access = now;

        // Monotonic refill calculation
        let elapsed = now
            .saturating_duration_since(self.last_refill)
            .as_secs_f64();
        if elapsed > 0.0 {
            self.tokens = (self.tokens + elapsed * refill_rate).min(capacity);
            self.last_refill = now;
        }

        if self.tokens >= cost {
            self.tokens -= cost;
            Ok(self.tokens)
        } else {
            let missing = cost - self.tokens;
            let wait_secs = if refill_rate > 0.0 {
                (missing / refill_rate).ceil().max(1.0)
            } else {
                1.0
            };
            Err(Duration::from_secs_f64(wait_secs))
        }
    }
}

/// Thread-safe, bounded Token-Bucket Rate Limiter.
#[derive(Debug, Clone)]
pub struct TokenBucketLimiter {
    config: RateLimitConfig,
    buckets: Arc<Mutex<HashMap<String, TokenBucket>>>,
    last_cleanup: Arc<Mutex<Instant>>,
}

impl Default for TokenBucketLimiter {
    fn default() -> Self {
        Self::new(RateLimitConfig::default())
    }
}

impl TokenBucketLimiter {
    /// Creates a new rate limiter with the specified configuration.
    pub fn new(config: RateLimitConfig) -> Self {
        Self {
            config,
            buckets: Arc::new(Mutex::new(HashMap::new())),
            last_cleanup: Arc::new(Mutex::new(Instant::now())),
        }
    }

    /// Checks if a client request can proceed (cost = 1.0).
    ///
    /// Returns `Ok(())` if request is allowed.
    /// Returns `Err(retry_after_secs)` with recommended seconds to wait if rate-limited.
    pub fn check(&self, client_key: &str) -> Result<(), u64> {
        self.check_at(client_key, 1.0, Instant::now())
    }

    /// Checks if a request with a specific token cost can proceed.
    pub fn check_cost(&self, client_key: &str, cost: f64) -> Result<(), u64> {
        self.check_at(client_key, cost, Instant::now())
    }

    /// Internal method allowing deterministic test time injection.
    pub fn check_at(&self, client_key: &str, cost: f64, now: Instant) -> Result<(), u64> {
        let mut buckets = self.buckets.lock().unwrap();

        // Periodic cleanup of idle entries every 10 seconds or when map exceeds 80% capacity
        {
            let mut last_clean = self.last_cleanup.lock().unwrap();
            let should_clean = now.saturating_duration_since(*last_clean) > Duration::from_secs(10)
                || buckets.len() >= self.config.max_clients * 4 / 5;

            if should_clean {
                let ttl = self.config.idle_ttl;
                buckets.retain(|_, b| now.saturating_duration_since(b.last_access) < ttl);
                *last_clean = now;

                // Hard eviction if still over capacity
                if buckets.len() >= self.config.max_clients {
                    buckets.clear();
                }
            }
        }

        let cap = self.config.capacity;
        let refill = self.config.refill_rate;

        let bucket = buckets
            .entry(client_key.to_string())
            .or_insert_with(|| TokenBucket::new(cap, now));

        match bucket.try_acquire(cap, refill, cost, now) {
            Ok(_) => Ok(()),
            Err(wait) => Err(wait.as_secs().max(1)),
        }
    }

    /// Returns remaining tokens for a given client key.
    pub fn remaining_tokens(&self, client_key: &str) -> f64 {
        let buckets = self.buckets.lock().unwrap();
        buckets
            .get(client_key)
            .map(|b| b.tokens)
            .unwrap_or(self.config.capacity)
    }

    /// Returns the number of currently tracked active clients.
    pub fn active_client_count(&self) -> usize {
        let buckets = self.buckets.lock().unwrap();
        buckets.len()
    }

    /// Resets all tracked buckets (for test isolation or service reload).
    pub fn reset(&self) {
        let mut buckets = self.buckets.lock().unwrap();
        buckets.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rate_01_requests_under_limit_succeed() {
        let limiter = TokenBucketLimiter::new(RateLimitConfig {
            capacity: 5.0,
            refill_rate: 1.0,
            idle_ttl: Duration::from_secs(60),
            max_clients: 100,
        });

        for _ in 0..5 {
            assert!(limiter.check("client_a").is_ok());
        }
    }

    #[test]
    fn test_rate_02_burst_capacity_enforced() {
        let limiter = TokenBucketLimiter::new(RateLimitConfig {
            capacity: 3.0,
            refill_rate: 0.1,
            idle_ttl: Duration::from_secs(60),
            max_clients: 100,
        });

        assert!(limiter.check("client_b").is_ok());
        assert!(limiter.check("client_b").is_ok());
        assert!(limiter.check("client_b").is_ok());

        // 4th request must fail with 429 retry-after
        let err = limiter.check("client_b");
        assert!(err.is_err());
        assert!(err.unwrap_err() >= 1);
    }

    #[test]
    fn test_rate_03_excess_request_receives_retry_after() {
        let limiter = TokenBucketLimiter::new(RateLimitConfig {
            capacity: 1.0,
            refill_rate: 1.0,
            idle_ttl: Duration::from_secs(60),
            max_clients: 100,
        });

        let start = Instant::now();
        assert!(limiter.check_at("client_c", 1.0, start).is_ok());
        let res = limiter.check_at("client_c", 1.0, start);
        assert_eq!(res, Err(1));
    }

    #[test]
    fn test_rate_05_token_refill_works() {
        let limiter = TokenBucketLimiter::new(RateLimitConfig {
            capacity: 2.0,
            refill_rate: 1.0, // 1 token per second
            idle_ttl: Duration::from_secs(60),
            max_clients: 100,
        });

        let t0 = Instant::now();
        assert!(limiter.check_at("client_d", 2.0, t0).is_ok());
        assert!(limiter.check_at("client_d", 1.0, t0).is_err());

        // Advance 1 second: 1 token refilled
        let t1 = t0 + Duration::from_secs(1);
        assert!(limiter.check_at("client_d", 1.0, t1).is_ok());
    }

    #[test]
    fn test_rate_07_client_state_cardinality_bounded() {
        let limiter = TokenBucketLimiter::new(RateLimitConfig {
            capacity: 10.0,
            refill_rate: 1.0,
            idle_ttl: Duration::from_millis(50),
            max_clients: 5,
        });

        let t0 = Instant::now();
        for i in 0..5 {
            let _ = limiter.check_at(&format!("client_{}", i), 1.0, t0);
        }
        assert_eq!(limiter.active_client_count(), 5);

        // Advance past idle TTL (100ms)
        let t1 = t0 + Duration::from_millis(100);
        let _ = limiter.check_at("client_new", 1.0, t1);
        // Stale entries evicted
        assert!(limiter.active_client_count() <= 2);
    }
}
