-- Follow-up Tasks started because a Workspace's check failed on a Session's merge. Three in a
-- row since the Session's last other Task, and the next failure waits for a person.
CREATE TABLE supertag_v2_landing_check_failures (
    task_id TEXT PRIMARY KEY REFERENCES supertag_v2_tasks(task_id),
    work_session_id TEXT NOT NULL REFERENCES supertag_v2_work_sessions(work_session_id)
);
CREATE INDEX supertag_v2_landing_check_failures_session
    ON supertag_v2_landing_check_failures (work_session_id);
UPDATE supertag_v2_schema SET version=134 WHERE version=133;
