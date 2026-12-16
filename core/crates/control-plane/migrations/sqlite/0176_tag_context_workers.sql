ALTER TABLE supertag_v2_tag_context ADD COLUMN work_sessions BIGINT NOT NULL DEFAULT 0;
UPDATE supertag_v2_schema SET version=176 WHERE version=175;
