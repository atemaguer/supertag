ALTER TABLE supertag_v2_event_examples ADD COLUMN event_hash TEXT;
ALTER TABLE supertag_v2_event_examples ADD COLUMN imported BIGINT NOT NULL DEFAULT 0;
CREATE UNIQUE INDEX supertag_v2_example_identity ON supertag_v2_event_examples(source,event_hash);

CREATE TABLE supertag_v2_filter_tests (
    attempt_id TEXT NOT NULL, source TEXT NOT NULL, revision BIGINT NOT NULL,
    predicate TEXT NOT NULL, tested_ms BIGINT NOT NULL, samples BIGINT NOT NULL,
    matched BIGINT NOT NULL, imported BIGINT NOT NULL,
    PRIMARY KEY(attempt_id,source,predicate)
);
CREATE TABLE supertag_v2_subscription_history (
    position BIGINT PRIMARY KEY, source TEXT NOT NULL, tag_id TEXT NOT NULL,
    revision BIGINT NOT NULL, action TEXT NOT NULL, changed_ms BIGINT NOT NULL,
    instructions TEXT NOT NULL, predicate TEXT NOT NULL, run_id TEXT NOT NULL, project_id TEXT NOT NULL,
    tested_ms BIGINT, samples BIGINT, matched BIGINT, imported BIGINT
);
CREATE INDEX supertag_v2_subscription_changes ON supertag_v2_subscription_history(source,tag_id,position);
CREATE TABLE supertag_v2_subscription_deliveries (
    source TEXT NOT NULL, tag_id TEXT NOT NULL, event_id TEXT NOT NULL,
    received_ms BIGINT NOT NULL, outcome TEXT NOT NULL, run_id TEXT NOT NULL,
    change_position BIGINT NOT NULL, PRIMARY KEY(source,tag_id,event_id)
);
CREATE INDEX supertag_v2_subscription_recent ON supertag_v2_subscription_deliveries(source,tag_id,received_ms);
CREATE INDEX supertag_v2_subscription_expiry ON supertag_v2_subscription_deliveries(source,received_ms);
UPDATE supertag_v2_schema SET version=174 WHERE version=173;
