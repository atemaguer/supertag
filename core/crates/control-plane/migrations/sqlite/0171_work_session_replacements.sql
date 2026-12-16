CREATE TABLE supertag_v2_work_session_replacements (
    original_session_id TEXT PRIMARY KEY NOT NULL REFERENCES supertag_v2_work_sessions(work_session_id),
    replacement_session_id TEXT NOT NULL REFERENCES supertag_v2_work_sessions(work_session_id),
    project_id TEXT NOT NULL REFERENCES supertag_v2_projects(project_id),
    original_commit TEXT NOT NULL,
    replacement_commit TEXT NOT NULL,
    recorded_by_run_id TEXT NOT NULL REFERENCES supertag_v2_runs(run_id),
    recorded_at_ms BIGINT NOT NULL
);
UPDATE supertag_v2_schema SET version=171 WHERE version=170;
