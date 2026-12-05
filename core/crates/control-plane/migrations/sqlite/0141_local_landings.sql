-- Each Session delivery a local Workspace's `merge` merged, or stopped on and left for a person
-- (RecordLocal). The `supertag up` supervisor reconciles closed Work Sessions against it, so a
-- closed Session still lands when the supervisor missed its Task's change event.
CREATE TABLE supertag_v2_local_landings (
    task_id TEXT PRIMARY KEY REFERENCES supertag_v2_tasks(task_id),
    landed_commit TEXT NOT NULL,
    recorded_at_ms BIGINT NOT NULL
);

UPDATE supertag_v2_schema SET version=141 WHERE version=140;
