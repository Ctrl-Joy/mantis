//! Sandbox test runs (honest reporting: blocked is never a pass).

use crate::{db_err, enum_str, models::*, Db};
use mantis_core::{MantisError, Result, TestExecution, TestOutcome, TestRunKind};
use uuid::Uuid;

/// Map executor outcome → `test_runs.status`.
pub fn outcome_status(o: TestOutcome) -> &'static str {
    match o {
        TestOutcome::Passed => "passed",
        TestOutcome::Failed => "failed",
        TestOutcome::Error => "error",
        TestOutcome::Blocked => "blocked",
        // Timeouts are infrastructure errors from the run's point of view; the
        // blocker column says "timed out after Ns".
        TestOutcome::TimedOut => "error",
    }
}

impl Db {
    #[allow(clippy::too_many_arguments)]
    pub async fn create_test_run(
        &self,
        review_id: Option<Uuid>,
        repo_id: Uuid,
        kind: TestRunKind,
        image: &str,
        command: &str,
        generated_code: Option<&str>,
        finding_fingerprint: Option<&str>,
    ) -> Result<TestRunRow> {
        sqlx::query_as::<_, TestRunRow>(
            "INSERT INTO test_runs (id, review_id, repo_id, finding_fingerprint, kind, image, command, generated_code, status)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,'running') RETURNING *",
        )
        .bind(Uuid::new_v4())
        .bind(review_id)
        .bind(repo_id)
        .bind(finding_fingerprint)
        .bind(enum_str(&kind))
        .bind(image)
        .bind(command)
        .bind(generated_code)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)
    }

    pub async fn finish_test_run(&self, id: Uuid, exec: &TestExecution) -> Result<()> {
        let blocker = match (exec.outcome, &exec.blocker) {
            (_, Some(b)) => Some(b.clone()),
            (TestOutcome::TimedOut, None) => Some("timed out".to_string()),
            _ => None,
        };
        sqlx::query(
            "UPDATE test_runs SET status=$2, exit_code=$3, stdout=$4, stderr=$5, blocker=$6,
               duration_ms=$7, finished_at=now() WHERE id=$1",
        )
        .bind(id)
        .bind(outcome_status(exec.outcome))
        .bind(exec.exit_code)
        .bind(exec.stdout.replace('\0', ""))
        .bind(exec.stderr.replace('\0', ""))
        .bind(blocker)
        .bind(exec.duration_ms as i64)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn get_test_run(&self, id: Uuid) -> Result<TestRunRow> {
        sqlx::query_as::<_, TestRunRow>("SELECT * FROM test_runs WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| MantisError::NotFound(format!("test run {id}")))
    }

    pub async fn list_test_runs(&self, review_id: Uuid) -> Result<Vec<TestRunRow>> {
        sqlx::query_as::<_, TestRunRow>("SELECT * FROM test_runs WHERE review_id=$1 ORDER BY created_at")
            .bind(review_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)
    }
}
