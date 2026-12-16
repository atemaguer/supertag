ALTER TABLE supertag_v2_event_sources ADD COLUMN data_schema TEXT NOT NULL DEFAULT '';
ALTER TABLE supertag_v2_event_grants ADD COLUMN examples BIGINT NOT NULL DEFAULT 0;

CREATE TABLE supertag_v2_event_examples (
    source TEXT NOT NULL,
    position BIGINT NOT NULL,
    received_ms BIGINT NOT NULL,
    projection TEXT NOT NULL,
    PRIMARY KEY (source, position)
);
UPDATE supertag_v2_schema SET version=173 WHERE version=172;
