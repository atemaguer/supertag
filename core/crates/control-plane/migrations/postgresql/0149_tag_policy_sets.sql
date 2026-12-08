-- The Permission Sets and Context Sets a Tag holds itself, outside any Role: JSON arrays of Set
-- IDs, sorted.
ALTER TABLE supertag_v2_tags ADD COLUMN permission_set_ids TEXT NOT NULL DEFAULT '[]';
ALTER TABLE supertag_v2_tags ADD COLUMN context_set_ids TEXT NOT NULL DEFAULT '[]';
UPDATE supertag_v2_schema SET version=149 WHERE version=148;
