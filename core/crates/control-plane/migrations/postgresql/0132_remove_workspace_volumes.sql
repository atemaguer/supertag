DROP TABLE supertag_v2_workspace_mount_writes;
DROP TABLE supertag_v2_workspace_volumes;
ALTER TABLE supertag_v2_tags DROP COLUMN workspace_mounts;
ALTER TABLE supertag_v2_tasks DROP COLUMN workspace_mounts;
UPDATE supertag_v2_schema SET version=132 WHERE version=131;
