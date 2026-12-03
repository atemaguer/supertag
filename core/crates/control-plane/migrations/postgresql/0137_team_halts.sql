-- A halted Team: its Tags start no Task Attempt until an operator resumes it.
ALTER TABLE supertag_v2_teams ADD COLUMN halted_at_ms BIGINT;

-- The Objectives a halt paused, so resuming the Team unpauses only those.
CREATE TABLE supertag_v2_team_halted_objectives (
    team_id TEXT NOT NULL REFERENCES supertag_v2_teams(team_id) ON DELETE CASCADE,
    objective_id TEXT NOT NULL REFERENCES supertag_v2_objectives(objective_id) ON DELETE CASCADE,
    PRIMARY KEY (team_id, objective_id)
);

-- A Task whose running Attempt a halt cancelled: once its Worker Host confirms the Attempt
-- stopped, the Task is queued again instead of staying cancelled.
ALTER TABLE supertag_v2_tasks ADD COLUMN halt_requeue BIGINT NOT NULL DEFAULT 0 CHECK (halt_requeue IN (0, 1));
CREATE INDEX supertag_v2_tasks_halt_requeue ON supertag_v2_tasks(task_id) WHERE halt_requeue = 1;

UPDATE supertag_v2_schema SET version=137 WHERE version=136;
