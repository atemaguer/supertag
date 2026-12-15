-- State 5 is cancelled. Seed claim history from the only holder known before this upgrade.
ALTER TABLE supertag_v2_project_tasks
    DROP CONSTRAINT supertag_v2_project_tasks_state_check,
    ADD CHECK (state BETWEEN 1 AND 5),
    ADD COLUMN revision BIGINT NOT NULL DEFAULT 1,
    ADD COLUMN holder_session_ids TEXT NOT NULL DEFAULT '[]';
UPDATE supertag_v2_project_tasks SET holder_session_ids=json_build_array(owner_session_id)::text WHERE owner_session_id IS NOT NULL;
UPDATE supertag_v2_schema SET version=163 WHERE version=162;
