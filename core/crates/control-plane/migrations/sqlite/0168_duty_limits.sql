-- A duty's limits follow its identity across edits, retirement and reassignment.
CREATE TABLE supertag_v2_duty_limits (
    role_id TEXT NOT NULL,
    responsibility_id TEXT NOT NULL,
    requires_cost BIGINT NOT NULL,
    requires_tasks BIGINT NOT NULL,
    PRIMARY KEY (role_id, responsibility_id)
);
CREATE TABLE supertag_v2_duty_runs (
    run_id TEXT PRIMARY KEY REFERENCES supertag_v2_runs(run_id),
    role_id TEXT NOT NULL,
    responsibility_id TEXT NOT NULL,
    role_revision BIGINT NOT NULL,
    tag_id TEXT NOT NULL,
    ordinal BIGINT NOT NULL,
    UNIQUE (role_id, responsibility_id, ordinal)
);
UPDATE supertag_v2_schema SET version=168 WHERE version=167;
