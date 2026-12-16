CREATE TABLE supertag_v2_event_sources (
    id TEXT PRIMARY KEY, secret_ref TEXT NOT NULL, event_type TEXT NOT NULL,
    resource TEXT NOT NULL, revision BIGINT NOT NULL
);
CREATE TABLE supertag_v2_event_grants (
    source TEXT NOT NULL, tag_id TEXT NOT NULL, instructions TEXT, predicate TEXT,
    PRIMARY KEY(source, tag_id)
);
CREATE TABLE supertag_v2_event_changes (
    attempt_id TEXT NOT NULL, source TEXT NOT NULL, revision BIGINT NOT NULL,
    instructions TEXT, predicate TEXT, PRIMARY KEY(attempt_id, source)
);
CREATE TABLE supertag_v2_events (
    source TEXT NOT NULL, event_id TEXT NOT NULL, digest TEXT NOT NULL,
    received_ms BIGINT NOT NULL, runs TEXT NOT NULL, throttled TEXT NOT NULL,
    PRIMARY KEY(source, event_id)
);
CREATE INDEX supertag_v2_event_time ON supertag_v2_events(source,received_ms);
CREATE TABLE supertag_v2_event_wakes (
    source TEXT NOT NULL, tag_id TEXT NOT NULL, at_ms BIGINT NOT NULL, run_id TEXT PRIMARY KEY
);
CREATE INDEX supertag_v2_event_wake_time ON supertag_v2_event_wakes(at_ms, tag_id);
UPDATE supertag_v2_schema SET version=172 WHERE version=171;
