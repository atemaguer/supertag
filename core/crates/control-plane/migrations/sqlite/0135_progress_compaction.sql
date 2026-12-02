-- A finished Task keeps only its latest `progress.updated` event: earlier ones only replay plans
-- the latest supersedes. `progress_compacted_sequence` is the last event sequence a compaction
-- covered, so the sweep finds ended Tasks with newer events through the partial index. 3, 4, 5
-- are Succeeded, Failed, Cancelled.
ALTER TABLE supertag_v2_tasks ADD COLUMN progress_compacted_sequence BIGINT NOT NULL DEFAULT 0;
CREATE INDEX supertag_v2_tasks_progress_uncompacted ON supertag_v2_tasks(task_id)
    WHERE state IN (3, 4, 5) AND progress_compacted_sequence < next_sequence - 1;
UPDATE supertag_v2_schema SET version=135 WHERE version=134;
