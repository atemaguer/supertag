-- One written summary per Session, replaced by each new write. `reason` is a SessionSummaryReason;
-- `through_order` is the accepted order of the last Task it covers.
CREATE TABLE supertag_v2_session_summaries (
    tag_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    text TEXT NOT NULL,
    reason BIGINT NOT NULL,
    harness_kind BIGINT NOT NULL,
    task_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    through_order BIGINT NOT NULL,
    written_at_ms BIGINT NOT NULL,
    PRIMARY KEY (tag_id, session_id)
);
UPDATE supertag_v2_schema SET version=152 WHERE version=151;
