-- A Project's task list. 0161 renamed the table of the same name, which linked Runs to Projects,
-- to supertag_v2_project_runs; this one holds Tasks, the items of a Project's list.
-- `state`: 1 open, 2 in progress, 3 blocked, 4 done. `owner_session_id` is the Work Session that
-- claimed the Task. `position` orders the list from 1. A Project numbers its Tasks from 1 and
-- never uses a number again: `next_task_number` is the next one.
ALTER TABLE supertag_v2_projects ADD COLUMN next_task_number BIGINT NOT NULL DEFAULT 1;
CREATE TABLE supertag_v2_project_tasks (
    project_id TEXT NOT NULL REFERENCES supertag_v2_projects(project_id),
    number BIGINT NOT NULL,
    title TEXT NOT NULL,
    state BIGINT NOT NULL CHECK (state BETWEEN 1 AND 4),
    owner_session_id TEXT,
    note TEXT NOT NULL DEFAULT '',
    position BIGINT NOT NULL,
    created_at_ms BIGINT NOT NULL,
    updated_at_ms BIGINT NOT NULL,
    PRIMARY KEY (project_id, number)
);
CREATE INDEX supertag_v2_project_tasks_list ON supertag_v2_project_tasks (project_id, position);
UPDATE supertag_v2_schema SET version=162 WHERE version=161;
