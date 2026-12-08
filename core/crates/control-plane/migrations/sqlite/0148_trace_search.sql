-- The search index of traces: one row per indexed step of a Task Attempt's normalized trace,
-- with what a search filters and authorizes by, so a search never reads a trace. The Worker
-- derives each row's text after redaction, bounded per step and per trace (see
-- `supertag_protocol::traces`); `indexed_steps`, `indexed_bytes` and `index_partial` on the
-- trace's record say how much of it is indexed. Rows go when their trace is deleted.
ALTER TABLE supertag_v2_task_traces ADD COLUMN indexed_steps BIGINT NOT NULL DEFAULT 0;
ALTER TABLE supertag_v2_task_traces ADD COLUMN indexed_bytes BIGINT NOT NULL DEFAULT 0;
ALTER TABLE supertag_v2_task_traces ADD COLUMN index_partial INTEGER NOT NULL DEFAULT 0;
CREATE TABLE supertag_v2_trace_steps (
    -- The write order of the call that indexed the step, times 4,096, plus its place in the call.
    id INTEGER PRIMARY KEY,
    attempt_id TEXT NOT NULL,
    -- Empty for the trace's own trajectory, or an embedded subagent trajectory's ID.
    trajectory_id TEXT NOT NULL DEFAULT '',
    step BIGINT NOT NULL,
    task_id TEXT NOT NULL,
    tag_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    harness TEXT NOT NULL,
    source TEXT NOT NULL,
    indexed_at_ms BIGINT NOT NULL,
    text TEXT NOT NULL,
    UNIQUE (attempt_id, trajectory_id, step)
);
CREATE INDEX supertag_v2_trace_steps_session ON supertag_v2_trace_steps (tag_id, session_id);
-- FTS5 over `text`, which stays in the table above. Its default tokenizer splits words at every
-- character that is not a letter or a digit; accents are kept, as PostgreSQL keeps them.
CREATE VIRTUAL TABLE supertag_v2_trace_search USING fts5(
    text,
    content='supertag_v2_trace_steps',
    content_rowid='id',
    tokenize='unicode61 remove_diacritics 0'
);
CREATE TRIGGER supertag_v2_trace_steps_indexed AFTER INSERT ON supertag_v2_trace_steps BEGIN
    INSERT INTO supertag_v2_trace_search (rowid, text) VALUES (new.id, new.text);
END;
CREATE TRIGGER supertag_v2_trace_steps_removed AFTER DELETE ON supertag_v2_trace_steps BEGIN
    INSERT INTO supertag_v2_trace_search (supertag_v2_trace_search, rowid, text)
    VALUES ('delete', old.id, old.text);
END;
UPDATE supertag_v2_schema SET version=148 WHERE version=147;
