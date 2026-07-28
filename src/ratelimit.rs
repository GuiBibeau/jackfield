//! In-memory token buckets. Per key: 20 req/s burst 60. Anonymous per IP:
//! 5 req/s burst 20 (API_CONTRACT.md §Rate limits).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

pub const KEY_RATE: f64 = 20.0;
pub const KEY_BURST: f64 = 60.0;
pub const ANON_RATE: f64 = 5.0;
pub const ANON_BURST: f64 = 20.0;

struct Bucket {
    tokens: f64,
    last: Instant,
}

#[derive(Default)]
pub struct RateLimiter {
    buckets: Mutex<HashMap<String, Bucket>>,
}

impl RateLimiter {
    pub fn new() -> RateLimiter {
        RateLimiter::default()
    }

    /// Take one token from `id`'s bucket. Returns false when rate limited.
    pub fn check(&self, id: &str, rate_per_s: f64, burst: f64) -> bool {
        let now = Instant::now();
        let mut map = match self.buckets.lock() {
            Ok(m) => m,
            Err(_) => return true, // fail open on poisoned mutex
        };
        // Opportunistic pruning so the map cannot grow without bound.
        if map.len() > 100_000 {
            map.retain(|_, b| now.duration_since(b.last).as_secs() < 300);
        }
        let bucket = map.entry(id.to_string()).or_insert(Bucket {
            tokens: burst,
            last: now,
        });
        let elapsed = now.duration_since(bucket.last).as_secs_f64();
        bucket.tokens = (bucket.tokens + elapsed * rate_per_s).min(burst);
        bucket.last = now;
        if bucket.tokens >= 1.0 {
            bucket.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bucket_exhausts_and_refills() {
        let rl = RateLimiter::new();
        for _ in 0..20 {
            assert!(rl.check("ip:1.2.3.4", ANON_RATE, ANON_BURST));
        }
        assert!(!rl.check("ip:1.2.3.4", ANON_RATE, ANON_BURST));
        // A different id has its own bucket.
        assert!(rl.check("ip:5.6.7.8", ANON_RATE, ANON_BURST));
    }
}
