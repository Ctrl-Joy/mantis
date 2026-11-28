-- MANTIS initial schema. Owned by mantis-db; other crates read/write through mantis-db queries.
CREATE EXTENSION IF NOT EXISTS vector;
CREATE EXTENSION IF NOT EXISTS pg_trgm;

-- ───────────── identity & access ─────────────
CREATE TABLE orgs (
    id          UUID PRIMARY KEY,
    name        TEXT NOT NULL,
    slug        TEXT NOT NULL UNIQUE,
    settings    JSONB NOT NULL DEFAULT '{}'::jsonb,   -- org-level ReviewConfig overrides
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE users (
    id           UUID PRIMARY KEY,
    login        TEXT NOT NULL UNIQUE,
    name         TEXT,
    email        TEXT,
    avatar_url   TEXT,
    github_id    BIGINT UNIQUE,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE memberships (
    org_id   UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    user_id  UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    role     TEXT NOT NULL CHECK (role IN ('owner','admin','member','viewer')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (org_id, user_id)
);

CREATE TABLE sessions (
    id          TEXT PRIMARY KEY,                    -- sha256 of the cookie token, never the token itself
    user_id     UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    expires_at  TIMESTAMPTZ NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Server-side only. Encrypted at rest with MANTIS_SECRET_KEY; never serialized to the API.
CREATE TABLE credentials (
    id           UUID PRIMARY KEY,
    org_id       UUID REFERENCES orgs(id) ON DELETE CASCADE,
    user_id      UUID REFERENCES users(id) ON DELETE CASCADE,
    provider     TEXT NOT NULL,                      -- github_oauth | github_installation | ...
    ciphertext   BYTEA NOT NULL,
    nonce        BYTEA NOT NULL,
    expires_at   TIMESTAMPTZ,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE integrations (
    id          UUID PRIMARY KEY,
    org_id      UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    provider    TEXT NOT NULL,                       -- github | gitlab | bitbucket
    external_id TEXT,                                -- e.g. GitHub App installation id
    account     TEXT,                                -- installation account login
    status      TEXT NOT NULL DEFAULT 'active',
    config      JSONB NOT NULL DEFAULT '{}'::jsonb,  -- non-secret only
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (provider, external_id)
);

-- ───────────── repositories & index ─────────────
CREATE TABLE repositories (
    id               UUID PRIMARY KEY,
    org_id           UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    integration_id   UUID REFERENCES integrations(id) ON DELETE SET NULL,
    provider         TEXT NOT NULL,                  -- github | gitlab | bitbucket | local
    owner            TEXT NOT NULL,
    name             TEXT NOT NULL,
    clone_url        TEXT NOT NULL,                  -- for provider=local: filesystem path
    default_branch   TEXT NOT NULL DEFAULT 'main',
    external_id      TEXT,
    private          BOOLEAN NOT NULL DEFAULT true,
    status           TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','indexing','ready','failed','disabled')),
    last_indexed_sha TEXT,
    last_indexed_at  TIMESTAMPTZ,
    settings         JSONB NOT NULL DEFAULT '{}'::jsonb,   -- repo-level ReviewConfig overrides
    stats            JSONB NOT NULL DEFAULT '{}'::jsonb,   -- files, symbols, edges, languages
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (provider, owner, name)
);

CREATE TABLE index_runs (
    id           UUID PRIMARY KEY,
    repo_id      UUID NOT NULL REFERENCES repositories(id) ON DELETE CASCADE,
    commit_sha   TEXT NOT NULL,
    base_sha     TEXT,                               -- previous indexed sha for incremental runs
    mode         TEXT NOT NULL CHECK (mode IN ('full','incremental')),
    status       TEXT NOT NULL CHECK (status IN ('queued','running','succeeded','failed')),
    files_total  INT NOT NULL DEFAULT 0,
    files_parsed INT NOT NULL DEFAULT 0,
    files_skipped INT NOT NULL DEFAULT 0,
    symbols      INT NOT NULL DEFAULT 0,
    edges        INT NOT NULL DEFAULT 0,
    error        TEXT,
    started_at   TIMESTAMPTZ,
    finished_at  TIMESTAMPTZ,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Index state reflects the repo's default-branch head (last_indexed_sha).
-- PR heads are analyzed on the fly by the intel crate overlaying changed files.
CREATE TABLE files (
    repo_id      UUID NOT NULL REFERENCES repositories(id) ON DELETE CASCADE,
    path         TEXT NOT NULL,
    language     TEXT NOT NULL,
    content_hash TEXT NOT NULL,
    line_count   INT NOT NULL,
    size_bytes   INT NOT NULL,
    parse_errors INT NOT NULL DEFAULT 0,
    summary      TEXT,
    parsed       JSONB NOT NULL,                     -- mantis_core::ParsedFile; graph is rebuilt from these
    PRIMARY KEY (repo_id, path)
);

CREATE TABLE symbols (
    repo_id        UUID NOT NULL REFERENCES repositories(id) ON DELETE CASCADE,
    symbol_key     TEXT NOT NULL,                    -- Symbol.id
    name           TEXT NOT NULL,
    qualified_name TEXT NOT NULL,
    kind           TEXT NOT NULL,
    language       TEXT NOT NULL,
    path           TEXT NOT NULL,
    start_line     INT NOT NULL,
    end_line       INT NOT NULL,
    signature      TEXT,
    doc            TEXT,
    parent_key     TEXT,
    exported       BOOLEAN NOT NULL DEFAULT false,
    PRIMARY KEY (repo_id, symbol_key)
);
CREATE INDEX symbols_name_idx ON symbols (repo_id, name);
CREATE INDEX symbols_path_idx ON symbols (repo_id, path);
CREATE INDEX symbols_name_trgm ON symbols USING gin (name gin_trgm_ops);

CREATE TABLE edges (
    repo_id    UUID NOT NULL REFERENCES repositories(id) ON DELETE CASCADE,
    from_key   TEXT NOT NULL,
    to_key     TEXT NOT NULL,
    kind       TEXT NOT NULL,
    site_path  TEXT,
    site_line  INT,
    resolved   BOOLEAN NOT NULL DEFAULT false
);
CREATE INDEX edges_from_idx ON edges (repo_id, from_key);
CREATE INDEX edges_to_idx ON edges (repo_id, to_key);
CREATE INDEX edges_site_idx ON edges (repo_id, site_path);

CREATE TABLE code_chunks (
    id          BIGSERIAL PRIMARY KEY,
    repo_id     UUID NOT NULL REFERENCES repositories(id) ON DELETE CASCADE,
    path        TEXT NOT NULL,
    start_line  INT NOT NULL,
    end_line    INT NOT NULL,
    symbol_key  TEXT,
    content     TEXT NOT NULL,
    tsv         tsvector GENERATED ALWAYS AS (to_tsvector('simple', content)) STORED,
    embedding   vector(384)                          -- optional; NULL until an embedding provider is configured
);
CREATE INDEX code_chunks_repo_path ON code_chunks (repo_id, path);
CREATE INDEX code_chunks_tsv ON code_chunks USING gin (tsv);

CREATE TABLE knowledge_docs (
    id          UUID PRIMARY KEY,
    repo_id     UUID NOT NULL REFERENCES repositories(id) ON DELETE CASCADE,
    slug        TEXT NOT NULL,                       -- 'index', 'module:src/auth', 'conventions', 'instructions:AGENTS.md'
    kind        TEXT NOT NULL CHECK (kind IN ('index','module','flow','conventions','instructions','reverts')),
    title       TEXT NOT NULL,
    content     TEXT NOT NULL,                       -- markdown
    generated_by TEXT NOT NULL,                      -- 'static' | 'mock:...' | 'anthropic:...' | 'user'
    source_sha  TEXT,
    edited_by   UUID REFERENCES users(id),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (repo_id, slug)
);

-- ───────────── pull requests & reviews ─────────────
CREATE TABLE pull_requests (
    id          UUID PRIMARY KEY,
    repo_id     UUID NOT NULL REFERENCES repositories(id) ON DELETE CASCADE,
    number      INT NOT NULL,
    title       TEXT NOT NULL,
    body        TEXT NOT NULL DEFAULT '',
    author      TEXT NOT NULL,
    base_ref    TEXT NOT NULL,
    head_ref    TEXT NOT NULL,
    base_sha    TEXT NOT NULL,
    head_sha    TEXT NOT NULL,
    state       TEXT NOT NULL CHECK (state IN ('open','closed','merged')),
    draft       BOOLEAN NOT NULL DEFAULT false,
    url         TEXT,
    labels      TEXT[] NOT NULL DEFAULT '{}',
    additions   INT NOT NULL DEFAULT 0,
    deletions   INT NOT NULL DEFAULT 0,
    changed_files INT NOT NULL DEFAULT 0,
    opened_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    merged_at   TIMESTAMPTZ,
    closed_at   TIMESTAMPTZ,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    summary_comment_id TEXT,                         -- SCM id of our summary comment (for in-place updates)
    UNIQUE (repo_id, number)
);

CREATE TABLE reviews (
    id           UUID PRIMARY KEY,
    pr_id        UUID NOT NULL REFERENCES pull_requests(id) ON DELETE CASCADE,
    repo_id      UUID NOT NULL REFERENCES repositories(id) ON DELETE CASCADE,
    head_sha     TEXT NOT NULL,
    base_sha     TEXT NOT NULL,
    trigger      TEXT NOT NULL CHECK (trigger IN ('opened','pushed','manual','mention','api')),
    status       TEXT NOT NULL CHECK (status IN ('queued','running','succeeded','failed','cancelled')),
    summary      TEXT,
    file_summaries JSONB NOT NULL DEFAULT '[]'::jsonb,
    merge_score  SMALLINT,
    diagram      TEXT,
    stats        JSONB NOT NULL DEFAULT '{}'::jsonb,
    providers    TEXT[] NOT NULL DEFAULT '{}',        -- every provider id used; 'mock:*' marks mock analysis
    posted       BOOLEAN NOT NULL DEFAULT false,
    error        TEXT,
    started_at   TIMESTAMPTZ,
    finished_at  TIMESTAMPTZ,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX reviews_pr_idx ON reviews (pr_id, created_at DESC);

CREATE TABLE agent_tasks (
    id           UUID PRIMARY KEY,
    review_id    UUID NOT NULL REFERENCES reviews(id) ON DELETE CASCADE,
    agent        TEXT NOT NULL,
    scope        JSONB NOT NULL,
    objective    TEXT NOT NULL,
    depends_on   UUID[] NOT NULL DEFAULT '{}',
    status       TEXT NOT NULL,
    attempt      INT NOT NULL DEFAULT 1,
    findings     INT NOT NULL DEFAULT 0,
    notes        JSONB NOT NULL DEFAULT '[]'::jsonb,
    error        TEXT,
    started_at   TIMESTAMPTZ,
    finished_at  TIMESTAMPTZ,
    duration_ms  BIGINT
);
CREATE INDEX agent_tasks_review_idx ON agent_tasks (review_id);

CREATE TABLE agent_events (
    id        BIGSERIAL PRIMARY KEY,
    task_id   UUID NOT NULL REFERENCES agent_tasks(id) ON DELETE CASCADE,
    at        TIMESTAMPTZ NOT NULL,
    step      JSONB NOT NULL
);
CREATE INDEX agent_events_task_idx ON agent_events (task_id, id);

CREATE TABLE findings (
    id            UUID PRIMARY KEY,
    review_id     UUID NOT NULL REFERENCES reviews(id) ON DELETE CASCADE,
    pr_id         UUID NOT NULL REFERENCES pull_requests(id) ON DELETE CASCADE,
    repo_id       UUID NOT NULL REFERENCES repositories(id) ON DELETE CASCADE,
    fingerprint   TEXT NOT NULL,
    title         TEXT NOT NULL,
    body          TEXT NOT NULL,
    category      TEXT NOT NULL,
    severity      TEXT NOT NULL,
    confidence    REAL NOT NULL,
    source        TEXT NOT NULL CHECK (source IN ('llm','static','runtime_reproduced')),
    path          TEXT NOT NULL,
    start_line    INT NOT NULL,
    end_line      INT NOT NULL,
    related       JSONB NOT NULL DEFAULT '[]'::jsonb,
    evidence      JSONB NOT NULL DEFAULT '[]'::jsonb,
    suggested_fix JSONB,
    agents        TEXT[] NOT NULL DEFAULT '{}',
    provider      TEXT,
    rule_id       TEXT,
    status        TEXT NOT NULL CHECK (status IN ('open','resolved','dismissed','rejected')),
    validation    JSONB,
    posted_comment_id TEXT,
    resolved_at   TIMESTAMPTZ,
    resolved_by_review UUID REFERENCES reviews(id),
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX findings_review_idx ON findings (review_id);
CREATE INDEX findings_pr_fp_idx ON findings (pr_id, fingerprint);
CREATE INDEX findings_repo_idx ON findings (repo_id, created_at DESC);

CREATE TABLE finding_feedback (
    id          UUID PRIMARY KEY,
    finding_id  UUID NOT NULL REFERENCES findings(id) ON DELETE CASCADE,
    user_id     UUID REFERENCES users(id),
    external_user TEXT,                              -- SCM login when feedback came via reaction
    kind        TEXT NOT NULL CHECK (kind IN ('upvote','downvote','addressed','dismissed','reply')),
    comment     TEXT,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Per-category learning counters (made / addressed / reactions), feeding noise suppression.
CREATE TABLE learning_stats (
    repo_id    UUID NOT NULL REFERENCES repositories(id) ON DELETE CASCADE,
    category   TEXT NOT NULL,
    made       INT NOT NULL DEFAULT 0,
    addressed  INT NOT NULL DEFAULT 0,
    upvotes    INT NOT NULL DEFAULT 0,
    downvotes  INT NOT NULL DEFAULT 0,
    PRIMARY KEY (repo_id, category)
);

CREATE TABLE rules (
    id          UUID PRIMARY KEY,
    org_id      UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    repo_id     UUID REFERENCES repositories(id) ON DELETE CASCADE,  -- NULL = org-wide
    text        TEXT NOT NULL,
    scope       TEXT[] NOT NULL DEFAULT '{}',
    severity    TEXT NOT NULL DEFAULT 'medium',
    enabled     BOOLEAN NOT NULL DEFAULT true,
    origin      TEXT NOT NULL DEFAULT 'user',
    hits        INT NOT NULL DEFAULT 0,
    created_by  UUID REFERENCES users(id),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- ───────────── testing sandbox ─────────────
CREATE TABLE test_runs (
    id            UUID PRIMARY KEY,
    review_id     UUID REFERENCES reviews(id) ON DELETE CASCADE,
    repo_id       UUID NOT NULL REFERENCES repositories(id) ON DELETE CASCADE,
    finding_fingerprint TEXT,
    kind          TEXT NOT NULL CHECK (kind IN ('existing_suite','generated_test','reproduction')),
    image         TEXT NOT NULL,
    command       TEXT NOT NULL,
    generated_code TEXT,
    status        TEXT NOT NULL CHECK (status IN ('queued','running','passed','failed','error','blocked','skipped')),
    exit_code     INT,
    stdout        TEXT,
    stderr        TEXT,
    blocker       TEXT,                              -- why it could not run (honest reporting, never a pass)
    duration_ms   BIGINT,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    finished_at   TIMESTAMPTZ
);

-- ───────────── jobs & webhooks ─────────────
-- Durable queue: workers claim with SELECT ... FOR UPDATE SKIP LOCKED.
CREATE TABLE jobs (
    id           UUID PRIMARY KEY,
    kind         TEXT NOT NULL,                      -- index_repo | review_pr | sync_pr | rebuild_knowledge | ...
    payload      JSONB NOT NULL,
    status       TEXT NOT NULL CHECK (status IN ('queued','running','succeeded','failed','cancelled')),
    priority     SMALLINT NOT NULL DEFAULT 0,
    attempts     INT NOT NULL DEFAULT 0,
    max_attempts INT NOT NULL DEFAULT 3,
    run_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    locked_by    TEXT,
    locked_at    TIMESTAMPTZ,
    dedupe_key   TEXT,                               -- e.g. 'review:<pr>:<sha>' prevents duplicate enqueues
    last_error   TEXT,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    finished_at  TIMESTAMPTZ
);
CREATE INDEX jobs_claim_idx ON jobs (status, run_at, priority DESC);
CREATE UNIQUE INDEX jobs_dedupe_active ON jobs (dedupe_key) WHERE dedupe_key IS NOT NULL AND status IN ('queued','running');

CREATE TABLE webhook_deliveries (
    delivery_id  TEXT PRIMARY KEY,                   -- X-GitHub-Delivery; idempotency
    provider     TEXT NOT NULL,
    event        TEXT NOT NULL,
    action       TEXT,
    repo_full_name TEXT,
    payload      JSONB NOT NULL,
    status       TEXT NOT NULL DEFAULT 'received',   -- received | processed | ignored | failed
    detail       TEXT,
    received_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE audit_log (
    id         BIGSERIAL PRIMARY KEY,
    org_id     UUID REFERENCES orgs(id) ON DELETE CASCADE,
    user_id    UUID REFERENCES users(id),
    action     TEXT NOT NULL,
    target     TEXT,
    detail     JSONB,
    at         TIMESTAMPTZ NOT NULL DEFAULT now()
);
