CREATE TABLE supertag_v2_tag_context (
  tag_id TEXT NOT NULL, source TEXT NOT NULL, project TEXT NOT NULL, volume TEXT NOT NULL,
  allowed_from BIGINT NOT NULL DEFAULT 1, source_revision BIGINT NOT NULL, revision BIGINT NOT NULL, auto_publish BIGINT NOT NULL,
  digest TEXT NOT NULL, bytes BIGINT NOT NULL, manifest TEXT NOT NULL,
  PRIMARY KEY(tag_id,source)
);
CREATE UNIQUE INDEX supertag_v2_tag_context_owner ON supertag_v2_tag_context(tag_id,project) WHERE project<>'';
CREATE TABLE supertag_v2_tag_context_changes (
  attempt_id TEXT PRIMARY KEY, tag_id TEXT NOT NULL, source TEXT NOT NULL, project TEXT NOT NULL,
  run_id TEXT NOT NULL, base BIGINT NOT NULL, digest TEXT NOT NULL, bytes BIGINT NOT NULL,
  manifest TEXT NOT NULL, reason TEXT NOT NULL, status TEXT NOT NULL, created_ms BIGINT NOT NULL
);
CREATE INDEX supertag_v2_tag_context_history ON supertag_v2_tag_context_changes(tag_id,source,created_ms);
UPDATE supertag_v2_schema SET version=175 WHERE version=174;
