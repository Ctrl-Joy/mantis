//! Findings, feedback and per-category learning counters.

use crate::{db_err, enum_str, models::*, parse_enum, to_json, Db};
use mantis_core::{Finding, FindingCategory, FindingStatus, MantisError, Result};
use serde::Serialize;
use uuid::Uuid;

/// Categories that the learning system may suppress. Logic- and
/// security-family categories (and custom rules) are never suppressed.
pub const SUPPRESSIBLE_CATEGORIES: [FindingCategory; 5] = [
    FindingCategory::Performance,
    FindingCategory::Architecture,
    FindingCategory::MissingTests,
    FindingCategory::CodeQuality,
    FindingCategory::Style,
];

pub const FEEDBACK_KINDS: [&str; 5] = ["upvote", "downvote", "addressed", "dismissed", "reply"];

#[derive(Debug, Clone, Default)]
pub struct FindingFilter {
    pub org_id: Option<Uuid>,
    pub repo_id: Option<Uuid>,
    pub pr_id: Option<Uuid>,
    pub review_id: Option<Uuid>,
    pub severity: Option<String>,
    pub status: Option<String>,
    pub category: Option<String>,
    pub source: Option<String>,
    pub q: Option<String>,
    /// Include rows superseded by a later review of the same PR (default false).
    pub include_superseded: bool,
    pub limit: i64,
    pub offset: i64,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct FindingListRow {
    #[sqlx(flatten)]
    #[serde(flatten)]
    pub finding: FindingRow,
    pub pr_number: i32,
    pub pr_title: String,
    pub repo_full_name: String,
    pub repo_provider: String,
    pub repo_owner: String,
    pub repo_name: String,
    pub upvotes: i64,
    pub downvotes: i64,
}

impl Db {
    /// Insert a review's findings (accepted + rejected, each with its own status) in one
    /// transaction. Earlier open rows of the same PR with a re-reported fingerprint are
    /// marked `superseded_by` the new row. Increments `learning_stats.made` for accepted ones.
    pub async fn insert_findings(&self, review_id: Uuid, pr_id: Uuid, repo_id: Uuid, findings: &[Finding]) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        for f in findings {
            let status = enum_str(&f.status);
            sqlx::query(
                "INSERT INTO findings (id, review_id, pr_id, repo_id, fingerprint, title, body, category,
                    severity, confidence, source, path, start_line, end_line, related, evidence,
                    suggested_fix, agents, provider, rule_id, status, validation)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22)",
            )
            .bind(f.id.0)
            .bind(review_id)
            .bind(pr_id)
            .bind(repo_id)
            .bind(&f.fingerprint)
            .bind(&f.title)
            .bind(&f.body)
            .bind(enum_str(&f.category))
            .bind(enum_str(&f.severity))
            .bind(f.confidence.value())
            .bind(enum_str(&f.source))
            .bind(&f.location.path)
            .bind(f.location.lines.start as i32)
            .bind(f.location.lines.end as i32)
            .bind(to_json(&f.related)?)
            .bind(to_json(&f.evidence)?)
            .bind(f.suggested_fix.as_ref().map(to_json).transpose()?)
            .bind(f.agents.iter().map(|a| a.as_str().to_string()).collect::<Vec<_>>())
            .bind(&f.provider)
            .bind(&f.rule_id)
            .bind(&status)
            .bind(f.validation.as_ref().map(to_json).transpose()?)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;

            if f.status == FindingStatus::Open {
                sqlx::query(
                    "UPDATE findings SET superseded_by=$1
                     WHERE pr_id=$2 AND fingerprint=$3 AND id<>$1 AND superseded_by IS NULL
                       AND status='open' AND review_id<>$4",
                )
                .bind(f.id.0)
                .bind(pr_id)
                .bind(&f.fingerprint)
                .bind(review_id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
                // Only count as "made" the first time this fingerprint appears on the PR.
                let first: bool = sqlx::query_scalar(
                    "SELECT NOT EXISTS (SELECT 1 FROM findings WHERE pr_id=$1 AND fingerprint=$2 AND id<>$3
                        AND status<>'rejected')",
                )
                .bind(pr_id)
                .bind(&f.fingerprint)
                .bind(f.id.0)
                .fetch_one(&mut *tx)
                .await
                .map_err(db_err)?;
                if first {
                    increment_learning_tx(&mut tx, repo_id, &enum_str(&f.category), 1, 0, 0, 0).await?;
                }
            }
        }
        tx.commit().await.map_err(db_err)
    }

    /// Open, non-superseded fingerprints on a PR (input to the next review).
    pub async fn open_fingerprints(&self, pr_id: Uuid) -> Result<Vec<String>> {
        sqlx::query_scalar("SELECT DISTINCT fingerprint FROM findings WHERE pr_id=$1 AND status='open' AND superseded_by IS NULL")
            .bind(pr_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)
    }

    /// Mark earlier open findings of the PR whose fingerprint is absent from `present`
    /// as resolved by `review_id`; counts them as "addressed" for learning. Returns count.
    pub async fn resolve_missing_fingerprints(&self, pr_id: Uuid, review_id: Uuid, present: &[String]) -> Result<u64> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let rows: Vec<(Uuid, String)> = sqlx::query_as(
            "UPDATE findings SET status='resolved', resolved_at=now(), resolved_by_review=$2
             WHERE pr_id=$1 AND status='open' AND review_id<>$2 AND superseded_by IS NULL
               AND NOT (fingerprint = ANY($3))
             RETURNING repo_id, category",
        )
        .bind(pr_id)
        .bind(review_id)
        .bind(present)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        for (repo_id, category) in &rows {
            increment_learning_tx(&mut tx, *repo_id, category, 0, 1, 0, 0).await?;
        }
        tx.commit().await.map_err(db_err)?;
        Ok(rows.len() as u64)
    }

    /// SCM comment ids posted for findings that `review_id` resolved (the
    /// comment may sit on an earlier row of the same fingerprint).
    pub async fn resolved_comment_ids(&self, pr_id: Uuid, review_id: Uuid) -> Result<Vec<String>> {
        sqlx::query_scalar(
            "SELECT DISTINCT o.posted_comment_id FROM findings o
             WHERE o.pr_id = $1 AND o.posted_comment_id IS NOT NULL
               AND o.fingerprint IN (SELECT fingerprint FROM findings WHERE pr_id = $1 AND resolved_by_review = $2)",
        )
        .bind(pr_id)
        .bind(review_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    /// Explicitly resolve by fingerprint (e.g. reviewer marked it fixed).
    pub async fn resolve_fingerprints(&self, pr_id: Uuid, review_id: Option<Uuid>, fps: &[String]) -> Result<u64> {
        Ok(sqlx::query(
            "UPDATE findings SET status='resolved', resolved_at=now(), resolved_by_review=$2
             WHERE pr_id=$1 AND status='open' AND fingerprint = ANY($3)",
        )
        .bind(pr_id)
        .bind(review_id)
        .bind(fps)
        .execute(&self.pool)
        .await
        .map_err(db_err)?
        .rows_affected())
    }

    pub async fn get_finding(&self, id: Uuid) -> Result<FindingRow> {
        sqlx::query_as::<_, FindingRow>("SELECT * FROM findings WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| MantisError::NotFound(format!("finding {id}")))
    }

    pub async fn review_findings(&self, review_id: Uuid) -> Result<Vec<FindingRow>> {
        sqlx::query_as::<_, FindingRow>(
            "SELECT * FROM findings WHERE review_id=$1
             ORDER BY CASE severity WHEN 'critical' THEN 0 WHEN 'high' THEN 1 WHEN 'medium' THEN 2
                                    WHEN 'low' THEN 3 ELSE 4 END, confidence DESC, path, start_line",
        )
        .bind(review_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn list_findings(&self, f: &FindingFilter) -> Result<Vec<FindingListRow>> {
        let q = f.q.as_deref().map(str::trim).filter(|s| !s.is_empty());
        sqlx::query_as::<_, FindingListRow>(
            "SELECT fi.*, p.number AS pr_number, p.title AS pr_title, r.owner || '/' || r.name AS repo_full_name,
                    r.provider AS repo_provider, r.owner AS repo_owner, r.name AS repo_name,
                    (SELECT count(*) FROM finding_feedback fb WHERE fb.finding_id=fi.id AND fb.kind='upvote') AS upvotes,
                    (SELECT count(*) FROM finding_feedback fb WHERE fb.finding_id=fi.id AND fb.kind='downvote') AS downvotes
             FROM findings fi
             JOIN pull_requests p ON p.id = fi.pr_id
             JOIN repositories r ON r.id = fi.repo_id
             WHERE ($1::uuid IS NULL OR r.org_id = $1)
               AND ($2::uuid IS NULL OR fi.repo_id = $2)
               AND ($3::uuid IS NULL OR fi.pr_id = $3)
               AND ($4::uuid IS NULL OR fi.review_id = $4)
               AND ($5::text IS NULL OR fi.severity = $5)
               AND ($6::text IS NULL OR fi.status = $6)
               AND ($7::text IS NULL OR fi.category = $7)
               AND ($8::text IS NULL OR fi.source = $8)
               AND ($9::text IS NULL OR fi.title ILIKE '%'||$9||'%' OR fi.body ILIKE '%'||$9||'%' OR fi.path ILIKE '%'||$9||'%')
               AND ($10 OR fi.superseded_by IS NULL)
             ORDER BY fi.created_at DESC,
                      CASE fi.severity WHEN 'critical' THEN 0 WHEN 'high' THEN 1 WHEN 'medium' THEN 2
                                       WHEN 'low' THEN 3 ELSE 4 END
             LIMIT $11 OFFSET $12",
        )
        .bind(f.org_id)
        .bind(f.repo_id)
        .bind(f.pr_id)
        .bind(f.review_id)
        .bind(&f.severity)
        .bind(&f.status)
        .bind(&f.category)
        .bind(&f.source)
        .bind(q)
        .bind(f.include_superseded)
        .bind(if f.limit <= 0 { 100 } else { f.limit.min(1000) })
        .bind(f.offset.max(0))
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    /// User-driven status change (open/resolved/dismissed). `rejected` is validator-only.
    pub async fn update_finding_status(&self, id: Uuid, status: FindingStatus) -> Result<FindingRow> {
        if status == FindingStatus::Rejected {
            return Err(MantisError::Invalid("status 'rejected' is set by the validator only".into()));
        }
        sqlx::query_as::<_, FindingRow>(
            "UPDATE findings SET status=$2,
               resolved_at = CASE WHEN $2='resolved' THEN now() WHEN $2='open' THEN NULL ELSE resolved_at END
             WHERE id=$1 AND status <> 'rejected' RETURNING *",
        )
        .bind(id)
        .bind(enum_str(&status))
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .ok_or_else(|| MantisError::NotFound(format!("finding {id} (or rejected)")))
    }

    pub async fn set_finding_comment_id(&self, id: Uuid, comment_id: &str) -> Result<()> {
        sqlx::query("UPDATE findings SET posted_comment_id=$2 WHERE id=$1")
            .bind(id)
            .bind(comment_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    /// Findings that were posted as SCM comments (reaction polling).
    pub async fn posted_findings(&self, repo_id: Uuid, limit: i64) -> Result<Vec<FindingRow>> {
        sqlx::query_as::<_, FindingRow>(
            "SELECT * FROM findings WHERE repo_id=$1 AND posted_comment_id IS NOT NULL AND superseded_by IS NULL
             ORDER BY created_at DESC LIMIT $2",
        )
        .bind(repo_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    // ───── feedback ─────
    /// Record feedback and update learning counters atomically.
    /// Reaction feedback from the SCM (`external_user`) is idempotent per (finding, user, kind).
    pub async fn add_feedback(
        &self,
        finding_id: Uuid,
        user_id: Option<Uuid>,
        external_user: Option<&str>,
        kind: &str,
        comment: Option<&str>,
    ) -> Result<Option<FeedbackRow>> {
        if !FEEDBACK_KINDS.contains(&kind) {
            return Err(MantisError::Invalid(format!("unknown feedback kind '{kind}'")));
        }
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let finding = sqlx::query_as::<_, (Uuid, String)>("SELECT repo_id, category FROM findings WHERE id=$1")
            .bind(finding_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?
            .ok_or_else(|| MantisError::NotFound(format!("finding {finding_id}")))?;

        if kind == "upvote" || kind == "downvote" {
            // One vote per voter: drop their previous vote(s) and undo the counters.
            let prev: Vec<String> = sqlx::query_scalar(
                "DELETE FROM finding_feedback WHERE finding_id=$1 AND kind IN ('upvote','downvote')
                   AND ((user_id IS NOT NULL AND user_id = $2) OR (external_user IS NOT NULL AND external_user = $3))
                 RETURNING kind",
            )
            .bind(finding_id)
            .bind(user_id)
            .bind(external_user)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_err)?;
            for k in &prev {
                let (u, d) = if k == "upvote" { (-1, 0) } else { (0, -1) };
                increment_learning_tx(&mut tx, finding.0, &finding.1, 0, 0, u, d).await?;
            }
        }

        let row = sqlx::query_as::<_, FeedbackRow>(
            "INSERT INTO finding_feedback (id, finding_id, user_id, external_user, kind, comment)
             VALUES ($1,$2,$3,$4,$5,$6) RETURNING *",
        )
        .bind(Uuid::new_v4())
        .bind(finding_id)
        .bind(user_id)
        .bind(external_user)
        .bind(kind)
        .bind(comment)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        let (made, addressed, up, down) = match kind {
            "upvote" => (0, 0, 1, 0),
            "downvote" => (0, 0, 0, 1),
            "addressed" => (0, 1, 0, 0),
            _ => (0, 0, 0, 0),
        };
        if (made, addressed, up, down) != (0, 0, 0, 0) {
            increment_learning_tx(&mut tx, finding.0, &finding.1, made, addressed, up, down).await?;
        }
        if kind == "dismissed" {
            sqlx::query("UPDATE findings SET status='dismissed' WHERE id=$1 AND status='open'")
                .bind(finding_id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
        } else if kind == "addressed" {
            sqlx::query("UPDATE findings SET status='resolved', resolved_at=now() WHERE id=$1 AND status='open'")
                .bind(finding_id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)?;
        Ok(Some(row))
    }

    pub async fn list_feedback(&self, finding_id: Uuid) -> Result<Vec<FeedbackRow>> {
        sqlx::query_as::<_, FeedbackRow>("SELECT * FROM finding_feedback WHERE finding_id=$1 ORDER BY created_at")
            .bind(finding_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)
    }

    // ───── learning ─────
    pub async fn increment_learning(
        &self,
        repo_id: Uuid,
        category: &str,
        made: i32,
        addressed: i32,
        upvotes: i32,
        downvotes: i32,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        increment_learning_tx(&mut tx, repo_id, category, made, addressed, upvotes, downvotes).await?;
        tx.commit().await.map_err(db_err)
    }

    pub async fn learning_stats(&self, repo_id: Uuid) -> Result<Vec<LearningStatsRow>> {
        sqlx::query_as::<_, LearningStatsRow>("SELECT * FROM learning_stats WHERE repo_id=$1 ORDER BY made DESC")
            .bind(repo_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)
    }

    /// Categories to suppress (Greptile-style learning), only among
    /// [`SUPPRESSIBLE_CATEGORIES`] (never logic/security):
    /// * ignored: made ≥ 3 with < 20% addressed and no net positive votes, or
    /// * explicitly rejected: ≥ 2 downvotes outnumbering upvotes.
    ///
    /// Critical findings bypass this in the validator.
    pub async fn suppressed_categories(&self, repo_id: Uuid) -> Result<Vec<FindingCategory>> {
        let stats = self.learning_stats(repo_id).await?;
        Ok(stats
            .into_iter()
            .filter(|s| {
                let ignored = s.made >= 3 && (s.addressed as f64) / (s.made as f64) < 0.2 && s.downvotes >= s.upvotes;
                let rejected = s.downvotes >= 2 && s.downvotes > s.upvotes;
                ignored || rejected
            })
            .filter_map(|s| parse_enum::<FindingCategory>(&s.category).ok())
            .filter(|c| SUPPRESSIBLE_CATEGORIES.contains(c))
            .collect())
    }
}

/// What [`Db::reset_learning`] clears.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LearningResetScope {
    /// 👍/👎 votes, replies and dismiss/addressed marks on the repository's findings,
    /// and the per-category counters that drive suppression. Feedback tuning and
    /// muted categories are derived from these, so they reset too.
    Feedback,
    /// Rules added with `@mantis remember` (origin `learned`). Rules written in the
    /// UI or instruction files are never touched.
    Rules,
    /// Both.
    All,
}

impl LearningResetScope {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "feedback" => Some(Self::Feedback),
            "rules" => Some(Self::Rules),
            "all" => Some(Self::All),
            _ => None,
        }
    }
}

/// Rows removed by a learning reset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct LearningReset {
    pub feedback: u64,
    pub stats: u64,
    pub rules: u64,
}

impl Db {
    /// Forget what MANTIS learned for one repository, in one transaction. Findings
    /// themselves (and their open/resolved status) are kept.
    pub async fn reset_learning(&self, repo_id: Uuid, scope: LearningResetScope) -> Result<LearningReset> {
        let mut out = LearningReset::default();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        if matches!(scope, LearningResetScope::Feedback | LearningResetScope::All) {
            out.feedback = sqlx::query("DELETE FROM finding_feedback fb USING findings f WHERE fb.finding_id = f.id AND f.repo_id = $1")
                .bind(repo_id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?
                .rows_affected();
            out.stats = sqlx::query("DELETE FROM learning_stats WHERE repo_id = $1")
                .bind(repo_id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?
                .rows_affected();
        }
        if matches!(scope, LearningResetScope::Rules | LearningResetScope::All) {
            out.rules = sqlx::query("DELETE FROM rules WHERE repo_id = $1 AND origin = 'learned'")
                .bind(repo_id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?
                .rows_affected();
        }
        tx.commit().await.map_err(db_err)?;
        Ok(out)
    }
}

impl Db {
    /// What votes on this repository's past findings teach the next review:
    /// net-downvoted (or dismissed) findings become "rejected" examples,
    /// net-upvoted ones "endorsed". The latest reason given (vote comment or
    /// a reply) is attached. Most recent first, capped.
    pub async fn feedback_tuning(&self, repo_id: Uuid) -> Result<mantis_core::FeedbackTuning> {
        let rows: Vec<(String, String, String, i64, i64, Option<String>)> = sqlx::query_as(
            "SELECT f.category, f.title, f.path,
                    count(*) FILTER (WHERE fb.kind = 'upvote') AS up,
                    count(*) FILTER (WHERE fb.kind IN ('downvote', 'dismissed')) AS down,
                    (array_agg(fb.comment ORDER BY fb.created_at DESC) FILTER (WHERE fb.comment IS NOT NULL AND fb.comment <> ''))[1] AS reason
             FROM findings f JOIN finding_feedback fb ON fb.finding_id = f.id
             WHERE f.repo_id = $1
             GROUP BY f.id
             ORDER BY max(fb.created_at) DESC
             LIMIT 400",
        )
        .bind(repo_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let mut t = mantis_core::FeedbackTuning::default();
        for (category, title, path, up, down, reason) in rows {
            let Ok(category) = parse_enum::<FindingCategory>(&category) else { continue };
            let ex = mantis_core::FeedbackExample { category, title, path, reason };
            if down > up && t.rejected.len() < 100 && SUPPRESSIBLE_CATEGORIES.contains(&ex.category) {
                t.rejected.push(ex);
            } else if up > down && t.endorsed.len() < 100 {
                t.endorsed.push(ex);
            }
        }
        Ok(t)
    }
}

async fn increment_learning_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    repo_id: Uuid,
    category: &str,
    made: i32,
    addressed: i32,
    upvotes: i32,
    downvotes: i32,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO learning_stats (repo_id, category, made, addressed, upvotes, downvotes)
         VALUES ($1,$2,GREATEST($3,0),GREATEST($4,0),GREATEST($5,0),GREATEST($6,0))
         ON CONFLICT (repo_id, category) DO UPDATE SET
           made = GREATEST(learning_stats.made + $3, 0),
           addressed = GREATEST(learning_stats.addressed + $4, 0),
           upvotes = GREATEST(learning_stats.upvotes + $5, 0),
           downvotes = GREATEST(learning_stats.downvotes + $6, 0)",
    )
    .bind(repo_id)
    .bind(category)
    .bind(made)
    .bind(addressed)
    .bind(upvotes)
    .bind(downvotes)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

/// Per-finding vote totals plus the given user's own vote.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct VoteCounts {
    pub finding_id: Uuid,
    pub upvotes: i64,
    pub downvotes: i64,
    pub mine: Option<String>,
}

impl Db {
    pub async fn vote_counts(&self, finding_ids: &[Uuid], user_id: Option<Uuid>) -> Result<Vec<VoteCounts>> {
        sqlx::query_as::<_, VoteCounts>(
            "SELECT f.id AS finding_id,
                    count(fb.*) FILTER (WHERE fb.kind='upvote') AS upvotes,
                    count(fb.*) FILTER (WHERE fb.kind='downvote') AS downvotes,
                    (SELECT kind FROM finding_feedback m WHERE m.finding_id=f.id AND m.user_id=$2
                       AND m.kind IN ('upvote','downvote') ORDER BY created_at DESC LIMIT 1) AS mine
             FROM findings f LEFT JOIN finding_feedback fb ON fb.finding_id=f.id
             WHERE f.id = ANY($1) GROUP BY f.id",
        )
        .bind(finding_ids)
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    /// (review_id, severity, count) of non-rejected findings.
    pub async fn finding_counts(&self, review_ids: &[Uuid]) -> Result<Vec<(Uuid, String, i64)>> {
        sqlx::query_as(
            "SELECT review_id, severity, count(*) FROM findings
             WHERE review_id = ANY($1) AND status <> 'rejected' GROUP BY 1, 2",
        )
        .bind(review_ids)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }
}
