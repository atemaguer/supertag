-- A User reaches every shared Tag with `all_tags`, including Tags created later, instead of the
-- Tags their invitation listed. A User's device starts Tasks as its User: a Task submitted as
-- `user:NAME` is that User's, so their devices read it, and nobody else's.
ALTER TABLE supertag_v2_users ADD COLUMN all_tags BIGINT NOT NULL DEFAULT 0 CHECK (all_tags IN (0, 1));

DROP VIEW supertag_v2_watch_tasks;
DROP VIEW supertag_v2_task_audience;
CREATE VIEW supertag_v2_task_audience AS
SELECT t.task_id, t.tag_id, t.session_id, COALESCE(o.objective_id, ws.objective_id, '') AS objective_id,
       '' AS conversation,
       COALESCE(c.principal, parent.principal,
                CASE WHEN substr(obj.created_by, 1, 5) = 'user:' OR substr(obj.created_by, 1, 7) = 'client:' THEN obj.created_by END,
                NULLIF(mr.audience_principal, ''),
                CASE WHEN substr(ad.principal, 1, 5) = 'user:' THEN ad.principal END, '') AS owner
FROM supertag_v2_tasks t
LEFT JOIN supertag_v2_messages m ON m.task_id = t.task_id
LEFT JOIN supertag_v2_conversation_sessions c ON c.session_id = t.session_id AND c.tag_id = t.tag_id
LEFT JOIN supertag_v2_work_session_tasks wt ON wt.task_id = t.task_id
LEFT JOIN supertag_v2_work_sessions ws ON ws.work_session_id = wt.work_session_id
LEFT JOIN supertag_v2_conversation_sessions parent ON parent.session_id = ws.parent_session_id
    AND parent.tag_id = ws.parent_tag_id
LEFT JOIN supertag_v2_objective_tasks o ON o.task_id = t.task_id
LEFT JOIN supertag_v2_objectives obj ON obj.objective_id = COALESCE(o.objective_id, ws.objective_id)
LEFT JOIN supertag_v2_memory_reviews mr ON mr.tag_id = t.tag_id AND mr.session_id = t.session_id
LEFT JOIN supertag_v2_admissions ad ON ad.task_id = t.task_id
WHERE (substr(t.session_id, 1, 5) <> 'work/'
       OR (wt.kind = 1 AND ws.work_session_id = t.session_id AND ws.tag_id = t.tag_id
           AND (substr(ws.parent_session_id, 1, 13) <> 'conversation/' OR parent.session_id IS NOT NULL)))
  AND (substr(t.session_id, 1, 13) <> 'conversation/'
       OR (c.session_id IS NOT NULL AND (m.task_id IS NOT NULL
           OR (wt.kind = 2 AND ws.parent_session_id = t.session_id AND ws.parent_tag_id = t.tag_id))));
CREATE VIEW supertag_v2_watch_tasks AS
SELECT task_id, tag_id, session_id, objective_id, conversation, owner
FROM supertag_v2_task_audience;

-- The Task's created notice went out before its admission named the User; this one reaches them.
CREATE TRIGGER supertag_v2_watch_person_admission AFTER INSERT ON supertag_v2_admissions
WHEN substr(NEW.principal, 1, 5) = 'user:'
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 1, task_id, tag_id, session_id, objective_id, '', conversation, owner
        FROM supertag_v2_watch_tasks WHERE task_id = NEW.task_id;
END;

UPDATE supertag_v2_schema SET version=151 WHERE version=150;
