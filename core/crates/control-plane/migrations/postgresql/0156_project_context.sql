-- The Worker Host that holds a Project's context, a folder of plain files the host keeps: the
-- first host that ran a turn of the Project's conversation that may change it. NULL until then.
ALTER TABLE supertag_v2_projects ADD COLUMN context_host_id TEXT;
UPDATE supertag_v2_schema SET version=156 WHERE version=155;
