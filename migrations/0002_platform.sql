-- Platform additions on top of 0001 (owned by mantis-db).

-- Code search: tokenize on any non-identifier character so `self.foo.bar()` yields
-- `self`, `foo`, `bar` (the default parser keeps dotted runs as one host/file token).
DROP INDEX IF EXISTS code_chunks_tsv;
ALTER TABLE code_chunks DROP COLUMN tsv;
ALTER TABLE code_chunks ADD COLUMN tsv tsvector
    GENERATED ALWAYS AS (to_tsvector('simple'::regconfig, regexp_replace(content, '[^A-Za-z0-9_]+', ' ', 'g'))) STORED;
CREATE INDEX code_chunks_tsv ON code_chunks USING gin (tsv);
CREATE INDEX code_chunks_symbol ON code_chunks (repo_id, symbol_key);
CREATE INDEX symbols_qname_trgm ON symbols USING gin (qualified_name gin_trgm_ops);

-- Sessions remember the active org (users can belong to several orgs).
ALTER TABLE sessions ADD COLUMN org_id UUID REFERENCES orgs(id) ON DELETE SET NULL;
CREATE INDEX sessions_user_idx ON sessions (user_id);

-- Credentials are looked up by owner + provider.
CREATE INDEX credentials_owner_idx ON credentials (provider, org_id, user_id);

-- Jobs: list/filter and stale-lock reaping.
CREATE INDEX jobs_status_created_idx ON jobs (status, created_at DESC);
CREATE INDEX jobs_locked_idx ON jobs (locked_at) WHERE status = 'running';

-- Findings filters / analytics.
CREATE INDEX findings_repo_status_idx ON findings (repo_id, status);
CREATE INDEX finding_feedback_finding_idx ON finding_feedback (finding_id);
CREATE INDEX test_runs_review_idx ON test_runs (review_id);
CREATE INDEX pull_requests_repo_state_idx ON pull_requests (repo_id, state, updated_at DESC);
CREATE INDEX audit_log_org_idx ON audit_log (org_id, at DESC);

-- A finding re-reported by a later review of the same PR supersedes the earlier row
-- (history is kept; listings and analytics show only the latest occurrence).
ALTER TABLE findings ADD COLUMN superseded_by UUID REFERENCES findings(id) ON DELETE SET NULL;
CREATE INDEX findings_live_idx ON findings (repo_id, status) WHERE superseded_by IS NULL;
