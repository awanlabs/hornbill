//! Fixed-window limit on failed logins, per key (email and IP). In memory:
//! assumes a single API replica (the same assumption as uploads).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub struct LoginLimiter {
    max_failures: u32,
    window: Duration,
    entries: Mutex<HashMap<String, (Instant, u32)>>,
}

impl Default for LoginLimiter {
    /// 10 failures per 15 minutes.
    fn default() -> Self {
        Self::new(10, Duration::from_secs(15 * 60))
    }
}

impl LoginLimiter {
    #[must_use]
    pub fn new(max_failures: u32, window: Duration) -> Self {
        Self {
            max_failures,
            window,
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// `Err(retry_after)` if `key` is locked out.
    pub fn check(&self, key: &str, now: Instant) -> Result<(), Duration> {
        let entries = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match entries.get(key) {
            Some(&(start, count)) if count >= self.max_failures => {
                let elapsed = now.saturating_duration_since(start);
                if elapsed < self.window {
                    Err(self.window - elapsed)
                } else {
                    Ok(())
                }
            }
            _ => Ok(()),
        }
    }

    pub fn record_failure(&self, key: &str, now: Instant) {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = entries.entry(key.to_owned()).or_insert((now, 0));
        if now.saturating_duration_since(entry.0) >= self.window {
            *entry = (now, 0);
        }
        entry.1 += 1;
        // Keep memory bounded: drop expired windows occasionally.
        if entries.len() > 10_000 {
            let window = self.window;
            entries.retain(|_, (start, _)| now.saturating_duration_since(*start) < window);
        }
    }

    pub fn reset(&self, key: &str) {
        self.entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locks_out_after_max_failures_until_the_window_passes() {
        let limiter = LoginLimiter::new(3, Duration::from_secs(60));
        let t0 = Instant::now();
        for _ in 0..3 {
            assert!(limiter.check("a@b", t0).is_ok());
            limiter.record_failure("a@b", t0);
        }
        let retry = limiter
            .check("a@b", t0 + Duration::from_secs(10))
            .unwrap_err();
        assert_eq!(retry, Duration::from_secs(50));
        assert!(limiter.check("other@b", t0).is_ok(), "per key");
        assert!(
            limiter.check("a@b", t0 + Duration::from_secs(61)).is_ok(),
            "window passed"
        );
    }

    #[test]
    fn success_resets_and_new_window_starts_fresh() {
        let limiter = LoginLimiter::new(2, Duration::from_secs(60));
        let t0 = Instant::now();
        limiter.record_failure("k", t0);
        limiter.reset("k");
        limiter.record_failure("k", t0);
        assert!(
            limiter.check("k", t0).is_ok(),
            "only one failure since reset"
        );
        limiter.record_failure("k", t0 + Duration::from_secs(120));
        assert!(
            limiter.check("k", t0 + Duration::from_secs(120)).is_ok(),
            "old window expired"
        );
    }
}
