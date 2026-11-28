//! Server-sent events. Live events come from Redis pub/sub (or the in-process
//! bus); when Redis is not delivering, review streams fall back to DB polling.

use super::{repo_for, review_for};
use crate::{auth::Auth, error::ApiResult, events, state::AppState};
use axum::{
    extract::{Path, State},
    response::sse::{Event, KeepAlive, Sse},
};
use futures::Stream;
use serde_json::{json, Value};
use std::convert::Infallible;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use uuid::Uuid;

type SseStream = Sse<std::pin::Pin<Box<dyn Stream<Item = Result<Event, Infallible>> + Send>>>;

fn sse_from(rx: mpsc::Receiver<Event>) -> SseStream {
    let s = futures::StreamExt::map(ReceiverStream::new(rx), Ok::<_, Infallible>);
    Sse::new(Box::pin(s) as std::pin::Pin<Box<dyn Stream<Item = _> + Send>>).keep_alive(KeepAlive::default())
}

fn ev(name: &str, data: &Value) -> Event {
    Event::default().event(name).data(data.to_string())
}

fn is_terminal(v: &Value) -> bool {
    matches!(v.get("event").and_then(|e| e.as_str()), Some("completed") | Some("failed"))
}

pub async fn review_stream(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<SseStream> {
    let (review, _) = review_for(&state, &auth, id).await?;
    let (tx, rx) = mpsc::channel::<Event>(256);
    let snapshot = state.db.review_progress(id).await?;
    let _ = tx.send(ev("snapshot", &json!({"review": review, "progress": snapshot}))).await;
    let terminal = ["succeeded", "failed", "cancelled"];
    if terminal.contains(&review.status.as_str()) {
        let done = if review.status == "succeeded" {
            json!({"event": "completed", "summary": review.summary.clone().unwrap_or_default()})
        } else {
            json!({"event": "failed", "error": review.error.clone().unwrap_or_else(|| review.status.clone())})
        };
        let _ = tx.send(ev("progress", &done)).await;
        drop(tx);
        return Ok(sse_from(rx));
    }
    let (mut sub, redis_ok) = state.events.subscribe(vec![events::review_channel(id)]).await;
    let st = state.clone();
    tokio::spawn(async move {
        let mut poll = tokio::time::interval(Duration::from_secs(2));
        let mut last = Value::Null;
        loop {
            tokio::select! {
                m = sub.recv() => {
                    let Some(m) = m else { break };
                    let v: Value = serde_json::from_str(&m).unwrap_or(Value::Null);
                    if tx.send(ev("progress", &v)).await.is_err() || is_terminal(&v) { break; }
                }
                _ = poll.tick(), if !redis_ok => {
                    // Fallback: synthesize progress from the DB.
                    let Ok(p) = st.db.review_progress(id).await else { break };
                    if p != last {
                        last = p.clone();
                        let v = json!({"event": "progress", "done": p["done"], "total": p["total"]});
                        if tx.send(ev("progress", &v)).await.is_err() { break; }
                    }
                    let status = p["status"].as_str().unwrap_or("");
                    if ["succeeded", "failed", "cancelled"].contains(&status) {
                        let r = st.db.get_review(id).await.ok();
                        let v = if status == "succeeded" {
                            json!({"event": "completed", "summary": r.and_then(|r| r.summary).unwrap_or_default()})
                        } else {
                            json!({"event": "failed", "error": r.and_then(|r| r.error).unwrap_or_else(|| status.to_string())})
                        };
                        let _ = tx.send(ev("progress", &v)).await;
                        break;
                    }
                }
                _ = tx.closed() => break,
            }
        }
    });
    Ok(sse_from(rx))
}

async fn forward(channels: Vec<String>, state: AppState) -> SseStream {
    let (tx, rx) = mpsc::channel::<Event>(256);
    let (mut sub, redis_ok) = state.events.subscribe(channels).await;
    let _ = tx.send(ev("hello", &json!({"redis": redis_ok}))).await;
    tokio::spawn(async move {
        loop {
            tokio::select! {
                m = sub.recv() => {
                    let Some(m) = m else { break };
                    let v: Value = serde_json::from_str(&m).unwrap_or(Value::Null);
                    if tx.send(ev("progress", &v)).await.is_err() { break; }
                }
                _ = tx.closed() => break,
            }
        }
    });
    sse_from(rx)
}

pub async fn index_stream(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<SseStream> {
    repo_for(&state, &auth, id).await?;
    Ok(forward(vec![events::index_channel(id)], state).await)
}

pub async fn org_events(State(state): State<AppState>, auth: Auth) -> ApiResult<SseStream> {
    Ok(forward(vec![events::org_channel(auth.org_id())], state).await)
}
