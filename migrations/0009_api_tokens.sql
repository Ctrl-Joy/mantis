-- Service API tokens: non-interactive credentials for other services (e.g. GRYFYN)
-- sent as `Authorization: Bearer mantis_<hex>`. Only sha256(token) is stored.
-- A token acts as the user who created it, in one org, with at most `role`
-- (never more than that user's current role there). Revoked tokens stay for audit.
CREATE TABLE api_tokens (
    id           UUID PRIMARY KEY,
    org_id       UUID NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    user_id      UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name         TEXT NOT NULL,
    token_hash   TEXT NOT NULL UNIQUE,
    role         TEXT NOT NULL CHECK (role IN ('admin', 'member', 'viewer')),
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_used_at TIMESTAMPTZ,
    expires_at   TIMESTAMPTZ,
    revoked_at   TIMESTAMPTZ
);
CREATE INDEX api_tokens_org_idx ON api_tokens (org_id);
