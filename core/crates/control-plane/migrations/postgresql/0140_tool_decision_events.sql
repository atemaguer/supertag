-- Task events may record a native tool call's policy decision (`TaskEventKind` 4,
-- `tool_decision`).
ALTER TABLE supertag_v2_task_events DROP CONSTRAINT IF EXISTS supertag_v2_task_events_kind_check;
ALTER TABLE supertag_v2_task_events ADD CONSTRAINT supertag_v2_task_events_kind_check CHECK (kind IN (1, 2, 3, 4));
UPDATE supertag_v2_schema SET version=140 WHERE version=139;
