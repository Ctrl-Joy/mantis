//! "Ask MANTIS" API: questions about a repository (or one of its pull requests).
//!
//! `POST /repos/:id/chat` stores the question and a pending answer, returns at
//! once, and fills the answer in the background (so a slow model never hits the
//! request timeout); the client polls `GET /chat/threads/:id`.

use super::{pr_for, repo_for};
use crate::{
    auth::{Auth, Role},
    chat,
    error::{ApiError, ApiResult, JsonBody, Q},
    state::AppState,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use mantis_db::{PullRequestRow, RepoRow};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;
use validator::Validate;

/// A pending answer older than this was interrupted (e.g. by a restart).
const STALE_ANSWER_MINUTES: i64 = 5;

#[derive(Deserialize, Validate)]
pub struct AskBody {
    #[validate(length(min = 2, max = 2000))]
    question: String,
    thread_id: Option<Uuid>,
    pr_id: Option<Uuid>,
}

pub async fn ask(
    State(state): State<AppState>,
    auth: Auth,
    Path(repo_id): Path<Uuid>,
    JsonBody(b): JsonBody<AskBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require(Role::Member)?;
    let repo = repo_for(&state, &auth, repo_id).await?;
    let question = b.question.trim().to_string();
    if question.chars().count() < 2 {
        return Err(ApiError::invalid("ask a question"));
    }
    // Validate the target before counting the question against the limits.
    let existing = match b.thread_id {
        Some(id) => {
            let t = state.db.get_chat_thread(id).await?;
            if t.org_id != auth.org_id() || t.repo_id != repo.id {
                return Err(ApiError::not_found(format!("chat thread {id}")));
            }
            Some(t)
        }
        None => None,
    };
    let pr_id = match (&existing, b.pr_id) {
        (None, Some(id)) => {
            let (pr, r) = pr_for(&state, &auth, id).await?;
            if r.id != repo.id {
                return Err(ApiError::invalid("that pull request belongs to another repository"));
            }
            Some(pr.id)
        }
        _ => None,
    };
    let created = existing.is_none();
    let thread = match existing {
        Some(t) => t,
        None => state.db.create_chat_thread(auth.org_id(), repo.id, pr_id, Some(auth.user.id), "dashboard", &question).await?,
    };
    let pr = match thread.pr_id {
        Some(id) => Some(state.db.get_pull_request(id).await?),
        None => None,
    };
    let history = state.db.chat_messages(thread.id).await?;
    let admitted = crate::pipeline::limits::admit_and_ask(&state, &repo, thread.id, &question, None).await;
    if created && !matches!(admitted, Ok(Ok(_))) {
        // Remove the conversation created for this question, unless another
        // request has stored messages in it since.
        if let Err(e) = state.db.delete_empty_chat_thread(thread.id).await {
            tracing::warn!(error = %e, "removing an empty chat thread failed");
        }
    }
    let (user_msg, pending) = match admitted? {
        Ok(pair) => pair,
        Err(reason) => {
            return Err(ApiError::forbidden(reason));
        }
    };
    let asker = chat::Asker {
        name: Some(auth.user.name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| auth.user.login.clone())),
        surface: "the MANTIS dashboard",
    };
    tokio::spawn(fill_answer(state.clone(), repo, pr, question, history, asker, pending.id));
    Ok((StatusCode::ACCEPTED, Json(json!({"thread_id": thread.id, "question_id": user_msg.id, "answer_id": pending.id}))))
}

/// Generate the answer for `message_id` and store it (or the error).
pub(crate) async fn fill_answer(
    state: AppState,
    repo: RepoRow,
    pr: Option<PullRequestRow>,
    question: String,
    history: Vec<mantis_db::chat::ChatMessageRow>,
    asker: chat::Asker,
    message_id: Uuid,
) {
    let res = chat::answer(&state, &repo, pr.as_ref(), &question, &history, &asker).await;
    let stored = match res {
        Ok(a) => {
            state
                .db
                .finish_chat_message(message_id, "done", &a.text, &chat::sources_json(&a.sources), &a.providers, None, a.sha.as_deref())
                .await
        }
        Err(e) => {
            tracing::warn!(repo = %repo.id, error = %e, "chat answer failed");
            state.db.finish_chat_message(message_id, "failed", "", &json!([]), &[], Some(&e.to_string()), None).await
        }
    };
    if let Err(e) = stored {
        tracing::error!(error = %e, "storing chat answer failed");
    }
}

#[derive(Deserialize, Validate)]
pub struct ThreadsQuery {
    pr_id: Option<Uuid>,
}

pub async fn list_threads(
    State(state): State<AppState>,
    auth: Auth,
    Path(repo_id): Path<Uuid>,
    Q(q): Q<ThreadsQuery>,
) -> ApiResult<Json<Value>> {
    let repo = repo_for(&state, &auth, repo_id).await?;
    Ok(Json(json!(state.db.list_chat_threads(repo.id, q.pr_id, 50).await?)))
}

pub async fn get_thread(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let t = state.db.get_chat_thread(id).await?;
    if t.org_id != auth.org_id() {
        return Err(ApiError::not_found(format!("chat thread {id}")));
    }
    state.db.fail_stale_chat_answers(chrono::Utc::now() - chrono::Duration::minutes(STALE_ANSWER_MINUTES)).await?;
    let messages = state.db.chat_messages(t.id).await?;
    Ok(Json(json!({"thread": t, "messages": messages})))
}

pub async fn delete_thread(State(state): State<AppState>, auth: Auth, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    auth.require(Role::Member)?;
    let t = state.db.get_chat_thread(id).await?;
    if t.org_id != auth.org_id() {
        return Err(ApiError::not_found(format!("chat thread {id}")));
    }
    state.db.delete_chat_thread(t.id).await?;
    Ok(StatusCode::NO_CONTENT)
}
