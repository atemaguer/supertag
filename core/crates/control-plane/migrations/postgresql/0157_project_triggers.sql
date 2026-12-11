-- A Trigger may name a Project: `project_id`, with `tag_id` its owner Tag and `session_id` NULL.
-- An accepted event is then the next turn of the Project's conversation.
ALTER TABLE supertag_v2_triggers ADD COLUMN project_id TEXT;

-- A delivery may be refused (outcome 5) with the `reason`, such as a completed Project.
ALTER TABLE supertag_v2_trigger_deliveries ADD COLUMN reason TEXT;
ALTER TABLE supertag_v2_trigger_deliveries DROP CONSTRAINT IF EXISTS supertag_v2_trigger_deliveries_outcome_check;
ALTER TABLE supertag_v2_trigger_deliveries ADD CONSTRAINT supertag_v2_trigger_deliveries_outcome_check CHECK (outcome BETWEEN 1 AND 5);
UPDATE supertag_v2_schema SET version=157 WHERE version=156;
