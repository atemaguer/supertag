-- The credential profile each Session is bound to, and what every route's operation ID did.
CREATE TABLE supertag_v2_session_credential_profiles (
    tag_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    profile TEXT NOT NULL CHECK (profile <> ''),
    -- The route that bound it last.
    operation_id TEXT NOT NULL,
    bound_at_ms BIGINT NOT NULL,
    PRIMARY KEY (tag_id, session_id)
);
-- State 1 started a Run; state 2 is a fence: the ID started nothing and never will. Rows are
-- kept for good, so an operation ID is never used twice.
CREATE TABLE supertag_v2_session_routes (
    operation_id TEXT PRIMARY KEY,
    state BIGINT NOT NULL CHECK (state IN (1, 2)),
    principal TEXT NOT NULL,
    created_at_ms BIGINT NOT NULL,
    request_digest TEXT,
    tag_id TEXT,
    session_id TEXT,
    expected_run_id TEXT REFERENCES supertag_v2_runs(run_id),
    profile TEXT,
    run_id TEXT UNIQUE REFERENCES supertag_v2_runs(run_id),
    CHECK ((state = 1 AND run_id IS NOT NULL AND request_digest IS NOT NULL AND tag_id IS NOT NULL
            AND session_id IS NOT NULL AND expected_run_id IS NOT NULL AND profile IS NOT NULL)
        OR (state = 2 AND run_id IS NULL AND request_digest IS NULL))
);
-- Copied from the Session's binding when the Run is accepted; empty for the host's own sign-in.
ALTER TABLE supertag_v2_runs ADD COLUMN credential_profile TEXT NOT NULL DEFAULT '';
UPDATE supertag_v2_schema SET version=179 WHERE version=178;
