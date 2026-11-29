-- "Ask MANTIS": questions about a repository (optionally about one pull request),
-- answered from the indexed code. Threads are shared by the organization.
CREATE TABLE chat_threads (
    id          UUID PRIMARY KEY,
    org_id      UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    repo_id     UUID NOT NULL REFERENCES repositories(id) ON DELETE CASCADE,
    pr_id       UUID REFERENCES pull_requests(id) ON DELETE CASCADE,
    user_id     UUID REFERENCES users(id) ON DELETE SET NULL,
    -- 'dashboard' | 'github' (an `@mantis ask` comment)
    origin      TEXT NOT NULL DEFAULT 'dashboard' CHECK (origin IN ('dashboard','github','gitlab','bitbucket')),
    title       TEXT NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX chat_threads_repo_idx ON chat_threads (repo_id, updated_at DESC);

CREATE TABLE chat_messages (
    id          UUID PRIMARY KEY,
    thread_id   UUID NOT NULL REFERENCES chat_threads(id) ON DELETE CASCADE,
    role        TEXT NOT NULL CHECK (role IN ('user','assistant')),
    content     TEXT NOT NULL DEFAULT '',
    -- assistant: code locations the answer was grounded in [{path,start_line,end_line,cited}]
    sources     JSONB NOT NULL DEFAULT '[]'::jsonb,
    providers   TEXT[] NOT NULL DEFAULT '{}',
    status      TEXT NOT NULL DEFAULT 'done' CHECK (status IN ('pending','done','failed')),
    error       TEXT,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX chat_messages_thread_idx ON chat_messages (thread_id, created_at);

-- A `@mantis ask` question is stored once per source comment, so a retried
-- answer job reuses it instead of asking the model again.
ALTER TABLE chat_messages ADD COLUMN external_key TEXT UNIQUE;
-- An answer points at the question it answers (conversations can interleave).
ALTER TABLE chat_messages ADD COLUMN answer_to UUID REFERENCES chat_messages(id) ON DELETE CASCADE;
CREATE UNIQUE INDEX chat_messages_answer_to_idx ON chat_messages (answer_to) WHERE answer_to IS NOT NULL;
-- For an answer: the indexed commit it was answered from (citation links point there).
ALTER TABLE chat_messages ADD COLUMN source_sha TEXT;

-- One row per admitted question. Limits count these, so deleting a
-- conversation never gives the allowance back.
CREATE TABLE chat_usage (
    id          UUID PRIMARY KEY,
    org_id      UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX chat_usage_org_idx ON chat_usage (org_id, created_at);
CREATE INDEX chat_usage_created_idx ON chat_usage (created_at);
