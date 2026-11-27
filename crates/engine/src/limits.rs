//! Limits shared by every transfer (plan B8): one token bucket for `speed_limit_bps` and a
//! connection count per host for `max_connections_per_host`. Both change while transfers run.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::time::Instant;
use url::Url;

/// One token bucket for every connection: `rate` bytes per second, 0 for no limit.
///
/// Callers take what they are about to read at once, which may leave the bucket in debt,
/// then sleep until the bucket would be back at zero. Waiting callers queue in order and the
/// total never runs ahead of the rate; an idle bucket saves at most one second's worth.
#[derive(Debug)]
pub struct SpeedLimit {
    bucket: Mutex<Bucket>,
}

#[derive(Debug)]
struct Bucket {
    rate: u64,
    tokens: f64,
    updated: Instant,
}

impl Bucket {
    fn refill(&mut self, now: Instant) {
        let elapsed = now.saturating_duration_since(self.updated).as_secs_f64();
        self.updated = now;
        if self.rate > 0 {
            let capacity = self.rate as f64;
            self.tokens = (self.tokens + elapsed * capacity).min(capacity);
        }
    }

    fn take(&mut self, bytes: u64, now: Instant) -> Option<Duration> {
        if self.rate == 0 {
            return None;
        }
        self.refill(now);
        self.tokens -= bytes as f64;
        (self.tokens < 0.0).then(|| {
            Duration::try_from_secs_f64(-self.tokens / self.rate as f64).unwrap_or(Duration::MAX)
        })
    }
}

impl SpeedLimit {
    pub fn new(rate: u64) -> Self {
        Self {
            bucket: Mutex::new(Bucket {
                rate,
                tokens: 0.0,
                updated: Instant::now(),
            }),
        }
    }

    pub fn rate(&self) -> u64 {
        lock(&self.bucket).rate
    }

    /// A new rate for the next [`acquire`](Self::acquire); callers already asleep keep their
    /// wait.
    pub fn set_rate(&self, rate: u64) {
        let mut bucket = lock(&self.bucket);
        bucket.refill(Instant::now());
        if bucket.rate == 0 || rate == 0 {
            bucket.tokens = 0.0;
        }
        bucket.rate = rate;
        bucket.tokens = bucket.tokens.min(rate as f64);
    }

    /// Waits until `bytes` more fit within the rate.
    pub async fn acquire(&self, bytes: u64) {
        let wait = lock(&self.bucket).take(bytes, Instant::now());
        if let Some(wait) = wait {
            tokio::time::sleep(wait).await;
        }
    }
}

/// Connections open to each host (`host:port`), at most `cap` each. Lowering the cap closes
/// nothing: it only holds back new connections until enough have ended.
#[derive(Debug)]
pub struct HostLimits {
    state: Mutex<HostState>,
    freed: Notify,
}

#[derive(Debug)]
struct HostState {
    cap: u32,
    used: HashMap<String, u32>,
}

impl HostLimits {
    pub fn new(cap: u32) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(HostState {
                cap,
                used: HashMap::new(),
            }),
            freed: Notify::new(),
        })
    }

    pub fn set_cap(&self, cap: u32) {
        lock(&self.state).cap = cap;
        self.freed.notify_waiters();
    }

    /// A slot on `host` if one is free now.
    pub fn try_acquire(self: &Arc<Self>, host: &str) -> Option<HostPermit> {
        let mut state = lock(&self.state);
        let used = state.used.get(host).copied().unwrap_or(0);
        if used >= state.cap {
            return None;
        }
        state.used.insert(host.to_owned(), used + 1);
        Some(HostPermit {
            limits: Arc::clone(self),
            host: host.to_owned(),
        })
    }

    /// Waits for a slot on `host`.
    pub async fn acquire(self: &Arc<Self>, host: &str) -> HostPermit {
        loop {
            let mut freed = std::pin::pin!(self.freed.notified());
            // Registered before the check, so a slot freed in between still wakes us.
            freed.as_mut().enable();
            if let Some(permit) = self.try_acquire(host) {
                return permit;
            }
            freed.await;
        }
    }

    pub fn in_use(&self, host: &str) -> u32 {
        lock(&self.state).used.get(host).copied().unwrap_or(0)
    }

    /// Slots on `host` a new connection could take now.
    pub fn free(&self, host: &str) -> u32 {
        let state = lock(&self.state);
        let used = state.used.get(host).copied().unwrap_or(0);
        state.cap.saturating_sub(used)
    }

    fn release(&self, host: &str) {
        let mut state = lock(&self.state);
        if let Some(used) = state.used.get_mut(host) {
            *used = used.saturating_sub(1);
            if *used == 0 {
                state.used.remove(host);
            }
        }
        drop(state);
        self.freed.notify_waiters();
    }
}

/// One connection slot on a host, given back when dropped.
#[derive(Debug)]
pub struct HostPermit {
    limits: Arc<HostLimits>,
    host: String,
}

impl HostPermit {
    pub fn host(&self) -> &str {
        &self.host
    }
}

impl Drop for HostPermit {
    fn drop(&mut self) {
        self.limits.release(&self.host);
    }
}

/// The key the host limit counts by: lowercase host and port, default port filled in.
pub fn host_key(url: &Url) -> String {
    format!(
        "{}:{}",
        url.host_str().unwrap_or_default(),
        url.port_or_known_default().unwrap_or(0)
    )
}

/// The state behind these locks is plain numbers, still consistent after a panic elsewhere.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::time::Instant;

    const MIB: u64 = 1024 * 1024;

    #[tokio::test(start_paused = true)]
    async fn an_unlimited_bucket_never_waits() {
        let limit = SpeedLimit::new(0);
        let start = Instant::now();
        for _ in 0..100 {
            limit.acquire(10 * MIB).await;
        }
        assert_eq!(start.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn two_consumers_share_the_rate() {
        let limit = Arc::new(SpeedLimit::new(MIB));
        let start = Instant::now();
        let consume = |limit: Arc<SpeedLimit>| async move {
            for _ in 0..40 {
                limit.acquire(64 * 1024).await;
            }
        };
        tokio::join!(consume(Arc::clone(&limit)), consume(Arc::clone(&limit)));
        // 5 MiB in total at 1 MiB/s.
        let took = start.elapsed().as_millis();
        assert!((4900..=5100).contains(&took), "{took} ms");
    }

    #[tokio::test(start_paused = true)]
    async fn a_rate_change_applies_to_the_next_acquire() {
        let limit = SpeedLimit::new(MIB);
        let start = Instant::now();
        limit.acquire(MIB).await;
        limit.set_rate(2 * MIB);
        limit.acquire(2 * MIB).await;
        let took = start.elapsed().as_millis();
        assert!((1990..=2010).contains(&took), "{took} ms");
        limit.set_rate(0);
        let before = Instant::now();
        limit.acquire(100 * MIB).await;
        assert_eq!(before.elapsed(), Duration::ZERO);
    }

    #[tokio::test]
    async fn the_host_cap_blocks_the_ninth_connection() {
        let limits = HostLimits::new(8);
        let mut permits: Vec<_> = (0..8)
            .map(|_| limits.try_acquire("example.org:443").unwrap())
            .collect();
        assert!(limits.try_acquire("example.org:443").is_none());
        assert!(
            limits.try_acquire("other.example:443").is_some(),
            "each host has its own slots"
        );
        let waiter = tokio::spawn({
            let limits = Arc::clone(&limits);
            async move { limits.acquire("example.org:443").await }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!waiter.is_finished());
        drop(permits.pop());
        let ninth = tokio::time::timeout(Duration::from_secs(5), waiter)
            .await
            .expect("a freed slot wakes the waiter")
            .unwrap();
        assert_eq!(limits.in_use("example.org:443"), 8);
        drop(ninth);
        drop(permits);
        assert_eq!(limits.in_use("example.org:443"), 0);
    }

    #[test]
    fn lowering_the_cap_keeps_open_connections() {
        let limits = HostLimits::new(8);
        let open: Vec<_> = (0..6)
            .map(|_| limits.try_acquire("h:80").unwrap())
            .collect();
        limits.set_cap(2);
        assert_eq!(limits.in_use("h:80"), 6, "nothing is cut");
        assert!(limits.try_acquire("h:80").is_none());
        assert_eq!(limits.free("h:80"), 0);
        drop(open);
        let _two: Vec<_> = (0..2)
            .map(|_| limits.try_acquire("h:80").unwrap())
            .collect();
        assert!(limits.try_acquire("h:80").is_none());
        limits.set_cap(3);
        assert!(
            limits.try_acquire("h:80").is_some(),
            "raising the cap frees a slot at once"
        );
    }

    #[test]
    fn host_keys_include_the_port() {
        let url = url::Url::parse("https://Example.org/a.zip").unwrap();
        assert_eq!(host_key(&url), "example.org:443");
        let custom = url::Url::parse("http://127.0.0.1:8080/a.zip").unwrap();
        assert_eq!(host_key(&custom), "127.0.0.1:8080");
    }
}
