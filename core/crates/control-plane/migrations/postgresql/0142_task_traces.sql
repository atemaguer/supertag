-- The trace of each Task Attempt: one record per Attempt that stored a trace, in whichever store
-- the organization keeps traces, and one row per stored object. Only the database store keeps an
-- object's bytes here (`content`); a Volume or a Worker Host holds them otherwise. A Session's
-- traces can be deleted by its Tag and Session.
CREATE TABLE supertag_v2_task_traces (
    attempt_id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL,
    tag_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    backend INTEGER NOT NULL CHECK (backend IN (1, 2, 3)),
    volume_id TEXT,
    holder_host_id TEXT,
    key_prefix TEXT NOT NULL,
    harness TEXT NOT NULL,
    normalized INTEGER NOT NULL DEFAULT 0,
    schema_version TEXT NOT NULL DEFAULT '',
    step_count BIGINT NOT NULL DEFAULT 0,
    created_at_ms BIGINT NOT NULL,
    closed_at_ms BIGINT
);
CREATE INDEX supertag_v2_task_traces_task ON supertag_v2_task_traces (task_id, created_at_ms);
CREATE INDEX supertag_v2_task_traces_session
    ON supertag_v2_task_traces (tag_id, session_id, created_at_ms);
CREATE TABLE supertag_v2_task_trace_objects (
    attempt_id TEXT NOT NULL,
    name TEXT NOT NULL,
    segment BIGINT NOT NULL,
    -- The database store keeps an object over 768 KiB as `parts` rows; other stores, one row.
    part BIGINT NOT NULL DEFAULT 0,
    parts BIGINT NOT NULL DEFAULT 1,
    byte_length BIGINT NOT NULL CHECK (byte_length > 0),
    sha256 TEXT NOT NULL,
    content BYTEA,
    PRIMARY KEY (attempt_id, name, segment, part)
);
UPDATE supertag_v2_schema SET version=142 WHERE version=141;
