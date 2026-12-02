//! Row models (1:1 with `migrations/`) and conversions into `mantis-core` types.

use crate::{from_json, parse_enum};
use chrono::{DateTime, Utc};
use mantis_core::{AgentKind, CodeLocation, Confidence, Edge, Finding, FindingId, LineRange, Result, ReviewRule, RuleId, Symbol};
use serde::Serialize;
use serde_json::Value;
use sqlx::FromRow;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct OrgRow {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    pub settings: Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct UserRow {
    pub id: Uuid,
    pub login: String,
    pub name: Option<String>,
    pub email: Option<String>,
    pub avatar_url: Option<String>,
    pub github_id: Option<i64>,
    pub created_at: DateTime<Utc>,
}

/// Organization member joined with the user record.
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct MemberRow {
    pub org_id: Uuid,
    pub user_id: Uuid,
    pub role: String,
    pub login: String,
    pub name: Option<String>,
    pub email: Option<String>,
    pub avatar_url: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, FromRow)]
pub struct SessionRow {
    pub id: String,
    pub user_id: Uuid,
    pub org_id: Option<Uuid>,
    pub expires_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

/// Service API token. `token_hash` is never serialized.
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct ApiTokenRow {
    pub id: Uuid,
    pub org_id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    #[serde(skip_serializing)]
    pub token_hash: String,
    pub role: String,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
}

/// Encrypted secret. Deliberately not `Serialize`.
#[derive(Clone, FromRow)]
pub struct CredentialRow {
    pub id: Uuid,
    pub org_id: Option<Uuid>,
    pub user_id: Option<Uuid>,
    pub provider: String,
    pub ciphertext: Vec<u8>,
    pub nonce: Vec<u8>,
    pub expires_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

impl std::fmt::Debug for CredentialRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CredentialRow").field("id", &self.id).field("provider", &self.provider).field("ciphertext", &"<redacted>").finish()
    }
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct IntegrationRow {
    pub id: Uuid,
    pub org_id: Uuid,
    pub provider: String,
    pub external_id: Option<String>,
    pub account: Option<String>,
    pub status: String,
    pub config: Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct RepoRow {
    pub id: Uuid,
    pub org_id: Uuid,
    pub integration_id: Option<Uuid>,
    pub provider: String,
    pub owner: String,
    pub name: String,
    pub clone_url: String,
    pub default_branch: String,
    pub external_id: Option<String>,
    pub private: bool,
    pub status: String,
    pub last_indexed_sha: Option<String>,
    pub last_indexed_at: Option<DateTime<Utc>>,
    pub settings: Value,
    pub stats: Value,
    pub created_at: DateTime<Utc>,
}

impl RepoRow {
    pub fn full_name(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }
    pub fn repo_id(&self) -> mantis_core::RepoId {
        mantis_core::RepoId(self.id)
    }
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct IndexRunRow {
    pub id: Uuid,
    pub repo_id: Uuid,
    pub commit_sha: String,
    pub base_sha: Option<String>,
    pub mode: String,
    pub status: String,
    pub files_total: i32,
    pub files_parsed: i32,
    pub files_skipped: i32,
    pub symbols: i32,
    pub edges: i32,
    pub error: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// File metadata without the parsed payload (tree listings).
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct FileMetaRow {
    pub path: String,
    pub language: String,
    pub content_hash: String,
    pub line_count: i32,
    pub size_bytes: i32,
    pub parse_errors: i32,
    pub summary: Option<String>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct SymbolRow {
    pub symbol_key: String,
    pub name: String,
    pub qualified_name: String,
    pub kind: String,
    pub language: String,
    pub path: String,
    pub start_line: i32,
    pub end_line: i32,
    pub signature: Option<String>,
    pub doc: Option<String>,
    pub parent_key: Option<String>,
    pub exported: bool,
}

impl SymbolRow {
    pub fn into_symbol(self) -> Result<Symbol> {
        Ok(Symbol {
            id: self.symbol_key,
            name: self.name,
            qualified_name: self.qualified_name,
            kind: parse_enum(&self.kind)?,
            language: parse_enum(&self.language)?,
            location: CodeLocation { path: self.path, lines: LineRange::new(self.start_line.max(1) as u32, self.end_line.max(1) as u32) },
            signature: self.signature,
            doc: self.doc,
            parent: self.parent_key,
            exported: self.exported,
        })
    }
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct EdgeRow {
    pub from_key: String,
    pub to_key: String,
    pub kind: String,
    pub site_path: Option<String>,
    pub site_line: Option<i32>,
    pub resolved: bool,
}

impl EdgeRow {
    pub fn into_edge(self) -> Result<Edge> {
        let site = match (self.site_path, self.site_line) {
            (Some(path), Some(line)) => Some(CodeLocation { path, lines: LineRange::single(line.max(1) as u32) }),
            (Some(path), None) => Some(CodeLocation { path, lines: LineRange::single(1) }),
            _ => None,
        };
        Ok(Edge { from: self.from_key, to: self.to_key, kind: parse_enum(&self.kind)?, site, resolved: self.resolved })
    }
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct ChunkRow {
    pub id: i64,
    pub path: String,
    pub start_line: i32,
    pub end_line: i32,
    pub symbol_key: Option<String>,
    pub content: String,
}

/// Input for `replace_chunks`; mirrors what the intel chunker produces.
#[derive(Debug, Clone, PartialEq)]
pub struct NewChunk {
    pub path: String,
    pub start_line: u32,
    pub end_line: u32,
    pub symbol_key: Option<String>,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct KnowledgeDocRow {
    pub id: Uuid,
    pub repo_id: Uuid,
    pub slug: String,
    pub kind: String,
    pub title: String,
    pub content: String,
    pub generated_by: String,
    pub source_sha: Option<String>,
    pub edited_by: Option<Uuid>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct PullRequestRow {
    pub id: Uuid,
    pub repo_id: Uuid,
    pub number: i32,
    pub title: String,
    pub body: String,
    pub author: String,
    pub base_ref: String,
    pub head_ref: String,
    pub base_sha: String,
    pub head_sha: String,
    pub state: String,
    pub draft: bool,
    pub url: Option<String>,
    pub labels: Vec<String>,
    pub additions: i32,
    pub deletions: i32,
    pub changed_files: i32,
    pub opened_at: DateTime<Utc>,
    pub merged_at: Option<DateTime<Utc>>,
    pub closed_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
    pub summary_comment_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct ReviewRow {
    pub id: Uuid,
    pub pr_id: Uuid,
    pub repo_id: Uuid,
    pub head_sha: String,
    pub base_sha: String,
    pub trigger: String,
    pub status: String,
    pub summary: Option<String>,
    pub file_summaries: Value,
    pub merge_score: Option<i16>,
    pub diagram: Option<String>,
    pub stats: Value,
    pub providers: Vec<String>,
    pub posted: bool,
    pub error: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    /// [`mantis_core::PrSizeReport`] as JSON (NULL for reviews before migration 0004).
    pub size_report: Option<Value>,
}

impl ReviewRow {
    pub fn size(&self) -> Option<mantis_core::PrSizeReport> {
        self.size_report.clone().and_then(|v| serde_json::from_value(v).ok())
    }
    /// True when any provider used was the deterministic mock.
    pub fn is_mock(&self) -> bool {
        self.providers.is_empty() || self.providers.iter().any(|p| p.starts_with("mock:"))
    }
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct AgentTaskRow {
    pub id: Uuid,
    pub review_id: Uuid,
    pub agent: String,
    pub scope: Value,
    pub objective: String,
    pub depends_on: Vec<Uuid>,
    pub status: String,
    pub attempt: i32,
    pub findings: i32,
    pub notes: Value,
    pub error: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub duration_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct AgentEventRow {
    pub id: i64,
    pub task_id: Uuid,
    pub at: DateTime<Utc>,
    pub step: Value,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct FindingRow {
    pub id: Uuid,
    pub review_id: Uuid,
    pub pr_id: Uuid,
    pub repo_id: Uuid,
    pub fingerprint: String,
    pub title: String,
    pub body: String,
    pub category: String,
    pub severity: String,
    pub confidence: f32,
    pub source: String,
    pub path: String,
    pub start_line: i32,
    pub end_line: i32,
    pub related: Value,
    pub evidence: Value,
    pub suggested_fix: Option<Value>,
    pub agents: Vec<String>,
    pub provider: Option<String>,
    pub rule_id: Option<String>,
    pub status: String,
    pub validation: Option<Value>,
    pub posted_comment_id: Option<String>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub resolved_by_review: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub superseded_by: Option<Uuid>,
}

impl FindingRow {
    pub fn into_finding(self) -> Result<Finding> {
        let agents = self.agents.iter().map(|a| parse_enum::<AgentKind>(a)).collect::<Result<Vec<_>>>()?;
        Ok(Finding {
            id: FindingId(self.id),
            title: self.title,
            body: self.body,
            category: parse_enum(&self.category)?,
            severity: parse_enum(&self.severity)?,
            confidence: Confidence::new(self.confidence),
            source: parse_enum(&self.source)?,
            location: CodeLocation { path: self.path, lines: LineRange::new(self.start_line.max(1) as u32, self.end_line.max(1) as u32) },
            related: from_json(self.related)?,
            evidence: from_json(self.evidence)?,
            suggested_fix: self.suggested_fix.map(from_json).transpose()?,
            agents,
            provider: self.provider,
            rule_id: self.rule_id,
            fingerprint: self.fingerprint,
            status: parse_enum(&self.status)?,
            validation: self.validation.map(from_json).transpose()?,
        })
    }
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct FeedbackRow {
    pub id: Uuid,
    pub finding_id: Uuid,
    pub user_id: Option<Uuid>,
    pub external_user: Option<String>,
    pub kind: String,
    pub comment: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct LearningStatsRow {
    pub repo_id: Uuid,
    pub category: String,
    pub made: i32,
    pub addressed: i32,
    pub upvotes: i32,
    pub downvotes: i32,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct RuleRow {
    pub id: Uuid,
    pub org_id: Uuid,
    pub repo_id: Option<Uuid>,
    pub text: String,
    pub scope: Vec<String>,
    pub severity: String,
    pub enabled: bool,
    pub origin: String,
    pub hits: i32,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

impl RuleRow {
    pub fn into_rule(self) -> Result<ReviewRule> {
        Ok(ReviewRule {
            id: RuleId(self.id),
            text: self.text,
            scope: self.scope,
            severity: parse_enum(&self.severity)?,
            enabled: self.enabled,
            origin: self.origin,
        })
    }
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct TestRunRow {
    pub id: Uuid,
    pub review_id: Option<Uuid>,
    pub repo_id: Uuid,
    pub finding_fingerprint: Option<String>,
    pub kind: String,
    pub image: String,
    pub command: String,
    pub generated_code: Option<String>,
    pub status: String,
    pub exit_code: Option<i32>,
    pub stdout: Option<String>,
    pub stderr: Option<String>,
    pub blocker: Option<String>,
    pub duration_ms: Option<i64>,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct WebhookDeliveryRow {
    pub delivery_id: String,
    pub provider: String,
    pub event: String,
    pub action: Option<String>,
    pub repo_full_name: Option<String>,
    pub payload: Value,
    pub status: String,
    pub detail: Option<String>,
    pub received_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct AuditRow {
    pub id: i64,
    pub org_id: Option<Uuid>,
    pub user_id: Option<Uuid>,
    pub action: String,
    pub target: Option<String>,
    pub detail: Option<Value>,
    pub at: DateTime<Utc>,
}
