-- A Project's own settings: instructions an operator may change, and the Workspace its turns and
-- Work Sessions work in, an encoded WorkspaceSpec that is NULL while it uses its owner Tag's.
ALTER TABLE supertag_v2_projects ADD COLUMN instructions TEXT NOT NULL DEFAULT '';
ALTER TABLE supertag_v2_projects ADD COLUMN workspace BYTEA;
UPDATE supertag_v2_schema SET version=155 WHERE version=154;
