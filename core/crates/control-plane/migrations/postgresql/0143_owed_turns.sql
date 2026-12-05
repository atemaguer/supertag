-- A turn a Session is owed: a Work Session's report or an Objective's landing notice. It is
-- delivered when the Task that carries it succeeds. While its carrier failed, the next Task of
-- the same Session to be claimed carries it (as a joined message) and becomes its carrier.
CREATE TABLE supertag_v2_owed_turns (
    task_id TEXT PRIMARY KEY REFERENCES supertag_v2_tasks(task_id),
    tag_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    carrier_task_id TEXT NOT NULL REFERENCES supertag_v2_tasks(task_id),
    created_order BIGINT NOT NULL
);
CREATE INDEX supertag_v2_owed_turns_session
    ON supertag_v2_owed_turns (tag_id, session_id, created_order);
UPDATE supertag_v2_schema SET version=143 WHERE version=142;
