-- A Trigger lets another system wake a Tag: a Gateway checks a signed event against the secret in
-- `secret_file`, a path on its own machine (the database never holds the secret), and the Control
-- Plane records each delivery and queues an ordinary Task for an accepted one. `session_id` is the
-- Session every event continues, NULL for a new Session per event. `enabled` is 0 or 1.
CREATE TABLE supertag_v2_triggers (
    trigger_id TEXT PRIMARY KEY,
    tag_id TEXT NOT NULL REFERENCES supertag_v2_tags(tag_id),
    session_id TEXT,
    secret_file TEXT NOT NULL,
    dedupe TEXT,
    prompt TEXT NOT NULL,
    filter TEXT,
    enabled SMALLINT NOT NULL CHECK (enabled IN (0, 1)),
    revision BIGINT NOT NULL,
    created_at_ms BIGINT NOT NULL,
    updated_at_ms BIGINT NOT NULL
);
CREATE INDEX supertag_v2_triggers_tag ON supertag_v2_triggers (tag_id);

-- One row per event a Gateway delivered. Outcomes: 1 accepted (it queued `task_id`), 2 filtered,
-- 3 duplicate, 4 bad signature. An accepted row's `dedupe_id` makes a later event with the same ID
-- a duplicate for 7 days; rows older than that, and all but the newest 100 that queued no turn,
-- are dropped as new ones arrive.
CREATE TABLE supertag_v2_trigger_deliveries (
    delivery_id TEXT PRIMARY KEY,
    trigger_id TEXT NOT NULL REFERENCES supertag_v2_triggers(trigger_id),
    outcome SMALLINT NOT NULL CHECK (outcome BETWEEN 1 AND 4),
    received_at_ms BIGINT NOT NULL,
    dedupe_id TEXT,
    task_id TEXT REFERENCES supertag_v2_tasks(task_id),
    body_bytes BIGINT NOT NULL
);
CREATE INDEX supertag_v2_trigger_deliveries_recent ON supertag_v2_trigger_deliveries (trigger_id, received_at_ms);
CREATE INDEX supertag_v2_trigger_deliveries_dedupe ON supertag_v2_trigger_deliveries (trigger_id, dedupe_id);

UPDATE supertag_v2_schema SET version=146 WHERE version=145;
