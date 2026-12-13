-- A conflict warning that woke a Session: the machine that maps its Workspace read the warning
-- from the operator's mascc while the Session was not running, and the Session took the turn
-- task_id for it. A warning wakes a Session at most once, so the row is never removed.
CREATE TABLE supertag_v2_session_conflict_wakes (
    tag_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    warning_id TEXT NOT NULL,
    task_id TEXT NOT NULL REFERENCES supertag_v2_tasks(task_id),
    woken_at_ms BIGINT NOT NULL,
    PRIMARY KEY (tag_id, session_id, warning_id)
);
CREATE INDEX supertag_v2_session_conflict_wakes_task
    ON supertag_v2_session_conflict_wakes(task_id);

UPDATE supertag_v2_schema SET version=159 WHERE version=158;
