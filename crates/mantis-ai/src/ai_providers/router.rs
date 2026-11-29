//! Role → provider-chain router with limits, retries, fallback, JSON
//! validation/repair, token budgets and call records.

use crate::ai_providers::{
    anthropic::AnthropicProvider,
    budget::{is_budget_exceeded, Budget},
    config::{AiRoutingConfig, RoleTarget, RoutingDefaults},
    gemini::GeminiProvider,
    mock::MockProvider,
    schema::{extract_json, validate},
    types::*,
};
use chrono::{DateTime, Utc};
use mantis_core::{MantisError, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

/// One provider call (success or failure). Never contains prompt text or keys.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelCallRecord {
    pub role: String,
    pub task: String,
    pub provider: String,
    pub model: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub latency_ms: u64,
    /// 0-based attempt on this target.
    pub attempt: u32,
    /// Index in the role's fallback chain.
    pub target_index: usize,
    pub ok: bool,
    pub error: Option<String>,
    pub is_mock: bool,
    /// This call was a JSON repair retry.
    pub repair: bool,
    pub at: DateTime<Utc>,
}

/// Thread-safe collection of call records (one per review, or router-wide).
#[derive(Debug, Default)]
pub struct CallLog {
    records: Mutex<Vec<ModelCallRecord>>,
}

impl CallLog {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn push(&self, r: ModelCallRecord) {
        if let Ok(mut g) = self.records.lock() {
            g.push(r);
        }
    }
    pub fn records(&self) -> Vec<ModelCallRecord> {
        self.records.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderStatus {
    pub id: String,
    /// True when a key is present (or the provider needs none, e.g. mock).
    pub configured: bool,
    pub models: Vec<String>,
    pub roles: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct ProviderLimits {
    pub max_concurrency: usize,
    /// Requests per minute; 0 = unlimited.
    pub rpm: u32,
    pub timeout: Duration,
}

impl Default for ProviderLimits {
    fn default() -> Self {
        Self { max_concurrency: 4, rpm: 0, timeout: Duration::from_secs(120) }
    }
}

struct RateLimiter {
    interval: Option<Duration>,
    next: tokio::sync::Mutex<Instant>,
}

impl RateLimiter {
    fn new(rpm: u32) -> Self {
        Self { interval: (rpm > 0).then(|| Duration::from_secs_f64(60.0 / rpm as f64)), next: tokio::sync::Mutex::new(Instant::now()) }
    }
    async fn wait(&self) {
        let Some(iv) = self.interval else { return };
        let wait_until = {
            let mut next = self.next.lock().await;
            let now = Instant::now();
            let slot = if *next > now { *next } else { now };
            *next = slot + iv;
            slot
        };
        let now = Instant::now();
        if wait_until > now {
            tokio::time::sleep(wait_until - now).await;
        }
    }
}

struct Slot {
    provider: Arc<dyn LlmProvider>,
    semaphore: Arc<Semaphore>,
    limiter: RateLimiter,
    timeout: Duration,
    configured: bool,
    default_model: String,
}

struct Inner {
    slots: HashMap<String, Slot>,
    roles: HashMap<String, Vec<RoleTarget>>,
    defaults: RoutingDefaults,
    mock: Slot,
    log: Arc<CallLog>,
    seed: AtomicU64,
}

/// Routes model roles to provider chains. Cheap to clone.
#[derive(Clone)]
pub struct ProviderRouter {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for ProviderRouter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderRouter").field("status", &self.status()).finish()
    }
}

fn mock_slot() -> Slot {
    Slot {
        provider: Arc::new(MockProvider::new()),
        semaphore: Arc::new(Semaphore::new(64)),
        limiter: RateLimiter::new(0),
        timeout: Duration::from_secs(30),
        configured: true,
        default_model: "deterministic".into(),
    }
}

/// Programmatic construction (custom providers, tests).
pub struct RouterBuilder {
    slots: HashMap<String, Slot>,
    roles: HashMap<String, Vec<RoleTarget>>,
    defaults: RoutingDefaults,
}

impl RouterBuilder {
    pub fn new() -> Self {
        Self { slots: HashMap::new(), roles: HashMap::new(), defaults: RoutingDefaults::default() }
    }
    /// Register a configured provider under `id`.
    pub fn provider(mut self, id: &str, provider: Arc<dyn LlmProvider>, default_model: &str, limits: ProviderLimits) -> Self {
        self.slots.insert(
            id.to_string(),
            Slot {
                provider,
                semaphore: Arc::new(Semaphore::new(limits.max_concurrency.max(1))),
                limiter: RateLimiter::new(limits.rpm),
                timeout: limits.timeout,
                configured: true,
                default_model: default_model.to_string(),
            },
        );
        self
    }
    /// Register a known-but-unconfigured provider (e.g. missing key) so it shows in status.
    pub fn unconfigured(mut self, id: &str, default_model: &str) -> Self {
        let mut s = mock_slot();
        s.configured = false;
        s.default_model = default_model.to_string();
        self.slots.insert(id.to_string(), s);
        self
    }
    pub fn role(mut self, role: &str, chain: Vec<RoleTarget>) -> Self {
        self.roles.insert(role.to_string(), chain);
        self
    }
    pub fn defaults(mut self, d: RoutingDefaults) -> Self {
        self.defaults = d;
        self
    }
    pub fn build(self) -> ProviderRouter {
        ProviderRouter {
            inner: Arc::new(Inner {
                slots: self.slots,
                roles: self.roles,
                defaults: self.defaults,
                mock: mock_slot(),
                log: Arc::new(CallLog::new()),
                seed: AtomicU64::new(
                    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(7) | 1,
                ),
            }),
        }
    }
}

impl Default for RouterBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl ProviderRouter {
    pub fn builder() -> RouterBuilder {
        RouterBuilder::new()
    }

    /// Every role served by the deterministic mock.
    pub fn mock() -> Self {
        RouterBuilder::new().build()
    }

    /// Build from config, reading API keys from the process environment.
    pub fn from_config(cfg: &AiRoutingConfig) -> Self {
        Self::from_config_with_env(cfg, |name| std::env::var(name).ok())
    }

    /// Build from config with a custom key lookup (tests, secret stores).
    pub fn from_config_with_env(cfg: &AiRoutingConfig, env: impl Fn(&str) -> Option<String>) -> Self {
        let mut b = RouterBuilder::new().defaults(cfg.defaults.clone());
        for (id, pc) in &cfg.providers {
            let key = if pc.api_key_env.is_empty() { None } else { env(&pc.api_key_env).filter(|k| !k.trim().is_empty()) };
            let timeout = Duration::from_secs(pc.timeout_secs.max(1));
            let limits = ProviderLimits { max_concurrency: pc.max_concurrency.max(1), rpm: pc.rpm, timeout };
            let provider: Option<Arc<dyn LlmProvider>> = match (id.as_str(), key) {
                (_, _) if !pc.enabled => None,
                ("anthropic", Some(k)) => {
                    let mut p = AnthropicProvider::new(k, pc.base_url.clone(), timeout);
                    if !pc.default_model.is_empty() {
                        p = p.with_default_model(pc.default_model.clone());
                    }
                    Some(Arc::new(p))
                }
                ("gemini", Some(k)) => {
                    let mut p = GeminiProvider::new(k, pc.base_url.clone(), timeout);
                    if !pc.default_model.is_empty() {
                        p = p.with_default_model(pc.default_model.clone());
                    }
                    Some(Arc::new(p))
                }
                ("mock", _) => Some(Arc::new(MockProvider::new())),
                (other, Some(_)) => {
                    tracing::warn!(provider = other, "unknown AI provider in routing config; ignoring");
                    None
                }
                _ => None,
            };
            b = match provider {
                Some(p) => b.provider(id, p, &pc.default_model, limits),
                None => {
                    tracing::info!(provider = %id, env = %pc.api_key_env, "AI provider not configured (no key); roles using it fall back");
                    b.unconfigured(id, &pc.default_model)
                }
            };
        }
        for (role, chain) in &cfg.roles {
            b = b.role(role, chain.clone());
        }
        b.build()
    }

    /// Records of every call made through this router (all reviews).
    pub fn records(&self) -> Vec<ModelCallRecord> {
        self.inner.log.records()
    }

    /// Client for a model role. Unknown roles / chains without any configured
    /// provider are served by the mock (`is_mock() == true`).
    pub fn client(&self, role: &str) -> RoleClient {
        let chain: Vec<RoleTarget> = self
            .inner
            .roles
            .get(role)
            .map(|c| {
                c.iter()
                    .filter(|t| {
                        let ok = t.provider == "mock" || self.inner.slots.get(&t.provider).is_some_and(|s| s.configured);
                        if !ok {
                            tracing::debug!(role, provider = %t.provider, "skipping unconfigured provider");
                        }
                        ok
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let (chain, is_mock) = if chain.is_empty() {
            if self.inner.roles.get(role).is_some_and(|c| c.iter().any(|t| t.provider != "mock")) {
                tracing::warn!(role, "no configured AI provider for role; using mock provider");
            }
            (vec![RoleTarget { provider: "mock".into(), model: None, max_tokens: None, temperature: None }], true)
        } else {
            let all_mock = chain.iter().all(|t| t.provider == "mock");
            (chain, all_mock)
        };
        RoleClient { inner: self.inner.clone(), role: role.to_string(), chain, is_mock, budget: None, log: None }
    }

    /// Provider status for the settings UI. Never includes secrets.
    pub fn status(&self) -> Vec<ProviderStatus> {
        let mut out: Vec<ProviderStatus> = Vec::new();
        let mut ids: Vec<&String> = self.inner.slots.keys().collect();
        ids.sort();
        for id in ids {
            let slot = &self.inner.slots[id];
            let mut models = BTreeSet::new();
            if !slot.default_model.is_empty() {
                models.insert(slot.default_model.clone());
            }
            let mut roles = BTreeSet::new();
            for (role, chain) in &self.inner.roles {
                for t in chain.iter().filter(|t| &t.provider == id) {
                    roles.insert(role.clone());
                    if let Some(m) = &t.model {
                        models.insert(m.clone());
                    }
                }
            }
            out.push(ProviderStatus {
                id: id.clone(),
                configured: slot.configured,
                models: models.into_iter().collect(),
                roles: roles.into_iter().collect(),
            });
        }
        let mock_roles: Vec<String> = {
            let mut r: Vec<String> =
                crate::ai_providers::config::ROLES.iter().filter(|role| self.client(role).is_mock()).map(|s| s.to_string()).collect();
            r.sort();
            r
        };
        out.push(ProviderStatus { id: "mock".into(), configured: true, models: vec!["deterministic".into()], roles: mock_roles });
        out
    }

    fn jitter(&self, max: u64) -> u64 {
        if max == 0 {
            return 0;
        }
        // xorshift64*; good enough for backoff jitter.
        let mut x = self.inner.seed.load(Ordering::Relaxed);
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.inner.seed.store(x, Ordering::Relaxed);
        x.wrapping_mul(0x2545_F491_4F6C_DD1D) % max
    }
}

/// A role-bound client. Create per review with `.with_budget(..)`/`.with_log(..)`.
#[derive(Clone)]
pub struct RoleClient {
    inner: Arc<Inner>,
    role: String,
    chain: Vec<RoleTarget>,
    is_mock: bool,
    budget: Option<Arc<Budget>>,
    log: Option<Arc<CallLog>>,
}

impl std::fmt::Debug for RoleClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RoleClient").field("role", &self.role).field("chain", &self.chain).field("is_mock", &self.is_mock).finish()
    }
}

impl RoleClient {
    pub fn with_budget(mut self, budget: Arc<Budget>) -> Self {
        self.budget = Some(budget);
        self
    }
    pub fn with_log(mut self, log: Arc<CallLog>) -> Self {
        self.log = Some(log);
        self
    }
    pub fn role(&self) -> &str {
        &self.role
    }
    /// True when every target in this role's chain is the mock provider.
    pub fn is_mock(&self) -> bool {
        self.is_mock
    }
    pub fn chain(&self) -> &[RoleTarget] {
        &self.chain
    }

    fn slot(&self, provider: &str) -> &Slot {
        if provider == "mock" {
            &self.inner.mock
        } else {
            self.inner.slots.get(provider).unwrap_or(&self.inner.mock)
        }
    }

    fn record(&self, r: ModelCallRecord) {
        if let Some(l) = &self.log {
            l.push(r.clone());
        }
        self.inner.log.push(r);
    }

    fn router(&self) -> ProviderRouter {
        ProviderRouter { inner: self.inner.clone() }
    }

    async fn call_once(&self, slot: &Slot, req: &CompletionRequest) -> Result<CompletionResponse> {
        let _permit = slot.semaphore.acquire().await.map_err(|_| MantisError::Internal("provider semaphore closed".into()))?;
        slot.limiter.wait().await;
        let started = Instant::now();
        match tokio::time::timeout(slot.timeout, slot.provider.complete(req)).await {
            Ok(Ok(mut r)) => {
                if r.latency_ms == 0 {
                    r.latency_ms = started.elapsed().as_millis() as u64;
                }
                Ok(r)
            }
            Ok(Err(e)) => Err(e),
            Err(_) => Err(MantisError::Timeout(format!("{} call exceeded {:?}", slot.provider.id(), slot.timeout))),
        }
    }

    /// Complete `req` through the role chain. See the module docs for the policy.
    pub async fn complete(&self, req: CompletionRequest) -> Result<CompletionResponse> {
        let d = &self.inner.defaults;
        let mut last_err: Option<MantisError> = None;
        for (ti, target) in self.chain.iter().enumerate() {
            let slot = self.slot(&target.provider);
            let is_mock = target.provider == "mock";
            let mut r = req.clone();
            r.model = target.model.clone().filter(|m| !m.is_empty()).unwrap_or_else(|| {
                if req.model.is_empty() {
                    slot.default_model.clone()
                } else {
                    req.model.clone()
                }
            });
            if r.max_tokens == 0 {
                r.max_tokens = target.max_tokens.unwrap_or(d.max_tokens);
            }
            r.temperature = target.temperature.unwrap_or(if req.temperature == 0.0 { d.temperature } else { req.temperature });

            let mut attempt: u32 = 0;
            let mut repairs_left = d.repair_retries;
            let mut repairing = false;
            loop {
                if let Some(b) = &self.budget {
                    b.check(r.estimated_input_tokens())?;
                }
                let result = self.call_once(slot, &r).await;
                let mut rec = ModelCallRecord {
                    role: self.role.clone(),
                    task: r.task.clone(),
                    provider: target.provider.clone(),
                    model: r.model.clone(),
                    input_tokens: 0,
                    output_tokens: 0,
                    latency_ms: 0,
                    attempt,
                    target_index: ti,
                    ok: false,
                    error: None,
                    is_mock,
                    repair: repairing,
                    at: Utc::now(),
                };
                match result {
                    Ok(mut resp) => {
                        if let Some(b) = &self.budget {
                            b.record(resp.input_tokens, resp.output_tokens);
                        }
                        rec.input_tokens = resp.input_tokens;
                        rec.output_tokens = resp.output_tokens;
                        rec.latency_ms = resp.latency_ms;
                        if !resp.model.is_empty() {
                            rec.model = resp.model.clone();
                        } else {
                            resp.model = r.model.clone();
                        }
                        if let Some(schema) = &r.json_schema {
                            let parsed = match resp.json.take() {
                                Some(v) => Ok(v),
                                None => extract_json(&resp.text),
                            };
                            match parsed.and_then(|v| validate(schema, &v).map(|_| v)) {
                                Ok(v) => {
                                    resp.json = Some(v);
                                    rec.ok = true;
                                    self.record(rec);
                                    return Ok(resp);
                                }
                                Err(problem) => {
                                    rec.error = Some(format!("invalid structured output: {problem}"));
                                    self.record(rec);
                                    if repairs_left > 0 {
                                        repairs_left -= 1;
                                        repairing = true;
                                        r.messages.push(Message::assistant(resp.text.clone()));
                                        r.messages.push(Message::user(format!(
                                            "Your previous output was invalid JSON: {problem}. Respond again with only a JSON value that matches the required schema exactly — no prose, no code fences."
                                        )));
                                        continue;
                                    }
                                    last_err = Some(provider_error(
                                        &target.provider,
                                        format!("invalid structured output after repair: {problem}"),
                                        false,
                                    ));
                                    break;
                                }
                            }
                        }
                        rec.ok = true;
                        self.record(rec);
                        return Ok(resp);
                    }
                    Err(e) => {
                        rec.error = Some(e.to_string());
                        self.record(rec);
                        if is_budget_exceeded(&e) || matches!(e, MantisError::Cancelled) {
                            return Err(e);
                        }
                        if e.is_retryable() && attempt < d.max_retries {
                            let exp = d.backoff_base_ms.saturating_mul(1u64 << attempt.min(16)).min(d.backoff_max_ms);
                            let delay = exp + self.router().jitter(d.backoff_base_ms / 2 + 1);
                            tracing::warn!(role = %self.role, provider = %target.provider, attempt, delay_ms = delay, error = %e, "retryable provider error; backing off");
                            tokio::time::sleep(Duration::from_millis(delay)).await;
                            attempt += 1;
                            continue;
                        }
                        tracing::warn!(role = %self.role, provider = %target.provider, error = %e, "provider target failed; trying next in chain");
                        last_err = Some(e);
                        break;
                    }
                }
            }
        }
        Err(match last_err {
            Some(MantisError::Provider { provider, message, retryable }) => {
                MantisError::Provider { provider, message: format!("all targets failed for role '{}': {message}", self.role), retryable }
            }
            Some(e) => e,
            None => MantisError::Internal(format!("role '{}' has no targets", self.role)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai_providers::schemas;
    use async_trait::async_trait;
    use futures::stream::BoxStream;
    use serde_json::json;
    use std::sync::atomic::AtomicU32;

    /// Scripted provider: returns the queued outcomes in order, then repeats the last.
    struct Scripted {
        id: String,
        script: Mutex<Vec<Result<String>>>,
        calls: AtomicU32,
    }
    impl Scripted {
        fn new(id: &str, script: Vec<Result<String>>) -> Arc<Self> {
            Arc::new(Self { id: id.into(), script: Mutex::new(script), calls: AtomicU32::new(0) })
        }
    }
    #[async_trait]
    impl LlmProvider for Scripted {
        fn id(&self) -> &str {
            &self.id
        }
        async fn complete(&self, req: &CompletionRequest) -> Result<CompletionResponse> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let next = {
                let mut s = self.script.lock().unwrap();
                if s.len() > 1 {
                    s.remove(0)
                } else {
                    s[0].as_ref().map(|x| x.clone()).map_err(|e| provider_error(&self.id, e.to_string(), e.is_retryable()))
                }
            };
            next.map(|text| CompletionResponse {
                text,
                json: None,
                input_tokens: 10,
                output_tokens: 5,
                model: req.model.clone(),
                provider: self.id.clone(),
                latency_ms: 1,
                stop_reason: Some("end_turn".into()),
            })
        }
        async fn stream(&self, _req: &CompletionRequest) -> Result<BoxStream<'static, Result<StreamChunk>>> {
            Err(MantisError::Internal("unused".into()))
        }
    }

    fn fast_defaults() -> RoutingDefaults {
        RoutingDefaults { max_retries: 2, backoff_base_ms: 1, backoff_max_ms: 5, ..Default::default() }
    }

    fn summary_req() -> CompletionRequest {
        CompletionRequest::new("review.summary", "s", "u").with_schema(schemas::summary_schema())
    }

    #[tokio::test]
    async fn falls_back_after_retryable_errors() {
        let p1 = Scripted::new("p1", vec![Err(provider_error("p1", "HTTP 529 overloaded", true))]);
        let good = json!({"summary": "ok", "file_summaries": []}).to_string();
        let p2 = Scripted::new("p2", vec![Ok(good)]);
        let router = ProviderRouter::builder()
            .provider("p1", p1.clone(), "m1", ProviderLimits::default())
            .provider("p2", p2.clone(), "m2", ProviderLimits::default())
            .role("summary", vec![RoleTarget::new("p1", "m1"), RoleTarget::new("p2", "m2")])
            .defaults(fast_defaults())
            .build();
        let client = router.client("summary");
        assert!(!client.is_mock());
        let resp = client.complete(summary_req()).await.unwrap();
        assert_eq!(resp.provider, "p2");
        assert_eq!(resp.json.unwrap()["summary"], "ok");
        assert_eq!(p1.calls.load(Ordering::SeqCst), 3, "1 try + 2 retries");
        let recs = router.records();
        assert_eq!(recs.iter().filter(|r| r.provider == "p1" && !r.ok).count(), 3);
        assert!(recs.iter().any(|r| r.provider == "p2" && r.ok && r.target_index == 1));
    }

    #[tokio::test]
    async fn non_retryable_error_skips_retries() {
        let p1 = Scripted::new("p1", vec![Err(provider_error("p1", "HTTP 401", false))]);
        let p2 = Scripted::new("p2", vec![Ok(json!({"summary": "x", "file_summaries": []}).to_string())]);
        let router = ProviderRouter::builder()
            .provider("p1", p1.clone(), "m1", ProviderLimits::default())
            .provider("p2", p2, "m2", ProviderLimits::default())
            .role("summary", vec![RoleTarget::new("p1", "m1"), RoleTarget::new("p2", "m2")])
            .defaults(fast_defaults())
            .build();
        router.client("summary").complete(summary_req()).await.unwrap();
        assert_eq!(p1.calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn invalid_json_gets_one_repair_retry() {
        let good = json!({"summary": "fixed", "file_summaries": []}).to_string();
        let p1 = Scripted::new("p1", vec![Ok("here you go: not json".into()), Ok(good)]);
        let router = ProviderRouter::builder()
            .provider("p1", p1.clone(), "m1", ProviderLimits::default())
            .role("summary", vec![RoleTarget::new("p1", "m1")])
            .defaults(fast_defaults())
            .build();
        let resp = router.client("summary").complete(summary_req()).await.unwrap();
        assert_eq!(resp.json.unwrap()["summary"], "fixed");
        let recs = router.records();
        assert_eq!(recs.len(), 2);
        assert!(!recs[0].ok && recs[0].error.as_ref().unwrap().contains("invalid structured output"));
        assert!(recs[1].ok && recs[1].repair);
    }

    #[tokio::test]
    async fn schema_violation_after_repair_fails_over() {
        let bad = json!({"summary": 3}).to_string();
        let p1 = Scripted::new("p1", vec![Ok(bad)]);
        let router = ProviderRouter::builder()
            .provider("p1", p1.clone(), "m1", ProviderLimits::default())
            .role(
                "summary",
                vec![RoleTarget::new("p1", "m1"), RoleTarget { provider: "mock".into(), model: None, max_tokens: None, temperature: None }],
            )
            .defaults(fast_defaults())
            .build();
        let resp = router.client("summary").complete(summary_req()).await.unwrap();
        assert_eq!(p1.calls.load(Ordering::SeqCst), 2);
        assert_eq!(resp.provider, "mock");
    }

    #[tokio::test]
    async fn unconfigured_role_uses_mock_and_budget_is_enforced() {
        let cfg = AiRoutingConfig::default_routing();
        let router = ProviderRouter::from_config_with_env(&cfg, |_| None);
        let client = router.client("logic");
        assert!(client.is_mock());
        let st = router.status();
        let anth = st.iter().find(|s| s.id == "anthropic").unwrap();
        assert!(!anth.configured);
        assert!(st.iter().find(|s| s.id == "mock").unwrap().roles.contains(&"logic".to_string()));

        let budget = Arc::new(Budget::new(5));
        let err = client
            .clone()
            .with_budget(budget)
            .complete(CompletionRequest::new("logic.judge", "a long system prompt here", "and user text"))
            .await
            .unwrap_err();
        assert!(is_budget_exceeded(&err));

        let budget = Arc::new(Budget::new(10_000));
        let log = Arc::new(CallLog::new());
        let r = client
            .with_budget(budget.clone())
            .with_log(log.clone())
            .complete(CompletionRequest::new("logic.judge", "s", "u"))
            .await
            .unwrap();
        assert_eq!(r.provider, "mock");
        assert_eq!(budget.requests(), 1);
        assert!(log.records()[0].is_mock);
    }

    #[tokio::test]
    async fn configured_key_makes_provider_real() {
        let cfg = AiRoutingConfig::default_routing();
        let router = ProviderRouter::from_config_with_env(&cfg, |n| (n == "GEMINI_API_KEY").then(|| "k".to_string()));
        let c = router.client("logic");
        assert!(!c.is_mock());
        assert_eq!(c.chain().len(), 1);
        assert_eq!(c.chain()[0].provider, "gemini");
        let dbg = format!("{router:?}");
        assert!(!dbg.contains("\"k\""));
    }

    // ───── mockall-based tests: exact call counts and arguments ─────

    fn ok_response(provider: &str, text: &str) -> CompletionResponse {
        CompletionResponse {
            text: text.to_string(),
            json: None,
            input_tokens: 10,
            output_tokens: 5,
            model: "m".into(),
            provider: provider.into(),
            latency_ms: 1,
            stop_reason: Some("end_turn".into()),
        }
    }

    #[tokio::test]
    async fn mockall_retries_retryable_errors_then_succeeds() {
        let mut p = MockLlmProvider::new();
        p.expect_id().return_const("p1".to_string());
        let mut seq = mockall::Sequence::new();
        p.expect_complete().times(2).in_sequence(&mut seq).returning(|_| Err(provider_error("p1", "HTTP 529: overloaded", true)));
        p.expect_complete()
            .times(1)
            .in_sequence(&mut seq)
            .withf(|r| r.model == "m1" && r.max_tokens > 0)
            .returning(|_| Ok(ok_response("p1", "{\"summary\": \"ok\", \"file_summaries\": []}")));
        let router = ProviderRouter::builder()
            .provider("p1", Arc::new(p), "m1", ProviderLimits::default())
            .role("summary", vec![RoleTarget::new("p1", "m1")])
            .defaults(fast_defaults())
            .build();
        let resp = router.client("summary").complete(summary_req()).await.unwrap();
        assert_eq!(resp.json.unwrap()["summary"], "ok");
        assert_eq!(router.records().iter().filter(|r| !r.ok).count(), 2);
    }

    #[tokio::test]
    async fn mockall_non_retryable_error_falls_back_without_retrying() {
        let mut p1 = MockLlmProvider::new();
        p1.expect_id().return_const("p1".to_string());
        // An auth error must not be retried on the same target.
        p1.expect_complete().times(1).returning(|_| Err(provider_error("p1", "HTTP 401: invalid x-api-key", false)));
        let mut p2 = MockLlmProvider::new();
        p2.expect_id().return_const("p2".to_string());
        p2.expect_complete()
            .times(1)
            .withf(|r| r.model == "m2")
            .returning(|_| Ok(ok_response("p2", "{\"summary\": \"from fallback\", \"file_summaries\": []}")));
        let router = ProviderRouter::builder()
            .provider("p1", Arc::new(p1), "m1", ProviderLimits::default())
            .provider("p2", Arc::new(p2), "m2", ProviderLimits::default())
            .role("summary", vec![RoleTarget::new("p1", "m1"), RoleTarget::new("p2", "m2")])
            .defaults(fast_defaults())
            .build();
        let resp = router.client("summary").complete(summary_req()).await.unwrap();
        assert_eq!(resp.provider, "p2");
        assert_eq!(resp.json.unwrap()["summary"], "from fallback");
        // Expectations (times(1)) are verified when the mocks drop with the router.
    }
}
