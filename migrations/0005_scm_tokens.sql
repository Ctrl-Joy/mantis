-- GitLab / Bitbucket repositories are connected with an access token. Each
-- connection is an `integrations` row (provider gitlab|bitbucket, external_id
-- = "owner/name"); its token is an encrypted `credentials` row linked here.
ALTER TABLE credentials ADD COLUMN integration_id UUID REFERENCES integrations(id) ON DELETE CASCADE;
CREATE UNIQUE INDEX credentials_integration_idx ON credentials (integration_id) WHERE integration_id IS NOT NULL;
