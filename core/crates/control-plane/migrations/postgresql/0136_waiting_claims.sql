-- A Worker Host claim held waiting for a Task, and what it can run. Every Control Plane replica
-- reads it, and it outlives a restart: a replica leaves a warm Session's Task to the host that
-- waits for it, and a Task for a sandboxed lane to the sandboxed lane that waits for it. A row
-- whose holder stops renewing it lapses at expires_at_ms.
CREATE TABLE supertag_v2_waiting_claims (
    claim_id TEXT PRIMARY KEY,
    principal TEXT NOT NULL,
    host_id TEXT NOT NULL,
    generation BIGINT NOT NULL,
    all_tags BIGINT NOT NULL,
    workspace_ids TEXT NOT NULL,
    gateway_workspace_ids TEXT NOT NULL,
    harness BIGINT NOT NULL,
    profile BYTEA NOT NULL,
    contracts BYTEA NOT NULL,
    sandboxed BIGINT NOT NULL,
    expires_at_ms BIGINT NOT NULL
);
CREATE INDEX supertag_v2_waiting_claims_expires ON supertag_v2_waiting_claims(expires_at_ms);

UPDATE supertag_v2_schema SET version=136 WHERE version=135;
