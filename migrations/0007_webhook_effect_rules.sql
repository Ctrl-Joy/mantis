-- `@mantis remember` creates a rule, not a job: record it as a delivery
-- effect too, so a redelivery reuses the rule instead of adding another.
ALTER TABLE webhook_effects ALTER COLUMN job_id DROP NOT NULL;
ALTER TABLE webhook_effects ADD COLUMN rule_id UUID REFERENCES rules(id) ON DELETE SET NULL;
