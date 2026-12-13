-- Resource Sets are shared by identity. Only live bindings depend on the catalog.
CREATE TABLE supertag_v2_resource_sets (
    set_id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    revision BIGINT NOT NULL,
    payload BYTEA NOT NULL
);
ALTER TABLE supertag_v2_tags ADD COLUMN resource_set_ids TEXT NOT NULL DEFAULT '[]';
ALTER TABLE supertag_v2_teams ADD COLUMN resource_set_ids TEXT NOT NULL DEFAULT '[]';

-- Reverse index of the references on Tags, Roles and Teams, including the organization switch.
CREATE TABLE supertag_v2_resource_bindings (
    kind TEXT NOT NULL,
    holder TEXT NOT NULL,
    set_id TEXT NOT NULL REFERENCES supertag_v2_resource_sets(set_id),
    PRIMARY KEY (kind, holder, set_id)
);
CREATE INDEX supertag_v2_resource_bindings_set ON supertag_v2_resource_bindings(set_id);

-- Immutable reservations and first waits. Task lifecycle and cumulative usage determine settlement.
-- Deliberately independent of catalog deletion and recreation.
CREATE TABLE supertag_v2_resource_entries (
    entry_id TEXT NOT NULL,
    set_id TEXT NOT NULL,
    revision BIGINT NOT NULL,
    resource TEXT NOT NULL,
    unit TEXT NOT NULL,
    rule BYTEA NOT NULL,
    attempt_id TEXT REFERENCES supertag_v2_claims(attempt_id),
    blocked_by BYTEA,
    task_id TEXT NOT NULL REFERENCES supertag_v2_tasks(task_id),
    tag_id TEXT NOT NULL,
    recorded_at_ms BIGINT NOT NULL,
    CHECK ((attempt_id IS NULL) = (blocked_by IS NOT NULL)),
    PRIMARY KEY (set_id, entry_id),
    UNIQUE (attempt_id, set_id, resource, unit)
);
CREATE UNIQUE INDEX supertag_v2_resource_first_wait
    ON supertag_v2_resource_entries(set_id, revision, resource, unit, task_id)
    WHERE attempt_id IS NULL;
CREATE INDEX supertag_v2_resource_entries_pool
    ON supertag_v2_resource_entries(set_id, resource, unit, recorded_at_ms) WHERE attempt_id IS NOT NULL;

UPDATE supertag_v2_schema SET version=160 WHERE version=159;
