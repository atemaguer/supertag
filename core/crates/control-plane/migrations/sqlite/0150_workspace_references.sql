-- Workspace references: other Workspaces a Tag's Tasks read beside their own. The Tag keeps them
-- as configured and each Task its resolved copy, both an encoded WorkspaceReferences list.
ALTER TABLE supertag_v2_tags ADD COLUMN workspace_references BLOB;
ALTER TABLE supertag_v2_tasks ADD COLUMN workspace_references BLOB;
-- A Session pins each remote reference as it pins its Workspace: one pin per Workspace, where
-- '' is the Task's own Workspace.
CREATE TABLE supertag_v2_workspace_source_pins_next (
    pin_id TEXT PRIMARY KEY,
    tag_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    workspace_id TEXT NOT NULL DEFAULT '',
    selector BLOB NOT NULL,
    selector_digest TEXT NOT NULL,
    resolved BLOB,
    created_order BIGINT NOT NULL UNIQUE,
    UNIQUE(tag_id, session_id, workspace_id)
);
INSERT INTO supertag_v2_workspace_source_pins_next
    (pin_id, tag_id, session_id, workspace_id, selector, selector_digest, resolved, created_order)
    SELECT pin_id, tag_id, session_id, '', selector, selector_digest, resolved, created_order
    FROM supertag_v2_workspace_source_pins;
DROP TABLE supertag_v2_workspace_source_pins;
ALTER TABLE supertag_v2_workspace_source_pins_next RENAME TO supertag_v2_workspace_source_pins;
UPDATE supertag_v2_schema SET version=150 WHERE version=149;
