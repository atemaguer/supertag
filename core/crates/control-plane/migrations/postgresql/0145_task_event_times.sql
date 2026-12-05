-- When the Control Plane recorded each Task event; NULL for an event recorded before it kept the
-- time. Task reads find a Task's Attempts by Task.
ALTER TABLE supertag_v2_task_events ADD COLUMN recorded_at_ms BIGINT;
CREATE INDEX supertag_v2_claims_task ON supertag_v2_claims (task_id);
UPDATE supertag_v2_schema SET version=145 WHERE version=144;
