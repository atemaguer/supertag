-- The Objective each Tag keeps open for one standing responsibility of a Role it holds, keyed by
-- the Role and the responsibility's ID. A row stays, with released_at_ms set, after the Tag stops
-- holding the responsibility and the Control Plane closes the Objective.
CREATE TABLE supertag_v2_standing_objectives (
    objective_id TEXT PRIMARY KEY REFERENCES supertag_v2_objectives(objective_id),
    tag_id TEXT NOT NULL,
    role_id TEXT NOT NULL,
    responsibility_id TEXT NOT NULL,
    released_at_ms BIGINT
);
CREATE UNIQUE INDEX supertag_v2_standing_objectives_held
    ON supertag_v2_standing_objectives (tag_id, role_id, responsibility_id)
    WHERE released_at_ms IS NULL;
CREATE INDEX supertag_v2_standing_objectives_role
    ON supertag_v2_standing_objectives (role_id) WHERE released_at_ms IS NULL;
UPDATE supertag_v2_schema SET version=147 WHERE version=146;
