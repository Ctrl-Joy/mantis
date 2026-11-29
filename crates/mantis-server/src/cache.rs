//! Redis-backed cache and cross-process locks. Postgres stays the source of
//! truth: everything here is an optimisation or a coordination aid, and every
//! operation degrades gracefully when Redis is absent or down (cache misses,
//! in-process locks).
//!
//! * `get_json` / `set_json` — JSON values with a TTL under `mantis:cache:*`.
//! * [`Cache::lock`] — a lease (`SET key token NX PX ttl`, released with a
//!   compare-and-delete script) under `mantis:lock:*`, so separate worker
//!   processes never run the same critical section (e.g. `git fetch` into one
//!   bare clone) at once. An in-process mutex per key backs it up, so locking
//!   also works in all-in-one mode without Redis.

use serde::{de::DeserializeOwned, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, OwnedMutexGuard};

const OP_TIMEOUT: Duration = Duration::from_millis(500);
const CACHE_PREFIX: &str = "mantis:cache:";
const LOCK_PREFIX: &str = "mantis:lock:";
/// Largest value written to the cache.
const MAX_VALUE_BYTES: usize = 512 * 1024;

const RELEASE_SCRIPT: &str = "if redis.call('GET', KEYS[1]) == ARGV[1] then return redis.call('DEL', KEYS[1]) else return 0 end";

/// Short stable digest for cache keys built from free text.
pub fn digest(s: &str) -> String {
    hex::encode(&Sha256::digest(s.as_bytes())[..12])
}

#[derive(Clone)]
pub struct Cache(Arc<Inner>);

struct Inner {
    client: Option<redis::Client>,
    conn: Mutex<Option<redis::aio::ConnectionManager>>,
    up: AtomicBool,
    local_locks: std::sync::Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl std::fmt::Debug for Cache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cache").field("redis_up", &self.0.up.load(Ordering::Relaxed)).finish()
    }
}

/// Held lock; released on drop (Redis lease released in the background).
pub struct LockGuard {
    cache: Cache,
    key: String,
    token: Option<String>,
    _local: OwnedMutexGuard<()>,
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        if let Some(token) = self.token.take() {
            let (cache, key) = (self.cache.clone(), self.key.clone());
            if let Ok(rt) = tokio::runtime::Handle::try_current() {
                rt.spawn(async move { cache.release(&key, &token).await });
            }
        }
    }
}

impl Cache {
    pub async fn new(redis_url: Option<&str>) -> Self {
        let client = redis_url.and_then(|u| redis::Client::open(u).ok());
        let cache = Self(Arc::new(Inner {
            client,
            conn: Mutex::new(None),
            up: AtomicBool::new(false),
            local_locks: std::sync::Mutex::new(HashMap::new()),
        }));
        cache.conn().await;
        cache
    }

    /// A cache that never talks to Redis (tests, Redis not configured).
    pub fn disabled() -> Self {
        Self(Arc::new(Inner { client: None, conn: Mutex::new(None), up: AtomicBool::new(false), local_locks: Default::default() }))
    }

    pub fn redis_up(&self) -> bool {
        self.0.up.load(Ordering::Relaxed)
    }

    async fn conn(&self) -> Option<redis::aio::ConnectionManager> {
        let client = self.0.client.as_ref()?;
        let mut guard = self.0.conn.lock().await;
        if let Some(c) = guard.as_ref() {
            return Some(c.clone());
        }
        match tokio::time::timeout(Duration::from_secs(2), redis::aio::ConnectionManager::new(client.clone())).await {
            Ok(Ok(c)) => {
                self.0.up.store(true, Ordering::Relaxed);
                *guard = Some(c.clone());
                Some(c)
            }
            _ => {
                self.0.up.store(false, Ordering::Relaxed);
                None
            }
        }
    }

    async fn run<T: redis::FromRedisValue>(&self, cmd: redis::Cmd) -> Option<T> {
        let mut c = self.conn().await?;
        match tokio::time::timeout(OP_TIMEOUT, cmd.query_async::<T>(&mut c)).await {
            Ok(Ok(v)) => {
                self.0.up.store(true, Ordering::Relaxed);
                Some(v)
            }
            Ok(Err(e)) => {
                tracing::debug!(error = %e, "redis command failed");
                None
            }
            Err(_) => {
                self.0.up.store(false, Ordering::Relaxed);
                None
            }
        }
    }

    pub async fn get_json<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        let raw: Option<String> = self.run(redis::cmd("GET").arg(format!("{CACHE_PREFIX}{key}")).clone()).await?;
        serde_json::from_str(&raw?).ok()
    }

    pub async fn set_json<T: Serialize>(&self, key: &str, value: &T, ttl: Duration) {
        let Ok(text) = serde_json::to_string(value) else { return };
        if text.len() > MAX_VALUE_BYTES || self.0.client.is_none() {
            return;
        }
        let ms = ttl.as_millis().max(1) as u64;
        let _: Option<String> = self.run(redis::cmd("SET").arg(format!("{CACHE_PREFIX}{key}")).arg(text).arg("PX").arg(ms).clone()).await;
    }

    pub async fn delete(&self, key: &str) {
        let _: Option<i64> = self.run(redis::cmd("DEL").arg(format!("{CACHE_PREFIX}{key}")).clone()).await;
    }

    fn local_lock(&self, key: &str) -> Arc<Mutex<()>> {
        let mut m = self.0.local_locks.lock().unwrap_or_else(|p| p.into_inner());
        m.entry(key.to_string()).or_default().clone()
    }

    /// Acquire `name` for up to `ttl` (the lease expires if the holder dies),
    /// waiting at most `wait`. Returns `None` on timeout. Without Redis only
    /// the in-process lock applies.
    pub async fn lock(&self, name: &str, ttl: Duration, wait: Duration) -> Option<LockGuard> {
        let deadline = tokio::time::Instant::now() + wait;
        let local = tokio::time::timeout_at(deadline, self.local_lock(name).lock_owned()).await.ok()?;
        let key = format!("{LOCK_PREFIX}{name}");
        if self.0.client.is_none() || self.conn().await.is_none() {
            return Some(LockGuard { cache: self.clone(), key, token: None, _local: local });
        }
        let token = uuid::Uuid::new_v4().to_string();
        let mut backoff = Duration::from_millis(25);
        loop {
            let set: Option<Option<String>> = self
                .run(redis::cmd("SET").arg(&key).arg(&token).arg("NX").arg("PX").arg(ttl.as_millis().max(1) as u64).clone())
                .await;
            match set {
                Some(Some(_)) => return Some(LockGuard { cache: self.clone(), key, token: Some(token), _local: local }),
                // Redis went away mid-acquire: the in-process lock still holds.
                None if !self.redis_up() => return Some(LockGuard { cache: self.clone(), key, token: None, _local: local }),
                _ => {}
            }
            if tokio::time::Instant::now() + backoff > deadline {
                return None;
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_millis(500));
        }
    }

    async fn release(&self, key: &str, token: &str) {
        let _: Option<i64> = self.run(redis::cmd("EVAL").arg(RELEASE_SCRIPT).arg(1).arg(key).arg(token).clone()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn redis_url() -> Option<String> {
        std::env::var("MANTIS_TEST_REDIS_URL").ok().or_else(|| Some("redis://127.0.0.1:6379".into()))
    }

    #[tokio::test]
    async fn disabled_cache_misses_and_still_locks() {
        let c = Cache::disabled();
        c.set_json("k", &1, Duration::from_secs(5)).await;
        assert_eq!(c.get_json::<i32>("k").await, None);
        let g = c.lock("x", Duration::from_secs(5), Duration::from_millis(50)).await.expect("first");
        assert!(c.lock("x", Duration::from_secs(5), Duration::from_millis(50)).await.is_none(), "held in-process");
        drop(g);
        assert!(c.lock("x", Duration::from_secs(5), Duration::from_millis(50)).await.is_some());
    }

    #[tokio::test]
    async fn redis_round_trip_ttl_and_cross_instance_lock() {
        let a = Cache::new(redis_url().as_deref()).await;
        if !a.redis_up() {
            eprintln!("redis not reachable; skipping");
            return;
        }
        let key = format!("test:{}", uuid::Uuid::new_v4());
        a.set_json(&key, &vec![1.5f32, 2.0], Duration::from_secs(30)).await;
        assert_eq!(a.get_json::<Vec<f32>>(&key).await, Some(vec![1.5, 2.0]));
        a.delete(&key).await;
        assert_eq!(a.get_json::<Vec<f32>>(&key).await, None);
        a.set_json(&key, &1, Duration::from_millis(50)).await;
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert_eq!(a.get_json::<i32>(&key).await, None, "expired");

        // Two instances = two processes: the Redis lease excludes the second.
        let b = Cache::new(redis_url().as_deref()).await;
        let name = format!("test-lock:{}", uuid::Uuid::new_v4());
        let g = a.lock(&name, Duration::from_secs(10), Duration::from_millis(100)).await.expect("a acquires");
        assert!(b.lock(&name, Duration::from_secs(10), Duration::from_millis(150)).await.is_none(), "b must wait");
        drop(g);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(b.lock(&name, Duration::from_secs(10), Duration::from_secs(1)).await.is_some(), "released");
        // A lease expires if its holder dies without releasing it.
        let name2 = format!("test-lease:{}", uuid::Uuid::new_v4());
        let g = a.lock(&name2, Duration::from_millis(100), Duration::from_millis(50)).await.unwrap();
        std::mem::forget(g);
        assert!(b.lock(&name2, Duration::from_secs(5), Duration::from_secs(1)).await.is_some(), "lease expired");
    }
}
