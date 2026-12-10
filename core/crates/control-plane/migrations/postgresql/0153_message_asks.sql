-- A direct message a Tag sent from a Session other than its inbox, such as a conversation with a
-- person: the Session that waits for the reply. A reply that names the message (send_message
-- replyTo) runs as that Session's next turn instead of waking the sender's inbox. Each ask is
-- answered at most once; a later reply is an ordinary message.
CREATE TABLE supertag_v2_message_asks (
    message_id TEXT PRIMARY KEY REFERENCES supertag_v2_messages(message_id),
    tag_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    task_id TEXT NOT NULL REFERENCES supertag_v2_tasks(task_id),
    asked_at_ms BIGINT NOT NULL,
    answer_message_id TEXT REFERENCES supertag_v2_messages(message_id),
    answer_task_id TEXT REFERENCES supertag_v2_tasks(task_id),
    answered_at_ms BIGINT,
    CHECK ((answer_message_id IS NULL) = (answered_at_ms IS NULL))
);
CREATE INDEX supertag_v2_message_asks_answer ON supertag_v2_message_asks(answer_task_id)
    WHERE answer_task_id IS NOT NULL;
CREATE INDEX supertag_v2_message_asks_answer_message
    ON supertag_v2_message_asks(answer_message_id) WHERE answer_message_id IS NOT NULL;

UPDATE supertag_v2_schema SET version=153 WHERE version=152;
