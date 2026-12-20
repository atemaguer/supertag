CREATE TABLE supertag_v2_work_session_capacity (
    project_id TEXT PRIMARY KEY REFERENCES supertag_v2_projects(project_id),
    tag_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    source_run_id TEXT NOT NULL REFERENCES supertag_v2_runs(run_id),
    wait_order BIGINT NOT NULL UNIQUE,
    reported_blocked BIGINT NOT NULL DEFAULT 0,
    wake_run_id TEXT UNIQUE REFERENCES supertag_v2_runs(run_id)
);
UPDATE supertag_v2_schema SET version=177 WHERE version=176;
