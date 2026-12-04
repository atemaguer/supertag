-- Task events may record a native tool call's policy decision (`TaskEventKind` 4,
-- `tool_decision`). SQLite cannot widen a CHECK, so the table is rebuilt with it.
PRAGMA defer_foreign_keys = ON;
CREATE TABLE supertag_v2_task_events_new (
    task_id TEXT NOT NULL REFERENCES supertag_v2_tasks(task_id),
    sequence BIGINT NOT NULL CHECK (sequence > 0),
    text TEXT NOT NULL,
    kind INTEGER NOT NULL DEFAULT 1 CHECK (kind IN (1, 2, 3, 4)),
    PRIMARY KEY (task_id, sequence)
);
INSERT INTO supertag_v2_task_events_new (task_id, sequence, text, kind)
SELECT task_id, sequence, text, kind FROM supertag_v2_task_events;
DROP TABLE supertag_v2_task_events;
ALTER TABLE supertag_v2_task_events_new RENAME TO supertag_v2_task_events;
UPDATE supertag_v2_schema SET version=140 WHERE version=139;
