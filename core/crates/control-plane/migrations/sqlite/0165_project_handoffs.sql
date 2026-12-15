-- One editable proposal per visible source Run and requester. Completing it links
-- the original result in place, without changing the Run's audience or Session.
CREATE TABLE supertag_v2_project_handoffs (
    token TEXT PRIMARY KEY,
    scope TEXT NOT NULL,
    source_run_id TEXT NOT NULL REFERENCES supertag_v2_runs(run_id),
    outcome TEXT NOT NULL,
    expires_at_ms BIGINT NOT NULL,
    project_id TEXT UNIQUE REFERENCES supertag_v2_projects(project_id),
    UNIQUE (source_run_id, scope)
);
UPDATE supertag_v2_schema SET version=165 WHERE version=164;
