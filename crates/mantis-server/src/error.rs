//! Consistent JSON errors: `{"error": {"code": "...", "message": "..."}}`.

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use mantis_core::MantisError;

#[derive(Debug)]
pub struct ApiError(pub MantisError);

pub type ApiResult<T> = std::result::Result<T, ApiError>;

impl From<MantisError> for ApiError {
    fn from(e: MantisError) -> Self {
        Self(e)
    }
}

impl ApiError {
    pub fn invalid(msg: impl Into<String>) -> Self {
        Self(MantisError::Invalid(msg.into()))
    }
    pub fn not_found(msg: impl Into<String>) -> Self {
        Self(MantisError::NotFound(msg.into()))
    }
    pub fn forbidden(msg: impl Into<String>) -> Self {
        Self(MantisError::Forbidden(msg.into()))
    }
    pub fn unauthorized(msg: impl Into<String>) -> Self {
        Self(MantisError::Unauthorized(msg.into()))
    }
    pub fn conflict(msg: impl Into<String>) -> Self {
        Self(MantisError::Conflict(msg.into()))
    }
    pub fn internal(msg: impl Into<String>) -> Self {
        Self(MantisError::Internal(msg.into()))
    }
}

/// (status, stable code) for an error.
pub fn classify(e: &MantisError) -> (StatusCode, &'static str) {
    match e {
        MantisError::NotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
        MantisError::Invalid(_) => (StatusCode::BAD_REQUEST, "invalid"),
        MantisError::Unauthorized(_) => (StatusCode::UNAUTHORIZED, "unauthorized"),
        MantisError::Forbidden(_) => (StatusCode::FORBIDDEN, "forbidden"),
        MantisError::Conflict(_) => (StatusCode::CONFLICT, "conflict"),
        MantisError::Git(_) => (StatusCode::UNPROCESSABLE_ENTITY, "git_error"),
        MantisError::Parse(_) => (StatusCode::UNPROCESSABLE_ENTITY, "parse_error"),
        MantisError::Provider { .. } => (StatusCode::BAD_GATEWAY, "provider_error"),
        MantisError::Timeout(_) => (StatusCode::GATEWAY_TIMEOUT, "timeout"),
        MantisError::Cancelled => (StatusCode::CONFLICT, "cancelled"),
        MantisError::Sandbox(_) => (StatusCode::INTERNAL_SERVER_ERROR, "sandbox_error"),
        MantisError::Integration(_) => (StatusCode::BAD_GATEWAY, "integration_error"),
        MantisError::Database(_) => (StatusCode::INTERNAL_SERVER_ERROR, "database_error"),
        MantisError::Internal(_) => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code) = classify(&self.0);
        let message = if status.is_server_error() && !matches!(self.0, MantisError::Integration(_) | MantisError::Provider { .. }) {
            // Don't leak SQL/internal details; log them instead.
            tracing::error!(error = %self.0, "request failed");
            match &self.0 {
                MantisError::Database(_) => "database error".to_string(),
                other => other.to_string(),
            }
        } else {
            self.0.to_string()
        };
        (status, Json(serde_json::json!({"error": {"code": code, "message": message}}))).into_response()
    }
}

/// JSON body extractor whose rejections use the standard error shape.
pub struct JsonBody<T>(pub T);

/// Every typed request body is validated (`validator`): a DTO must derive
/// `Validate`, so new endpoints cannot forget it.
impl<S, T> axum::extract::FromRequest<S> for JsonBody<T>
where
    T: serde::de::DeserializeOwned + validator::Validate,
    S: Send + Sync,
{
    type Rejection = ApiError;
    async fn from_request(req: axum::extract::Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(v)) => {
                v.validate().map_err(crate::validation::to_api_error)?;
                Ok(JsonBody(v))
            }
            Err(rej) => Err(ApiError::invalid(rej.body_text())),
        }
    }
}

/// Free-form JSON body (settings patches, checked by their own schema logic).
pub struct RawJson(pub serde_json::Value);

impl<S> axum::extract::FromRequest<S> for RawJson
where
    S: Send + Sync,
{
    type Rejection = ApiError;
    async fn from_request(req: axum::extract::Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<serde_json::Value>::from_request(req, state).await {
            Ok(Json(v)) => Ok(RawJson(v)),
            Err(rej) => Err(ApiError::invalid(rej.body_text())),
        }
    }
}

/// Query extractor with standard error shape.
pub struct Q<T>(pub T);

impl<S, T> axum::extract::FromRequestParts<S> for Q<T>
where
    T: serde::de::DeserializeOwned + validator::Validate,
    S: Send + Sync,
{
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut axum::http::request::Parts, state: &S) -> Result<Self, Self::Rejection> {
        match axum::extract::Query::<T>::from_request_parts(parts, state).await {
            Ok(axum::extract::Query(v)) => {
                v.validate().map_err(crate::validation::to_api_error)?;
                Ok(Q(v))
            }
            Err(rej) => Err(ApiError::invalid(rej.body_text())),
        }
    }
}

/// Optional JSON body: empty body → `None`; malformed → 400.
pub struct OptJson<T>(pub Option<T>);

impl<S, T> axum::extract::FromRequest<S> for OptJson<T>
where
    T: serde::de::DeserializeOwned + validator::Validate,
    S: Send + Sync,
{
    type Rejection = ApiError;
    async fn from_request(req: axum::extract::Request, state: &S) -> Result<Self, Self::Rejection> {
        let bytes = axum::body::Bytes::from_request(req, state).await.map_err(|e| ApiError::invalid(e.body_text()))?;
        if bytes.iter().all(|b| b.is_ascii_whitespace()) {
            return Ok(OptJson(None));
        }
        let v: T = serde_json::from_slice(&bytes).map_err(|e| ApiError::invalid(format!("invalid JSON body: {e}")))?;
        v.validate().map_err(crate::validation::to_api_error)?;
        Ok(OptJson(Some(v)))
    }
}
