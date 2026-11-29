//! MANTIS persistence layer: Postgres pool, embedded migrations, row models,
//! query modules, the durable job queue and Postgres-backed code search.
//!
//! All queries are runtime-checked (`sqlx::query_as::<_, Row>`) so no database
//! is needed at compile time. Every public function returns
//! `mantis_core::Result`, mapping sqlx errors into `MantisError`.

pub mod analytics;
pub mod index;
pub mod jobs;
pub mod knowledge;
pub mod models;
pub mod orgs;
pub mod pulls;
pub mod findings;
pub mod repos;
pub mod rules;
pub mod search;
pub mod test_runs;
#[cfg(feature = "testing")]
pub mod testing;
pub mod webhooks;

pub use jobs::{Job, NewJob};
pub use models::*;
pub use search::PgSearch;

use mantis_core::{MantisError, Result};
use serde::{de::DeserializeOwned, Serialize};
use sqlx::postgres::{PgPool, PgPoolOptions};
use std::time::Duration;

/// Cheap-to-clone database handle; all query methods hang off it.
#[derive(Clone, Debug)]
pub struct Db {
    pub pool: PgPool,
}

impl Db {
    pub async fn connect(url: &str, max_connections: u32) -> Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(max_connections.max(1))
            .acquire_timeout(Duration::from_secs(10))
            .connect(url)
            .await
            .map_err(db_err)?;
        Ok(Self { pool })
    }

    pub fn from_pool(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Apply embedded migrations from `/migrations`.
    pub async fn migrate(&self) -> Result<()> {
        sqlx::migrate!("../../migrations")
            .run(&self.pool)
            .await
            .map_err(|e| MantisError::Database(format!("migration failed: {e}")))
    }

    pub async fn ping(&self) -> bool {
        sqlx::query("SELECT 1").execute(&self.pool).await.is_ok()
    }
}

/// Map sqlx errors into the shared error type.
pub fn db_err(e: sqlx::Error) -> MantisError {
    match &e {
        sqlx::Error::RowNotFound => MantisError::NotFound("row not found".into()),
        sqlx::Error::Database(d) => match d.code().as_deref() {
            Some("23505") => MantisError::Conflict(d.message().to_string()),
            Some("23503") => MantisError::Invalid(format!("reference violation: {}", d.message())),
            Some("23514") | Some("22P02") => MantisError::Invalid(d.message().to_string()),
            _ => MantisError::Database(e.to_string()),
        },
        _ => MantisError::Database(e.to_string()),
    }
}

/// Serialize a unit-variant serde enum to its wire string (e.g. `Severity::High` → "high").
pub fn enum_str<T: Serialize>(v: &T) -> String {
    match serde_json::to_value(v) {
        Ok(serde_json::Value::String(s)) => s,
        Ok(other) => other.to_string(),
        Err(_) => String::new(),
    }
}

/// Parse a wire string back into a serde enum.
pub fn parse_enum<T: DeserializeOwned>(s: &str) -> Result<T> {
    serde_json::from_value(serde_json::Value::String(s.to_string()))
        .map_err(|_| MantisError::Invalid(format!("unknown enum value '{s}'")))
}

pub(crate) fn to_json<T: Serialize>(v: &T) -> Result<serde_json::Value> {
    serde_json::to_value(v).map_err(|e| MantisError::Internal(format!("serialize: {e}")))
}

pub(crate) fn from_json<T: DeserializeOwned>(v: serde_json::Value) -> Result<T> {
    serde_json::from_value(v).map_err(|e| MantisError::Database(format!("corrupt json column: {e}")))
}
