-- A conflict between two Sessions' changes, as the operator's mascc warned one of them: the
-- Session (tag_id, session_id) may message the other with message_session, and no other Session,
-- while both are open and the conflict is under a day old. A Worker reports each conflict
-- warning its adapter passes to a turn, and a message that such a grant delivers records the
-- reverse row, without warning IDs, so the recipient may answer. warning_ids is a JSON array of
-- the most recent warnings' IDs.
CREATE TABLE supertag_v2_session_conflicts (
    tag_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    other_tag_id TEXT NOT NULL,
    other_session_id TEXT NOT NULL,
    warning_ids TEXT NOT NULL,
    path TEXT NOT NULL,
    first_line BIGINT,
    last_line BIGINT,
    label TEXT NOT NULL,
    created_at_ms BIGINT NOT NULL,
    reported_at_ms BIGINT NOT NULL,
    PRIMARY KEY (tag_id, session_id, other_tag_id, other_session_id)
);
CREATE INDEX supertag_v2_session_conflicts_other
    ON supertag_v2_session_conflicts(other_tag_id, other_session_id);

-- A message one Session sent another with message_session, and the turn it runs as in the
-- recipient Session. The message itself is in the two Sessions' conversation
-- (supertag_v2_conversations.direct_key 's:...').
CREATE TABLE supertag_v2_session_messages (
    message_id TEXT PRIMARY KEY REFERENCES supertag_v2_messages(message_id),
    sender_tag_id TEXT NOT NULL,
    sender_session_id TEXT NOT NULL,
    recipient_tag_id TEXT NOT NULL,
    recipient_session_id TEXT NOT NULL,
    task_id TEXT NOT NULL REFERENCES supertag_v2_tasks(task_id),
    sent_at_ms BIGINT NOT NULL
);
CREATE INDEX supertag_v2_session_messages_task ON supertag_v2_session_messages(task_id);

UPDATE supertag_v2_schema SET version=158 WHERE version=157;
