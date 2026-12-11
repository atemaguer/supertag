-- Objectives are now Projects. This renames every table, column, index, trigger and view that
-- carried the old name, and rewrites the stored keys that code reads back by prefix. Rows and IDs
-- are unchanged; audit entries keep the action and target names they were recorded with.

-- SQLite cannot rename a view's columns or an index, so the views, their triggers and the named
-- indexes are dropped here and created again below under the new names.
DROP TRIGGER supertag_v2_watch_append_notice;
DROP TRIGGER supertag_v2_watch_tag_created;
DROP TRIGGER supertag_v2_watch_tag_changed;
DROP TRIGGER supertag_v2_watch_tag_deleted;
DROP TRIGGER supertag_v2_watch_task_created;
DROP TRIGGER supertag_v2_watch_task_changed;
DROP TRIGGER supertag_v2_watch_objective_task_linked;
DROP TRIGGER supertag_v2_watch_team_created;
DROP TRIGGER supertag_v2_watch_team_changed;
DROP TRIGGER supertag_v2_watch_team_deleted;
DROP TRIGGER supertag_v2_watch_work_session_task_linked;
DROP TRIGGER supertag_v2_watch_schedule_created;
DROP TRIGGER supertag_v2_watch_schedule_changed;
DROP TRIGGER supertag_v2_watch_schedule_deleted;
DROP TRIGGER supertag_v2_watch_channel_message;
DROP TRIGGER supertag_v2_watch_mailbox_message;
DROP TRIGGER supertag_v2_watch_conversation_turn;
DROP TRIGGER supertag_v2_watch_conversation_read;
DROP TRIGGER supertag_v2_watch_session_input_offer;
DROP TRIGGER supertag_v2_watch_objective_created;
DROP TRIGGER supertag_v2_watch_objective_changed;
DROP TRIGGER supertag_v2_watch_person_admission;
DROP VIEW supertag_v2_watch_tasks;
DROP VIEW supertag_v2_task_audience;
DROP VIEW supertag_v2_watch_append;
DROP INDEX supertag_v2_objectives_owner;
DROP INDEX supertag_v2_objective_tasks_parent;
DROP INDEX supertag_v2_objectives_home_task;
DROP INDEX supertag_v2_schedules_objective;
DROP INDEX supertag_v2_commit_reviews_objective;
DROP INDEX supertag_v2_objective_asks_open;
DROP INDEX supertag_v2_objective_questions_task;
DROP INDEX supertag_v2_objective_questions_pending;
DROP INDEX supertag_v2_standing_objectives_held;
DROP INDEX supertag_v2_standing_objectives_role;

ALTER TABLE supertag_v2_objectives RENAME TO supertag_v2_projects;
ALTER TABLE supertag_v2_objective_sessions RENAME TO supertag_v2_project_sessions;
ALTER TABLE supertag_v2_objective_tasks RENAME TO supertag_v2_project_tasks;
ALTER TABLE supertag_v2_objective_operations RENAME TO supertag_v2_project_operations;
ALTER TABLE supertag_v2_objective_notices RENAME TO supertag_v2_project_notices;
ALTER TABLE supertag_v2_surface_objectives RENAME TO supertag_v2_surface_projects;
ALTER TABLE supertag_v2_objective_asks RENAME TO supertag_v2_project_asks;
ALTER TABLE supertag_v2_objective_questions RENAME TO supertag_v2_project_questions;
ALTER TABLE supertag_v2_team_halted_objectives RENAME TO supertag_v2_team_halted_projects;
ALTER TABLE supertag_v2_standing_objectives RENAME TO supertag_v2_standing_projects;

ALTER TABLE supertag_v2_tasks RENAME COLUMN finish_objective_signal TO finish_project_signal;
ALTER TABLE supertag_v2_projects RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_project_sessions RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_project_tasks RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_project_operations RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_project_notices RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_teams RENAME COLUMN wake_objective_hourly_limit TO wake_project_hourly_limit;
ALTER TABLE supertag_v2_approvals RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_work_sessions RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_artifact_review_evidence RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_artifact_review_evidence RENAME COLUMN objective_revision TO project_revision;
ALTER TABLE supertag_v2_surface_projects RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_attempt_changed_paths RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_attempt_overlaps RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_operator_notifications RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_schedules RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_messages RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_wake_limit_trips RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_commit_reviews RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_watch_notices RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_session_inputs RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_project_asks RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_project_questions RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_team_halted_projects RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_standing_projects RENAME COLUMN objective_id TO project_id;

CREATE INDEX supertag_v2_projects_owner ON supertag_v2_projects(owner_tag_id, created_at_ms, project_id);
CREATE INDEX supertag_v2_project_tasks_parent ON supertag_v2_project_tasks(project_id, task_id);
CREATE UNIQUE INDEX supertag_v2_projects_home_task ON supertag_v2_projects(home_task_id);
CREATE INDEX supertag_v2_schedules_project ON supertag_v2_schedules (project_id);
CREATE INDEX supertag_v2_commit_reviews_project ON supertag_v2_commit_reviews(project_id,created_order);
CREATE INDEX supertag_v2_project_asks_open
    ON supertag_v2_project_asks(project_id) WHERE answered_at_ms IS NULL;
CREATE INDEX supertag_v2_project_questions_task ON supertag_v2_project_questions(task_id, attempt_id);
CREATE INDEX supertag_v2_project_questions_pending ON supertag_v2_project_questions(project_id, published_at_ms, task_id);
CREATE UNIQUE INDEX supertag_v2_standing_projects_held
    ON supertag_v2_standing_projects (tag_id, role_id, responsibility_id)
    WHERE released_at_ms IS NULL;
CREATE INDEX supertag_v2_standing_projects_role
    ON supertag_v2_standing_projects (role_id) WHERE released_at_ms IS NULL;

CREATE VIEW supertag_v2_watch_append AS
SELECT kind, reason, resource_id, tag_id, session_id, project_id, team_id, conversation, owner
FROM supertag_v2_watch_notices WHERE 1 = 0;
CREATE VIEW supertag_v2_task_audience AS
SELECT t.task_id, t.tag_id, t.session_id, COALESCE(o.project_id, ws.project_id, '') AS project_id,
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
LEFT JOIN supertag_v2_project_tasks o ON o.task_id = t.task_id
LEFT JOIN supertag_v2_projects obj ON obj.project_id = COALESCE(o.project_id, ws.project_id)
LEFT JOIN supertag_v2_memory_reviews mr ON mr.tag_id = t.tag_id AND mr.session_id = t.session_id
LEFT JOIN supertag_v2_admissions ad ON ad.task_id = t.task_id
WHERE (substr(t.session_id, 1, 5) <> 'work/'
       OR (wt.kind = 1 AND ws.work_session_id = t.session_id AND ws.tag_id = t.tag_id
           AND (substr(ws.parent_session_id, 1, 13) <> 'conversation/' OR parent.session_id IS NOT NULL)))
  AND (substr(t.session_id, 1, 13) <> 'conversation/'
       OR (c.session_id IS NOT NULL AND (m.task_id IS NOT NULL
           OR (wt.kind = 2 AND ws.parent_session_id = t.session_id AND ws.parent_tag_id = t.tag_id))));
CREATE VIEW supertag_v2_watch_tasks AS
SELECT task_id, tag_id, session_id, project_id, conversation, owner
FROM supertag_v2_task_audience;

CREATE TRIGGER supertag_v2_watch_append_notice INSTEAD OF INSERT ON supertag_v2_watch_append
BEGIN
    UPDATE supertag_v2_watch_state SET head = head + 1 WHERE singleton = 1;
    INSERT INTO supertag_v2_watch_notices
    SELECT head, NEW.kind, NEW.reason, NEW.resource_id, NEW.tag_id, NEW.session_id,
           NEW.project_id, NEW.team_id, NEW.conversation, NEW.owner, CAST(strftime('%s', 'now') AS INTEGER) * 1000 + CAST(substr(strftime('%f', 'now'), 4, 3) AS INTEGER)
    FROM supertag_v2_watch_state WHERE singleton = 1;
END;
CREATE TRIGGER supertag_v2_watch_tag_created AFTER INSERT ON supertag_v2_tags
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 1, 1, NEW.tag_id, NEW.tag_id, '', '', '', '', '';
END;
CREATE TRIGGER supertag_v2_watch_tag_changed AFTER UPDATE ON supertag_v2_tags
WHEN NEW.revision <> OLD.revision
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 1, 2, NEW.tag_id, NEW.tag_id, '', '', '', '', '';
END;
CREATE TRIGGER supertag_v2_watch_tag_deleted AFTER DELETE ON supertag_v2_tags
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 1, 3, OLD.tag_id, OLD.tag_id, '', '', '', '', '';
END;
CREATE TRIGGER supertag_v2_watch_task_created AFTER INSERT ON supertag_v2_tasks
WHEN substr(NEW.session_id, 1, 13) <> 'conversation/'
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 1, task_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_tasks WHERE task_id = NEW.task_id;
END;
CREATE TRIGGER supertag_v2_watch_task_changed AFTER UPDATE ON supertag_v2_tasks
WHEN NEW.state <> OLD.state OR NEW.result IS DISTINCT FROM OLD.result
    OR NEW.attempt_id IS DISTINCT FROM OLD.attempt_id OR NEW.next_sequence <> OLD.next_sequence
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 2, task_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_tasks WHERE task_id = NEW.task_id;
END;
CREATE TRIGGER supertag_v2_watch_project_task_linked AFTER INSERT ON supertag_v2_project_tasks
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 2, task_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_tasks WHERE task_id = NEW.task_id;
END;
CREATE TRIGGER supertag_v2_watch_team_created AFTER INSERT ON supertag_v2_teams
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 5, 1, NEW.team_id, '', '', '', NEW.team_id, '', '';
END;
CREATE TRIGGER supertag_v2_watch_team_changed AFTER UPDATE ON supertag_v2_teams
WHEN NEW.revision <> OLD.revision
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 5, 2, NEW.team_id, '', '', '', NEW.team_id, '', '';
END;
CREATE TRIGGER supertag_v2_watch_team_deleted AFTER DELETE ON supertag_v2_teams
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 5, 3, OLD.team_id, '', '', '', OLD.team_id, '', '';
END;
CREATE TRIGGER supertag_v2_watch_work_session_task_linked AFTER INSERT ON supertag_v2_work_session_tasks
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 1, task_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_tasks
        WHERE task_id = NEW.task_id AND (NEW.kind = 1 OR owner <> '');
    INSERT INTO supertag_v2_watch_append
        SELECT 3, 1, task_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_tasks
        WHERE task_id = NEW.task_id AND NEW.kind = 2 AND owner <> '';
END;
CREATE TRIGGER supertag_v2_watch_schedule_created AFTER INSERT ON supertag_v2_schedules
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 7, 1, NEW.schedule_id, NEW.tag_id, NEW.session_id, COALESCE(NEW.project_id, ''),
               '', '', COALESCE(NEW.audience_principal, '');
END;
CREATE TRIGGER supertag_v2_watch_schedule_changed AFTER UPDATE ON supertag_v2_schedules
WHEN NEW.state <> OLD.state OR NEW.next_due_at_ms IS NOT OLD.next_due_at_ms
  OR NEW.fire_count <> OLD.fire_count OR NEW.missed_count <> OLD.missed_count
  OR NEW.note <> OLD.note OR NEW.cron IS NOT OLD.cron OR NEW.time_zone IS NOT OLD.time_zone
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 7, 2, NEW.schedule_id, NEW.tag_id, NEW.session_id, COALESCE(NEW.project_id, ''),
               '', '', COALESCE(NEW.audience_principal, '');
END;
CREATE TRIGGER supertag_v2_watch_schedule_deleted AFTER DELETE ON supertag_v2_schedules
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 7, 3, OLD.schedule_id, OLD.tag_id, OLD.session_id, COALESCE(OLD.project_id, ''),
               '', '', COALESCE(OLD.audience_principal, '');
END;
CREATE TRIGGER supertag_v2_watch_channel_message AFTER INSERT ON supertag_v2_messages
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 6, 1, NEW.message_id, '', '', '', COALESCE(c.team_id, ''), '', ''
        FROM supertag_v2_conversations c
        WHERE c.conversation_id = NEW.conversation_id AND c.kind = 2;
END;
CREATE TRIGGER supertag_v2_watch_mailbox_message AFTER INSERT ON supertag_v2_message_addressees
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 9, 1, m.message_id, NEW.tag_id, '', COALESCE(m.project_id, ''), '', '', ''
        FROM supertag_v2_messages m
        JOIN supertag_v2_conversations c ON c.conversation_id = m.conversation_id AND c.kind = 1
        WHERE m.conversation_id = NEW.conversation_id AND m.seq = NEW.seq;
END;
CREATE TRIGGER supertag_v2_watch_conversation_turn AFTER INSERT ON supertag_v2_messages
WHEN NEW.task_id IS NOT NULL
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 1, task_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_tasks WHERE task_id = NEW.task_id
          AND NOT EXISTS (SELECT 1 FROM supertag_v2_work_session_tasks r
                          WHERE r.task_id = NEW.task_id AND r.kind = 2);
    INSERT INTO supertag_v2_watch_append
        SELECT 3, 1, task_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_tasks WHERE task_id = NEW.task_id
          AND NOT EXISTS (SELECT 1 FROM supertag_v2_work_session_tasks r
                          WHERE r.task_id = NEW.task_id AND r.kind = 2);
END;
CREATE TRIGGER supertag_v2_watch_conversation_read AFTER UPDATE OF read_seq ON supertag_v2_conversation_members
WHEN NEW.member_kind = 2 AND NEW.read_seq <> OLD.read_seq
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 3, 2, t.member_id, t.member_id, '', '', '', '', NEW.member_id
        FROM supertag_v2_conversation_members t
        WHERE t.conversation_id = NEW.conversation_id AND t.member_kind = 1;
END;
CREATE TRIGGER supertag_v2_watch_session_input_offer
AFTER UPDATE OF offer_state ON supertag_v2_session_inputs
WHEN OLD.offer_state IS NOT NULL AND NEW.offer_state IS NOT OLD.offer_state
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 3, 2, task_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_tasks WHERE task_id = NEW.admitted_task_id AND owner <> '';
END;
CREATE TRIGGER supertag_v2_watch_project_created AFTER INSERT ON supertag_v2_projects
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 4, 1, NEW.project_id, NEW.owner_tag_id, '', NEW.project_id, '', '',
               CASE WHEN substr(NEW.created_by, 1, 5) = 'user:' OR substr(NEW.created_by, 1, 7) = 'client:' THEN NEW.created_by ELSE '' END;
END;
CREATE TRIGGER supertag_v2_watch_project_changed AFTER UPDATE ON supertag_v2_projects
WHEN NEW.revision <> OLD.revision OR NEW.status <> OLD.status
    OR NEW.limit_state <> OLD.limit_state
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 4, 2, NEW.project_id, NEW.owner_tag_id, '', NEW.project_id, '', '',
               CASE WHEN substr(NEW.created_by, 1, 5) = 'user:' OR substr(NEW.created_by, 1, 7) = 'client:' THEN NEW.created_by ELSE '' END;
END;
CREATE TRIGGER supertag_v2_watch_person_admission AFTER INSERT ON supertag_v2_admissions
WHEN substr(NEW.principal, 1, 5) = 'user:'
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 1, task_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_tasks WHERE task_id = NEW.task_id;
END;

-- A Project's own turns are session inputs keyed `project` or `project-home`, and one whose
-- creator is unknown acts as `project:<id>`. Inputs join a run only with the same requester.
UPDATE supertag_v2_session_inputs SET source_key = 'project' || substr(source_key, 10)
WHERE substr(source_key, 1, 10) = 'objective' || char(10);
UPDATE supertag_v2_session_inputs SET source_key = 'project-home' || substr(source_key, 15)
WHERE substr(source_key, 1, 15) = 'objective-home' || char(10);
UPDATE supertag_v2_session_inputs SET requester = 'project:' || substr(requester, 11)
WHERE substr(requester, 1, 10) = 'objective:';
-- The completion report is posted once per revision under this key.
UPDATE supertag_v2_project_notices SET notice_key = 'report:project-completed:' || substr(notice_key, 28)
WHERE substr(notice_key, 1, 27) = 'report:objective-completed:';
-- Inbox items for a budget or limit are keyed by kind, and a notification is sent once per key.
UPDATE supertag_v2_operator_notification_items SET item_key = 'project_budget:' || substr(item_key, 18)
WHERE substr(item_key, 1, 17) = 'objective_budget:';
UPDATE supertag_v2_operator_notification_items SET item_key = 'project_limit:' || substr(item_key, 17)
WHERE substr(item_key, 1, 16) = 'objective_limit:';
UPDATE supertag_v2_operator_notifications
SET item_keys = replace(replace(item_keys, '"objective_budget:', '"project_budget:'), '"objective_limit:', '"project_limit:')
WHERE item_keys LIKE '%"objective_%';
-- A Team manifest's wake limit field, whose manager is recorded by path.
UPDATE supertag_v2_manifest_fields SET path = 'spec.wakeLimits.perProjectPerHour'
WHERE path = 'spec.wakeLimits.perObjectivePerHour';
UPDATE supertag_v2_schema SET version=154 WHERE version=153;
