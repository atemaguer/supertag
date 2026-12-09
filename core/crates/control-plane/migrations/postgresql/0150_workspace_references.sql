-- Workspace references: other Workspaces a Tag's Tasks read beside their own. The Tag keeps them
-- as configured and each Task its resolved copy, both an encoded WorkspaceReferences list.
ALTER TABLE supertag_v2_tags ADD COLUMN workspace_references BYTEA;
ALTER TABLE supertag_v2_tasks ADD COLUMN workspace_references BYTEA;
-- A Session pins each remote reference as it pins its Workspace: one pin per Workspace, where
-- '' is the Task's own Workspace.
ALTER TABLE supertag_v2_workspace_source_pins ADD COLUMN workspace_id TEXT NOT NULL DEFAULT '';
ALTER TABLE supertag_v2_workspace_source_pins DROP CONSTRAINT supertag_v2_workspace_source_pins_tag_id_session_id_key;
ALTER TABLE supertag_v2_workspace_source_pins ADD CONSTRAINT supertag_v2_workspace_source_pins_session_workspace UNIQUE (tag_id, session_id, workspace_id);
UPDATE supertag_v2_schema SET version=150 WHERE version=149;
