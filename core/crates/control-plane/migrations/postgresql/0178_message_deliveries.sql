-- Each recipient's delivery of a Tag's message is numbered in the order the recipient was sent
-- them, and records when it was delivered and read. Accepted is the message's created_at_ms.
ALTER TABLE supertag_v2_message_addressees ADD COLUMN delivery_seq BIGINT;
ALTER TABLE supertag_v2_message_addressees ADD COLUMN delivered_at_ms BIGINT;
ALTER TABLE supertag_v2_message_addressees ADD COLUMN read_at_ms BIGINT;

UPDATE supertag_v2_message_addressees SET delivery_seq=numbered.position
FROM (SELECT conversation_id, seq, tag_id,
             ROW_NUMBER() OVER (PARTITION BY tag_id ORDER BY created_at_ms, conversation_id, seq) AS position
      FROM supertag_v2_message_addressees) AS numbered
WHERE numbered.conversation_id=supertag_v2_message_addressees.conversation_id
  AND numbered.seq=supertag_v2_message_addressees.seq
  AND numbered.tag_id=supertag_v2_message_addressees.tag_id;

-- A turn that was given a message moved its Tag's delivery position past it. When it was is known
-- to the millisecond only for messages sent from here on; these take the time the turn began, or
-- the message's own.
UPDATE supertag_v2_message_addressees SET delivered_at_ms=COALESCE(
    (SELECT MIN(i.bound_at_ms) FROM supertag_v2_session_inputs i
     WHERE i.tag_id=supertag_v2_message_addressees.tag_id
       AND i.conversation_id=supertag_v2_message_addressees.conversation_id
       AND i.run_id IS NOT NULL AND i.first_seq<=supertag_v2_message_addressees.seq
       AND i.through_seq>=supertag_v2_message_addressees.seq),
    created_at_ms)
WHERE EXISTS (SELECT 1 FROM supertag_v2_conversation_members p
    WHERE p.conversation_id=supertag_v2_message_addressees.conversation_id AND p.member_kind=1
      AND p.member_id=supertag_v2_message_addressees.tag_id
      AND p.delivered_seq>=supertag_v2_message_addressees.seq);
-- A reply that returned to the Session that asked is given by the Run it started there.
UPDATE supertag_v2_message_addressees SET delivered_at_ms=(
    SELECT k.answered_at_ms FROM supertag_v2_message_asks k
    JOIN supertag_v2_messages m ON m.message_id=k.answer_message_id
    WHERE m.conversation_id=supertag_v2_message_addressees.conversation_id
      AND m.seq=supertag_v2_message_addressees.seq LIMIT 1)
WHERE delivered_at_ms IS NULL AND EXISTS (
    SELECT 1 FROM supertag_v2_message_asks k
    JOIN supertag_v2_messages m ON m.message_id=k.answer_message_id
    JOIN supertag_v2_runs t ON t.run_id=k.answer_run_id AND t.state<>1
    WHERE m.conversation_id=supertag_v2_message_addressees.conversation_id
      AND m.seq=supertag_v2_message_addressees.seq);

CREATE UNIQUE INDEX supertag_v2_message_addressees_delivery
    ON supertag_v2_message_addressees(tag_id, delivery_seq);
CREATE INDEX supertag_v2_message_addressees_undelivered
    ON supertag_v2_message_addressees(tag_id, delivery_seq) WHERE delivered_at_ms IS NULL;

-- The number each recipient's next delivery takes.
CREATE TABLE supertag_v2_message_inboxes (
    tag_id TEXT PRIMARY KEY REFERENCES supertag_v2_tags(tag_id),
    next_seq BIGINT NOT NULL CHECK (next_seq > 0)
);
INSERT INTO supertag_v2_message_inboxes (tag_id, next_seq)
    SELECT tag_id, MAX(delivery_seq)+1 FROM supertag_v2_message_addressees GROUP BY tag_id;

-- The artifacts a direct message refers to. Its recipient may open them.
CREATE TABLE supertag_v2_message_artifacts (
    message_id TEXT NOT NULL REFERENCES supertag_v2_messages(message_id),
    position BIGINT NOT NULL CHECK (position >= 0),
    artifact_id TEXT NOT NULL REFERENCES supertag_v2_artifact_captures(artifact_id),
    PRIMARY KEY (message_id, artifact_id)
);
CREATE INDEX supertag_v2_message_artifacts_artifact
    ON supertag_v2_message_artifacts(artifact_id, message_id);

UPDATE supertag_v2_schema SET version=178 WHERE version=177;
