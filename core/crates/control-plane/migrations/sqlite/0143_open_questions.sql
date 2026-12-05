-- An Objective's question stays open until it is answered, replaced by the owner's next
-- question, superseded by a reported status, or the Objective closes. Before, any newer turn of
-- the owner Session silently retired it. Record the explicit closing, and close the questions
-- the old rule had already retired so none reappears.
ALTER TABLE supertag_v2_objective_questions ADD COLUMN closed_at_ms BIGINT;
UPDATE supertag_v2_objective_questions SET closed_at_ms=COALESCE(published_at_ms,asked_at_ms)
WHERE objective_id IS NOT NULL AND answer_task_id IS NULL AND EXISTS (
    SELECT 1 FROM supertag_v2_tasks t JOIN supertag_v2_tasks newer
      ON newer.tag_id=t.tag_id AND newer.session_id=t.session_id AND newer.accepted_order>t.accepted_order
    WHERE t.task_id=supertag_v2_objective_questions.task_id
      AND NOT EXISTS (SELECT 1 FROM supertag_v2_objective_tasks administrative
                      WHERE administrative.task_id=newer.task_id AND administrative.kind='notice'));

UPDATE supertag_v2_schema SET version=143 WHERE version=142;
