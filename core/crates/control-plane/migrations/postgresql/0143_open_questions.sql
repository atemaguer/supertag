-- A question stays open until it is answered or replaced by its Session's next question; an
-- Objective's also closes on a reported status or when the Objective closes. Before, a newer
-- turn of its Session silently retired it (for an Objective, any turn but a notice). Record the
-- explicit closing, and close the questions the old rule had already retired so none
-- reappears.
ALTER TABLE supertag_v2_objective_questions ADD COLUMN closed_at_ms BIGINT;
UPDATE supertag_v2_objective_questions SET closed_at_ms=COALESCE(published_at_ms,asked_at_ms)
WHERE answer_task_id IS NULL AND EXISTS (
    SELECT 1 FROM supertag_v2_tasks t JOIN supertag_v2_tasks newer
      ON newer.tag_id=t.tag_id AND newer.session_id=t.session_id AND newer.accepted_order>t.accepted_order
    WHERE t.task_id=supertag_v2_objective_questions.task_id
      AND (supertag_v2_objective_questions.objective_id IS NULL
           OR NOT EXISTS (SELECT 1 FROM supertag_v2_objective_tasks administrative
                          WHERE administrative.task_id=newer.task_id AND administrative.kind='notice')));

UPDATE supertag_v2_schema SET version=143 WHERE version=142;
