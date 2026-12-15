-- State 5 is cancelled. Seed claim history from the only holder known before this upgrade.
ALTER TABLE supertag_v2_project_tasks RENAME TO supertag_v2_project_tasks_old;
CREATE TABLE supertag_v2_project_tasks (
    project_id TEXT NOT NULL REFERENCES supertag_v2_projects(project_id),
    number BIGINT NOT NULL,
    title TEXT NOT NULL,
    state BIGINT NOT NULL CHECK (state BETWEEN 1 AND 5),
    owner_session_id TEXT,
    note TEXT NOT NULL DEFAULT '',
    position BIGINT NOT NULL,
    created_at_ms BIGINT NOT NULL,
    updated_at_ms BIGINT NOT NULL,
    revision BIGINT NOT NULL DEFAULT 1,
    holder_session_ids TEXT NOT NULL DEFAULT '[]',
    PRIMARY KEY (project_id, number)
);
INSERT INTO supertag_v2_project_tasks
    (project_id,number,title,state,owner_session_id,note,position,created_at_ms,updated_at_ms)
SELECT project_id,number,title,state,owner_session_id,note,position,created_at_ms,updated_at_ms
FROM supertag_v2_project_tasks_old;
DROP TABLE supertag_v2_project_tasks_old;
CREATE INDEX supertag_v2_project_tasks_list ON supertag_v2_project_tasks (project_id, position);
UPDATE supertag_v2_project_tasks SET holder_session_ids=json_array(owner_session_id) WHERE owner_session_id IS NOT NULL;
UPDATE supertag_v2_schema SET version=163 WHERE version=162;
