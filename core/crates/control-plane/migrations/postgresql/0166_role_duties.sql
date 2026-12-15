-- Only pre-upgrade implicit Projects have a link. An issue requires operator review;
-- the other open links are waiting for previously accepted Runs to finish.
ALTER TABLE supertag_v2_standing_projects ADD COLUMN migration_issue TEXT;
UPDATE supertag_v2_schema SET version=166 WHERE version=165;
