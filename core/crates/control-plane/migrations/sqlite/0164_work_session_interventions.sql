-- A person's intervention is visible through the affected child Run's audience.
-- Keep the content on the Run, including any queued follow-up.
CREATE TABLE supertag_v2_work_session_interventions (
    created_order BIGINT PRIMARY KEY NOT NULL,
    work_session_id TEXT NOT NULL REFERENCES supertag_v2_work_sessions(work_session_id),
    run_id TEXT NOT NULL REFERENCES supertag_v2_runs(run_id),
    actor TEXT NOT NULL,
    action TEXT NOT NULL,
    at_ms BIGINT NOT NULL
);
CREATE INDEX supertag_v2_work_session_interventions_recent
    ON supertag_v2_work_session_interventions (work_session_id, created_order);
UPDATE supertag_v2_schema SET version=164 WHERE version=163;
