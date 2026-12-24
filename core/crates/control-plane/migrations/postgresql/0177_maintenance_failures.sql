-- A resource a maintenance controller could not settle, until it settles. The controller goes on
-- to the others, tries this one again at retry_at_ms, and says so once (reported_at_ms).
CREATE TABLE supertag_v2_maintenance_failures (
    controller TEXT NOT NULL,
    resource_id TEXT NOT NULL,
    error TEXT NOT NULL,
    failures BIGINT NOT NULL CHECK (failures > 0),
    first_failed_at_ms BIGINT NOT NULL,
    last_failed_at_ms BIGINT NOT NULL,
    retry_at_ms BIGINT NOT NULL,
    reported_at_ms BIGINT,
    PRIMARY KEY (controller, resource_id)
);
CREATE INDEX supertag_v2_maintenance_failures_unreported
    ON supertag_v2_maintenance_failures(first_failed_at_ms) WHERE reported_at_ms IS NULL;
UPDATE supertag_v2_schema SET version=177 WHERE version=176;
