//! Progress fan-out. Publishers send `ProgressEvent`s to Redis pub/sub
//! channels (`mantis:review:<id>`, `mantis:index:<repo>`, `mantis:events:<org>`).
//! When Redis is unavailable the event goes to an in-process broadcast
//! instead (works in all-in-one mode), and SSE handlers additionally poll the DB.

use futures::StreamExt;
use mantis_core::ProgressEvent;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, Mutex};
use uuid::Uuid;

pub fn review_channel(id: Uuid) -> String {
    format!("mantis:review:{id}")
}
pub fn index_channel(repo: Uuid) -> String {
    format!("mantis:index:{repo}")
}
pub fn org_channel(org: Uuid) -> String {
    format!("mantis:events:{org}")
}

pub struct EventBus {
    client: Option<redis::Client>,
    conn: Mutex<Option<redis::aio::ConnectionManager>>,
    redis_up: AtomicBool,
    local: broadcast::Sender<(String, String)>,
}

impl std::fmt::Debug for EventBus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventBus").field("redis_up", &self.redis_up.load(Ordering::Relaxed)).finish()
    }
}

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

impl EventBus {
    pub async fn new(redis_url: Option<&str>) -> Self {
        let (local, _) = broadcast::channel(1024);
        let client = redis_url.and_then(|u| match redis::Client::open(u) {
            Ok(c) => Some(c),
            Err(e) => {
                tracing::warn!(error = %e, "invalid REDIS_URL; progress events stay in-process");
                None
            }
        });
        let bus = Self { client, conn: Mutex::new(None), redis_up: AtomicBool::new(false), local };
        bus.ensure_conn().await;
        bus
    }

    pub fn redis_configured(&self) -> bool {
        self.client.is_some()
    }

    pub fn redis_up(&self) -> bool {
        self.redis_up.load(Ordering::Relaxed)
    }

    async fn ensure_conn(&self) -> Option<redis::aio::ConnectionManager> {
        let client = self.client.as_ref()?;
        let mut guard = self.conn.lock().await;
        if let Some(c) = guard.as_ref() {
            return Some(c.clone());
        }
        match tokio::time::timeout(CONNECT_TIMEOUT, redis::aio::ConnectionManager::new(client.clone())).await {
            Ok(Ok(c)) => {
                self.redis_up.store(true, Ordering::Relaxed);
                *guard = Some(c.clone());
                Some(c)
            }
            Ok(Err(e)) => {
                self.redis_up.store(false, Ordering::Relaxed);
                tracing::warn!(error = %e, "redis unavailable; falling back to in-process events + DB polling");
                None
            }
            Err(_) => {
                self.redis_up.store(false, Ordering::Relaxed);
                tracing::warn!("redis connect timed out; falling back to in-process events + DB polling");
                None
            }
        }
    }

    /// Health probe (PING).
    pub async fn ping(&self) -> bool {
        let Some(mut c) = self.ensure_conn().await else { return false };
        let ok = matches!(
            tokio::time::timeout(CONNECT_TIMEOUT, redis::cmd("PING").query_async::<String>(&mut c)).await,
            Ok(Ok(_))
        );
        self.redis_up.store(ok, Ordering::Relaxed);
        ok
    }

    /// Publish a raw JSON message on a channel.
    pub async fn publish_raw(&self, channel: &str, msg: &Value) {
        let text = msg.to_string();
        if let Some(mut c) = self.ensure_conn().await {
            let r = tokio::time::timeout(
                CONNECT_TIMEOUT,
                redis::cmd("PUBLISH").arg(channel).arg(&text).query_async::<i64>(&mut c),
            )
            .await;
            if matches!(r, Ok(Ok(_))) {
                self.redis_up.store(true, Ordering::Relaxed);
                return;
            }
            self.redis_up.store(false, Ordering::Relaxed);
            tracing::debug!(channel, "redis publish failed; using in-process broadcast");
        }
        let _ = self.local.send((channel.to_string(), text));
    }

    /// Publish a progress event to a resource channel and an envelope to the org channel.
    pub async fn publish(&self, channel: &str, org: Option<Uuid>, kind: &str, id: Uuid, ev: &ProgressEvent) {
        let ev_json = serde_json::to_value(ev).unwrap_or(Value::Null);
        self.publish_raw(channel, &ev_json).await;
        if let Some(org) = org {
            // Global stream: ProgressEvent fields + kind + the resource id.
            let mut g = ev_json.clone();
            if let Value::Object(m) = &mut g {
                m.insert("kind".into(), json!(kind));
                let key = if kind == "review" { "review_id" } else { "repo_id" };
                m.insert(key.into(), json!(id));
            }
            self.publish_raw(&org_channel(org), &g).await;
        }
    }

    /// Subscribe to channels. Returns a receiver of raw JSON payloads and whether
    /// Redis is delivering (if false, callers should also poll the DB).
    pub async fn subscribe(&self, channels: Vec<String>) -> (mpsc::Receiver<String>, bool) {
        let (tx, rx) = mpsc::channel::<String>(256);
        // In-process events (all-in-one, or Redis down at publish time).
        let mut local = self.local.subscribe();
        let ltx = tx.clone();
        let lchannels = channels.clone();
        tokio::spawn(async move {
            loop {
                match local.recv().await {
                    Ok((ch, msg)) if lchannels.contains(&ch) => {
                        if ltx.send(msg).await.is_err() {
                            break;
                        }
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
                if ltx.is_closed() {
                    break;
                }
            }
        });

        let mut redis_ok = false;
        if let Some(client) = &self.client {
            if let Ok(Ok(mut ps)) = tokio::time::timeout(CONNECT_TIMEOUT, client.get_async_pubsub()).await {
                let mut all = true;
                for ch in &channels {
                    if ps.subscribe(ch).await.is_err() {
                        all = false;
                    }
                }
                if all {
                    redis_ok = true;
                    let rtx = tx.clone();
                    tokio::spawn(async move {
                        let mut stream = ps.into_on_message();
                        loop {
                            tokio::select! {
                                m = stream.next() => match m {
                                    Some(m) => {
                                        if let Ok(p) = m.get_payload::<String>() {
                                            if rtx.send(p).await.is_err() { break; }
                                        }
                                    }
                                    None => break,
                                },
                                _ = rtx.closed() => break,
                            }
                        }
                    });
                }
            }
        }
        if redis_ok {
            self.redis_up.store(true, Ordering::Relaxed);
        }
        (rx, redis_ok)
    }
}
