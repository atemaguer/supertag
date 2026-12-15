CREATE TABLE supertag_v2_project_delegations (
    delegation_id TEXT PRIMARY KEY,
    parent_id TEXT NOT NULL,
    tag_id TEXT NOT NULL,
    statement TEXT NOT NULL,
    budget_minor BIGINT NOT NULL CHECK (budget_minor > 0),
    state TEXT NOT NULL,
    child_id TEXT UNIQUE REFERENCES supertag_v2_projects(project_id),
    reason TEXT NOT NULL DEFAULT '',
    return_pending BIGINT NOT NULL DEFAULT 0,
    source_run TEXT NOT NULL,
    operation_id TEXT NOT NULL,
    fingerprint TEXT NOT NULL,
    decided_by TEXT,
    decision_id TEXT,
    decision_digest TEXT,
    created_ms BIGINT NOT NULL,
    UNIQUE(source_run, operation_id),
    UNIQUE(decided_by, decision_id)
);
CREATE INDEX delegation_parent ON supertag_v2_project_delegations(parent_id, state);
CREATE TABLE supertag_v2_project_delegation_grants (
    parent_id TEXT NOT NULL,
    tag_id TEXT NOT NULL,
    sender TEXT NOT NULL,
    remaining BIGINT NOT NULL CHECK (remaining >= 0),
    PRIMARY KEY(parent_id, tag_id)
);
UPDATE supertag_v2_schema SET version=169 WHERE version=168;
