-- Local releases used version 177 for either capacity recovery or maintenance. Keep both.
-- A resource a maintenance controller could not settle, until it settles. The controller goes on
-- to the others, tries this one again at retry_at_ms, and says so once (reported_at_ms).
CREATE TABLE IF NOT EXISTS supertag_v2_maintenance_failures (
    controller TEXT NOT NULL,
    resource_id TEXT NOT NULL,
    error TEXT NOT NULL,
    failures BIGINT NOT NULL CHECK (failures > 0),
    first_failed_at_ms BIGINT NOT NULL,
    last_failed_at_ms BIGINT NOT NULL,
    retry_at_ms BIGINT NOT NULL,
    reported_at_ms BIGINT,
    PRIMARY KEY (controller, resource_id)
);
CREATE INDEX IF NOT EXISTS supertag_v2_maintenance_failures_unreported
    ON supertag_v2_maintenance_failures(first_failed_at_ms) WHERE reported_at_ms IS NULL;
CREATE TABLE IF NOT EXISTS supertag_v2_work_session_capacity (
    project_id TEXT PRIMARY KEY REFERENCES supertag_v2_projects(project_id),
    tag_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    source_run_id TEXT NOT NULL REFERENCES supertag_v2_runs(run_id),
    wait_order BIGINT NOT NULL UNIQUE,
    reported_blocked BIGINT NOT NULL DEFAULT 0,
    wake_run_id TEXT UNIQUE REFERENCES supertag_v2_runs(run_id)
);
UPDATE supertag_v2_schema SET version=180 WHERE version=179;
