//! Rate-limit-aware sending for every GitHub request. The policy (primary and
//! secondary limits, idempotent-only server-error retries, write spacing)
//! lives in the shared [`crate::ratelimit`] module; this binds it to GitHub's
//! error mapping.

use super::{error_from_parts, net_err};
use mantis_core::Result;
use reqwest::{Method, RequestBuilder, Response};

pub use crate::ratelimit::RetryPolicy;

pub(crate) const VENDOR: crate::ratelimit::Vendor = crate::ratelimit::Vendor { name: "github", error_from_parts, net_err };

/// Send `req` with the shared policy. `gate_key` identifies the installation
/// or token for write spacing. Returns successful responses only; failures
/// are mapped with GitHub's status → error mapping.
pub async fn send(req: RequestBuilder, method: &Method, gate_key: &str, policy: &RetryPolicy) -> Result<Response> {
    crate::ratelimit::send(req, method, gate_key, policy, &VENDOR).await
}
