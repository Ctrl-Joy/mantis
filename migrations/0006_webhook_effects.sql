-- Jobs a webhook delivery has enqueued, so a redelivery of a failed (or
-- stuck) delivery finishes the steps that did not happen instead of
-- repeating the ones that did (e.g. a second forced review).
CREATE TABLE webhook_effects (
    delivery_id TEXT NOT NULL REFERENCES webhook_deliveries(delivery_id) ON DELETE CASCADE,
    effect      TEXT NOT NULL,            -- '<n>:<job kind>': the n-th enqueue of the handler
    job_id      UUID NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (delivery_id, effect)
);
