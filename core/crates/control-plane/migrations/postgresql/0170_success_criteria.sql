-- Retain the definition each observation measured, even after a target changes.
CREATE TABLE supertag_v2_success_criteria (
    subject TEXT NOT NULL,
    revision BIGINT NOT NULL,
    definition BYTEA NOT NULL,
    actor TEXT NOT NULL,
    created_at_ms BIGINT NOT NULL,
    wakes BIGINT NOT NULL DEFAULT 0,
    alerted BIGINT NOT NULL DEFAULT 0,
    PRIMARY KEY (subject, revision)
);
CREATE TABLE supertag_v2_criterion_observations (
    subject TEXT NOT NULL,
    revision BIGINT NOT NULL,
    event_id TEXT NOT NULL,
    observed_at_ms BIGINT NOT NULL,
    observation BYTEA NOT NULL,
    actor TEXT NOT NULL,
    received_at_ms BIGINT NOT NULL,
    wake_run_id TEXT,
    PRIMARY KEY (subject, revision, event_id),
    UNIQUE (subject, revision, observed_at_ms),
    FOREIGN KEY (subject, revision) REFERENCES supertag_v2_success_criteria(subject, revision)
);
UPDATE supertag_v2_schema SET version=170 WHERE version=169;
