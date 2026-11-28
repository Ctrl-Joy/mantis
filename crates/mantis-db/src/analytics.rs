//! Analytics aggregates. All queries are scoped to an org, optionally one repo,
//! over the last `days` days. Findings counted are "live" (not superseded by a
//! later review of the same PR, not rejected by the validator).

use crate::{db_err, Db};
use chrono::NaiveDate;
use mantis_core::{MantisError, Result};
use serde::Serialize;
use sqlx::FromRow;
use uuid::Uuid;

#[derive(Debug, Clone, Copy)]
pub struct Scope {
    pub org_id: Uuid,
    pub repo_id: Option<Uuid>,
    pub days: i32,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct Bucket {
    pub key: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct DayPoint {
    pub day: NaiveDate,
    pub value: f64,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct RatingRow {
    pub category: String,
    pub upvotes: i64,
    pub downvotes: i64,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct RepoBreakdown {
    pub repo_id: Uuid,
    pub repo_full_name: String,
    pub reviews: i64,
    pub findings: i64,
    pub critical_high: i64,
    pub addressed: i64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Overview {
    pub days: i32,
    pub prs_reviewed: i64,
    pub reviews: i64,
    pub reviews_failed: i64,
    /// Reviews that used the deterministic mock provider (not real model analysis).
    pub mock_reviews: i64,
    pub findings_total: i64,
    pub findings_by_severity: Vec<Bucket>,
    pub avg_time_to_merge_hours: Option<f64>,
    /// resolved / (open + resolved + dismissed); None when no findings.
    pub addressed_rate: Option<f64>,
    /// upvotes / (upvotes + downvotes); None when no votes.
    pub upvote_ratio: Option<f64>,
    pub upvotes: i64,
    pub downvotes: i64,
    pub runtime_reproduced: i64,
}

pub const METRICS: [&str; 5] = ["reviews", "findings", "prs_merged", "addressed", "critical_high"];

impl Db {
    pub async fn analytics_overview(&self, s: Scope) -> Result<Overview> {
        let (prs, reviews, failed, mock): (i64, i64, i64, i64) = sqlx::query_as(
            "SELECT count(DISTINCT rv.pr_id) FILTER (WHERE rv.status='succeeded'),
                    count(*) FILTER (WHERE rv.status='succeeded'),
                    count(*) FILTER (WHERE rv.status='failed'),
                    count(*) FILTER (WHERE rv.status='succeeded' AND
                        (cardinality(rv.providers)=0 OR EXISTS (SELECT 1 FROM unnest(rv.providers) p WHERE p LIKE 'mock:%')))
             FROM reviews rv JOIN repositories r ON r.id = rv.repo_id
             WHERE r.org_id=$1 AND ($2::uuid IS NULL OR rv.repo_id=$2)
               AND rv.created_at >= now() - make_interval(days => $3)",
        )
        .bind(s.org_id)
        .bind(s.repo_id)
        .bind(s.days)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;

        let by_sev = self.findings_breakdown(s, "severity").await?;
        let findings_total = by_sev.iter().map(|b| b.count).sum();

        let (addr, denom, runtime): (i64, i64, i64) = sqlx::query_as(
            "SELECT count(*) FILTER (WHERE f.status='resolved'),
                    count(*) FILTER (WHERE f.status IN ('open','resolved','dismissed')),
                    count(*) FILTER (WHERE f.source='runtime_reproduced' AND f.status<>'rejected')
             FROM findings f JOIN repositories r ON r.id=f.repo_id
             WHERE r.org_id=$1 AND ($2::uuid IS NULL OR f.repo_id=$2) AND f.superseded_by IS NULL
               AND f.created_at >= now() - make_interval(days => $3)",
        )
        .bind(s.org_id)
        .bind(s.repo_id)
        .bind(s.days)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;

        let ttm: Option<f64> = sqlx::query_scalar(
            "SELECT (avg(EXTRACT(EPOCH FROM (p.merged_at - p.opened_at))) / 3600.0)::float8
             FROM pull_requests p JOIN repositories r ON r.id=p.repo_id
             WHERE r.org_id=$1 AND ($2::uuid IS NULL OR p.repo_id=$2) AND p.merged_at IS NOT NULL
               AND p.merged_at >= now() - make_interval(days => $3)
               AND EXISTS (SELECT 1 FROM reviews rv WHERE rv.pr_id=p.id)",
        )
        .bind(s.org_id)
        .bind(s.repo_id)
        .bind(s.days)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;

        let ratings = self.comment_ratings(s).await?;
        let up: i64 = ratings.iter().map(|r| r.upvotes).sum();
        let down: i64 = ratings.iter().map(|r| r.downvotes).sum();

        Ok(Overview {
            days: s.days,
            prs_reviewed: prs,
            reviews,
            reviews_failed: failed,
            mock_reviews: mock,
            findings_total,
            findings_by_severity: by_sev,
            avg_time_to_merge_hours: ttm,
            addressed_rate: (denom > 0).then(|| addr as f64 / denom as f64),
            upvote_ratio: (up + down > 0).then(|| up as f64 / (up + down) as f64),
            upvotes: up,
            downvotes: down,
            runtime_reproduced: runtime,
        })
    }

    /// Live findings grouped by `severity` | `category` | `source` | `status`.
    pub async fn findings_breakdown(&self, s: Scope, by: &str) -> Result<Vec<Bucket>> {
        let col = match by {
            "severity" => "f.severity",
            "category" => "f.category",
            "source" => "f.source",
            "status" => "f.status",
            other => return Err(MantisError::Invalid(format!("unknown breakdown '{other}'"))),
        };
        let sql = format!(
            "SELECT {col} AS key, count(*) AS count
             FROM findings f JOIN repositories r ON r.id=f.repo_id
             WHERE r.org_id=$1 AND ($2::uuid IS NULL OR f.repo_id=$2) AND f.superseded_by IS NULL
               AND f.status <> 'rejected' AND f.created_at >= now() - make_interval(days => $3)
             GROUP BY 1 ORDER BY 2 DESC, 1"
        );
        sqlx::query_as::<_, Bucket>(&sql)
            .bind(s.org_id)
            .bind(s.repo_id)
            .bind(s.days)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)
    }

    pub async fn repo_breakdown(&self, s: Scope) -> Result<Vec<RepoBreakdown>> {
        sqlx::query_as::<_, RepoBreakdown>(
            "SELECT r.id AS repo_id, r.owner || '/' || r.name AS repo_full_name,
                (SELECT count(*) FROM reviews rv WHERE rv.repo_id=r.id AND rv.status='succeeded'
                   AND rv.created_at >= now() - make_interval(days => $3)) AS reviews,
                (SELECT count(*) FROM findings f WHERE f.repo_id=r.id AND f.superseded_by IS NULL AND f.status<>'rejected'
                   AND f.created_at >= now() - make_interval(days => $3)) AS findings,
                (SELECT count(*) FROM findings f WHERE f.repo_id=r.id AND f.superseded_by IS NULL AND f.status<>'rejected'
                   AND f.severity IN ('critical','high') AND f.created_at >= now() - make_interval(days => $3)) AS critical_high,
                (SELECT count(*) FROM findings f WHERE f.repo_id=r.id AND f.superseded_by IS NULL AND f.status='resolved'
                   AND f.created_at >= now() - make_interval(days => $3)) AS addressed
             FROM repositories r WHERE r.org_id=$1 AND ($2::uuid IS NULL OR r.id=$2)
             ORDER BY reviews DESC, repo_full_name",
        )
        .bind(s.org_id)
        .bind(s.repo_id)
        .bind(s.days)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    /// Up/down votes per category.
    pub async fn comment_ratings(&self, s: Scope) -> Result<Vec<RatingRow>> {
        sqlx::query_as::<_, RatingRow>(
            "SELECT f.category,
                    count(*) FILTER (WHERE fb.kind='upvote') AS upvotes,
                    count(*) FILTER (WHERE fb.kind='downvote') AS downvotes
             FROM finding_feedback fb JOIN findings f ON f.id=fb.finding_id
             JOIN repositories r ON r.id=f.repo_id
             WHERE r.org_id=$1 AND ($2::uuid IS NULL OR f.repo_id=$2) AND fb.kind IN ('upvote','downvote')
               AND fb.created_at >= now() - make_interval(days => $3)
             GROUP BY f.category ORDER BY 2 DESC",
        )
        .bind(s.org_id)
        .bind(s.repo_id)
        .bind(s.days)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    /// Daily series (zero-filled) for one of [`METRICS`].
    pub async fn analytics_timeseries(&self, s: Scope, metric: &str) -> Result<Vec<DayPoint>> {
        let inner = match metric {
            "reviews" => {
                "SELECT date_trunc('day', rv.created_at)::date AS d, count(*)::float8 AS v
                 FROM reviews rv JOIN repositories r ON r.id=rv.repo_id
                 WHERE r.org_id=$1 AND ($2::uuid IS NULL OR rv.repo_id=$2) AND rv.status='succeeded' GROUP BY 1"
            }
            "findings" => {
                "SELECT date_trunc('day', f.created_at)::date AS d, count(*)::float8 AS v
                 FROM findings f JOIN repositories r ON r.id=f.repo_id
                 WHERE r.org_id=$1 AND ($2::uuid IS NULL OR f.repo_id=$2) AND f.superseded_by IS NULL
                   AND f.status<>'rejected' GROUP BY 1"
            }
            "critical_high" => {
                "SELECT date_trunc('day', f.created_at)::date AS d, count(*)::float8 AS v
                 FROM findings f JOIN repositories r ON r.id=f.repo_id
                 WHERE r.org_id=$1 AND ($2::uuid IS NULL OR f.repo_id=$2) AND f.superseded_by IS NULL
                   AND f.status<>'rejected' AND f.severity IN ('critical','high') GROUP BY 1"
            }
            "addressed" => {
                "SELECT date_trunc('day', f.resolved_at)::date AS d, count(*)::float8 AS v
                 FROM findings f JOIN repositories r ON r.id=f.repo_id
                 WHERE r.org_id=$1 AND ($2::uuid IS NULL OR f.repo_id=$2) AND f.status='resolved'
                   AND f.resolved_at IS NOT NULL GROUP BY 1"
            }
            "prs_merged" => {
                "SELECT date_trunc('day', p.merged_at)::date AS d, count(*)::float8 AS v
                 FROM pull_requests p JOIN repositories r ON r.id=p.repo_id
                 WHERE r.org_id=$1 AND ($2::uuid IS NULL OR p.repo_id=$2) AND p.merged_at IS NOT NULL GROUP BY 1"
            }
            other => return Err(MantisError::Invalid(format!("unknown metric '{other}'"))),
        };
        let sql = format!(
            "WITH days AS (
                SELECT generate_series((now() - make_interval(days => $3 - 1))::date, now()::date, '1 day')::date AS day),
             agg AS ({inner})
             SELECT days.day, COALESCE(agg.v, 0)::float8 AS value FROM days LEFT JOIN agg ON agg.d = days.day
             ORDER BY days.day"
        );
        sqlx::query_as::<_, DayPoint>(&sql)
            .bind(s.org_id)
            .bind(s.repo_id)
            .bind(s.days.max(1))
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)
    }
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct KeyedPoint {
    pub day: NaiveDate,
    pub key: String,
    pub value: f64,
}

impl Db {
    /// Daily values grouped by a key: `findings` → severity; `feedback` → upvotes/downvotes;
    /// `addressed_rate` → "value" = resolved/live findings created that day.
    pub async fn analytics_daily_keyed(&self, s: Scope, metric: &str) -> Result<Vec<KeyedPoint>> {
        let sql = match metric {
            "findings" => "SELECT f.created_at::date AS day, f.severity AS key, count(*)::float8 AS value
                 FROM findings f JOIN repositories r ON r.id=f.repo_id
                 WHERE r.org_id=$1 AND ($2::uuid IS NULL OR f.repo_id=$2) AND f.superseded_by IS NULL
                   AND f.status<>'rejected' AND f.created_at >= now() - make_interval(days => $3) GROUP BY 1,2",
            "feedback" => "SELECT fb.created_at::date AS day, fb.kind || 's' AS key, count(*)::float8 AS value
                 FROM finding_feedback fb JOIN findings f ON f.id=fb.finding_id JOIN repositories r ON r.id=f.repo_id
                 WHERE r.org_id=$1 AND ($2::uuid IS NULL OR f.repo_id=$2) AND fb.kind IN ('upvote','downvote')
                   AND fb.created_at >= now() - make_interval(days => $3) GROUP BY 1,2",
            "addressed_rate" => "SELECT f.created_at::date AS day, 'value' AS key,
                   (count(*) FILTER (WHERE f.status='resolved'))::float8 / NULLIF(count(*) FILTER (WHERE f.status IN ('open','resolved','dismissed')),0)::float8 AS value
                 FROM findings f JOIN repositories r ON r.id=f.repo_id
                 WHERE r.org_id=$1 AND ($2::uuid IS NULL OR f.repo_id=$2) AND f.superseded_by IS NULL
                   AND f.created_at >= now() - make_interval(days => $3) GROUP BY 1 HAVING count(*) FILTER (WHERE f.status IN ('open','resolved','dismissed')) > 0",
            other => return Err(MantisError::Invalid(format!("unknown keyed metric '{other}'"))),
        };
        sqlx::query_as::<_, KeyedPoint>(sql)
            .bind(s.org_id)
            .bind(s.repo_id)
            .bind(s.days.max(1))
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)
    }
}
