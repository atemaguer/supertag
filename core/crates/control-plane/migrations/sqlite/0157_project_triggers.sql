-- A Trigger may name a Project: `project_id`, with `tag_id` its owner Tag and `session_id` NULL.
-- An accepted event is then the next turn of the Project's conversation.
ALTER TABLE supertag_v2_triggers ADD COLUMN project_id TEXT;

-- A delivery may be refused (outcome 5) with the `reason`, such as a completed Project. SQLite
-- cannot widen a CHECK, so the table is rebuilt with it.
PRAGMA defer_foreign_keys = ON;
CREATE TABLE supertag_v2_trigger_deliveries_new (
    delivery_id TEXT PRIMARY KEY,
    trigger_id TEXT NOT NULL REFERENCES supertag_v2_triggers(trigger_id),
    outcome SMALLINT NOT NULL CHECK (outcome BETWEEN 1 AND 5),
    received_at_ms BIGINT NOT NULL,
    dedupe_id TEXT,
    task_id TEXT REFERENCES supertag_v2_tasks(task_id),
    body_bytes BIGINT NOT NULL,
    reason TEXT
);
INSERT INTO supertag_v2_trigger_deliveries_new (delivery_id, trigger_id, outcome, received_at_ms, dedupe_id, task_id, body_bytes)
SELECT delivery_id, trigger_id, outcome, received_at_ms, dedupe_id, task_id, body_bytes FROM supertag_v2_trigger_deliveries;
DROP TABLE supertag_v2_trigger_deliveries;
ALTER TABLE supertag_v2_trigger_deliveries_new RENAME TO supertag_v2_trigger_deliveries;
CREATE INDEX supertag_v2_trigger_deliveries_recent ON supertag_v2_trigger_deliveries (trigger_id, received_at_ms);
CREATE INDEX supertag_v2_trigger_deliveries_dedupe ON supertag_v2_trigger_deliveries (trigger_id, dedupe_id);
UPDATE supertag_v2_schema SET version=157 WHERE version=156;
