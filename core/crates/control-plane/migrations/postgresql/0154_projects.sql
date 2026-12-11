-- Objectives are now Projects. This renames every table, column, index, trigger and view that
-- carried the old name, and rewrites the stored keys that code reads back by prefix. Rows and IDs
-- are unchanged; audit entries keep the action and target names they were recorded with.

ALTER TABLE supertag_v2_objectives RENAME TO supertag_v2_projects;
ALTER TABLE supertag_v2_objective_sessions RENAME TO supertag_v2_project_sessions;
ALTER TABLE supertag_v2_objective_tasks RENAME TO supertag_v2_project_tasks;
ALTER TABLE supertag_v2_objective_operations RENAME TO supertag_v2_project_operations;
ALTER TABLE supertag_v2_objective_notices RENAME TO supertag_v2_project_notices;
ALTER TABLE supertag_v2_objective_questions RENAME TO supertag_v2_project_questions;
ALTER TABLE supertag_v2_surface_objectives RENAME TO supertag_v2_surface_projects;
ALTER TABLE supertag_v2_objective_asks RENAME TO supertag_v2_project_asks;
ALTER TABLE supertag_v2_team_halted_objectives RENAME TO supertag_v2_team_halted_projects;
ALTER TABLE supertag_v2_standing_objectives RENAME TO supertag_v2_standing_projects;

ALTER TABLE supertag_v2_tasks RENAME COLUMN finish_objective_signal TO finish_project_signal;
ALTER TABLE supertag_v2_projects RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_project_sessions RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_project_tasks RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_project_operations RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_project_notices RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_teams RENAME COLUMN wake_objective_hourly_limit TO wake_project_hourly_limit;
ALTER TABLE supertag_v2_watch_notices RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_project_questions RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_approvals RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_work_sessions RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_commit_reviews RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_artifact_review_evidence RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_artifact_review_evidence RENAME COLUMN objective_revision TO project_revision;
ALTER TABLE supertag_v2_surface_projects RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_attempt_changed_paths RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_attempt_overlaps RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_operator_notifications RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_schedules RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_messages RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_wake_limit_trips RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_session_inputs RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_project_asks RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_team_halted_projects RENAME COLUMN objective_id TO project_id;
ALTER TABLE supertag_v2_standing_projects RENAME COLUMN objective_id TO project_id;

-- A view keeps its own column names when the columns it reads are renamed.
ALTER VIEW supertag_v2_watch_append RENAME COLUMN objective_id TO project_id;
ALTER VIEW supertag_v2_task_audience RENAME COLUMN objective_id TO project_id;
ALTER VIEW supertag_v2_watch_tasks RENAME COLUMN objective_id TO project_id;

ALTER INDEX supertag_v2_objectives_pkey RENAME TO supertag_v2_projects_pkey;
ALTER INDEX supertag_v2_objectives_owner RENAME TO supertag_v2_projects_owner;
ALTER INDEX supertag_v2_objective_sessions_pkey RENAME TO supertag_v2_project_sessions_pkey;
ALTER INDEX supertag_v2_objective_tasks_pkey RENAME TO supertag_v2_project_tasks_pkey;
ALTER INDEX supertag_v2_objective_tasks_parent RENAME TO supertag_v2_project_tasks_parent;
ALTER INDEX supertag_v2_objective_operations_pkey RENAME TO supertag_v2_project_operations_pkey;
ALTER INDEX supertag_v2_objective_notices_pkey RENAME TO supertag_v2_project_notices_pkey;
ALTER INDEX supertag_v2_objective_notices_task_id_key RENAME TO supertag_v2_project_notices_task_id_key;
ALTER INDEX supertag_v2_objective_questions_pkey RENAME TO supertag_v2_project_questions_pkey;
ALTER INDEX supertag_v2_objective_questions_answer_task_id_key RENAME TO supertag_v2_project_questions_answer_task_id_key;
ALTER INDEX supertag_v2_objective_questions_task RENAME TO supertag_v2_project_questions_task;
ALTER INDEX supertag_v2_objective_questions_pending RENAME TO supertag_v2_project_questions_pending;
ALTER INDEX supertag_v2_commit_reviews_objective RENAME TO supertag_v2_commit_reviews_project;
ALTER INDEX supertag_v2_surface_objectives_pkey RENAME TO supertag_v2_surface_projects_pkey;
ALTER INDEX supertag_v2_surface_objectives_objective_id_key RENAME TO supertag_v2_surface_projects_project_id_key;
ALTER INDEX supertag_v2_objectives_home_task RENAME TO supertag_v2_projects_home_task;
ALTER INDEX supertag_v2_schedules_objective RENAME TO supertag_v2_schedules_project;
ALTER INDEX supertag_v2_objective_asks_pkey RENAME TO supertag_v2_project_asks_pkey;
ALTER INDEX supertag_v2_objective_asks_open RENAME TO supertag_v2_project_asks_open;
ALTER INDEX supertag_v2_team_halted_objectives_pkey RENAME TO supertag_v2_team_halted_projects_pkey;
ALTER INDEX supertag_v2_standing_objectives_pkey RENAME TO supertag_v2_standing_projects_pkey;
ALTER INDEX supertag_v2_standing_objectives_held RENAME TO supertag_v2_standing_projects_held;
ALTER INDEX supertag_v2_standing_objectives_role RENAME TO supertag_v2_standing_projects_role;

ALTER TABLE supertag_v2_projects RENAME CONSTRAINT supertag_v2_objectives_ongoing_check TO supertag_v2_projects_ongoing_check;
ALTER TABLE supertag_v2_projects RENAME CONSTRAINT supertag_v2_objectives_revision_check TO supertag_v2_projects_revision_check;
ALTER TABLE supertag_v2_projects RENAME CONSTRAINT supertag_v2_objectives_budget_limit_minor_check TO supertag_v2_projects_budget_limit_minor_check;
ALTER TABLE supertag_v2_projects RENAME CONSTRAINT supertag_v2_objectives_idle_wake_count_check TO supertag_v2_projects_idle_wake_count_check;
ALTER TABLE supertag_v2_projects RENAME CONSTRAINT supertag_v2_objectives_owner_tag_id_fkey TO supertag_v2_projects_owner_tag_id_fkey;
ALTER TABLE supertag_v2_projects RENAME CONSTRAINT supertag_v2_objectives_starting_task_id_fkey TO supertag_v2_projects_starting_task_id_fkey;
ALTER TABLE supertag_v2_project_sessions RENAME CONSTRAINT supertag_v2_objective_sessions_tag_id_fkey TO supertag_v2_project_sessions_tag_id_fkey;
ALTER TABLE supertag_v2_project_sessions RENAME CONSTRAINT supertag_v2_objective_sessions_objective_id_fkey TO supertag_v2_project_sessions_project_id_fkey;
ALTER TABLE supertag_v2_project_tasks RENAME CONSTRAINT supertag_v2_objective_tasks_kind_check TO supertag_v2_project_tasks_kind_check;
ALTER TABLE supertag_v2_project_tasks RENAME CONSTRAINT supertag_v2_objective_tasks_task_id_fkey TO supertag_v2_project_tasks_task_id_fkey;
ALTER TABLE supertag_v2_project_tasks RENAME CONSTRAINT supertag_v2_objective_tasks_objective_id_fkey TO supertag_v2_project_tasks_project_id_fkey;
ALTER TABLE supertag_v2_project_operations RENAME CONSTRAINT supertag_v2_objective_operations_objective_id_fkey TO supertag_v2_project_operations_project_id_fkey;
ALTER TABLE supertag_v2_project_operations RENAME CONSTRAINT supertag_v2_objective_operations_task_id_fkey TO supertag_v2_project_operations_task_id_fkey;
ALTER TABLE supertag_v2_project_notices RENAME CONSTRAINT supertag_v2_objective_notices_objective_id_fkey TO supertag_v2_project_notices_project_id_fkey;
ALTER TABLE supertag_v2_project_notices RENAME CONSTRAINT supertag_v2_objective_notices_task_id_fkey TO supertag_v2_project_notices_task_id_fkey;
ALTER TABLE supertag_v2_project_questions RENAME CONSTRAINT supertag_v2_objective_questions_check TO supertag_v2_project_questions_check;
ALTER TABLE supertag_v2_project_questions RENAME CONSTRAINT supertag_v2_objective_questions_task_id_fkey TO supertag_v2_project_questions_task_id_fkey;
ALTER TABLE supertag_v2_project_questions RENAME CONSTRAINT supertag_v2_objective_questions_objective_id_fkey TO supertag_v2_project_questions_project_id_fkey;
ALTER TABLE supertag_v2_project_questions RENAME CONSTRAINT supertag_v2_objective_questions_answer_task_id_fkey TO supertag_v2_project_questions_answer_task_id_fkey;
ALTER TABLE supertag_v2_approvals RENAME CONSTRAINT supertag_v2_approvals_objective_id_fkey TO supertag_v2_approvals_project_id_fkey;
ALTER TABLE supertag_v2_work_sessions RENAME CONSTRAINT supertag_v2_work_sessions_objective_id_fkey TO supertag_v2_work_sessions_project_id_fkey;
ALTER TABLE supertag_v2_commit_reviews RENAME CONSTRAINT supertag_v2_commit_reviews_objective_id_fkey TO supertag_v2_commit_reviews_project_id_fkey;
ALTER TABLE supertag_v2_artifact_review_evidence RENAME CONSTRAINT supertag_v2_artifact_review_evidence_objective_id_fkey TO supertag_v2_artifact_review_evidence_project_id_fkey;
ALTER TABLE supertag_v2_surface_projects RENAME CONSTRAINT supertag_v2_surface_objectives_objective_id_fkey TO supertag_v2_surface_projects_project_id_fkey;
ALTER TABLE supertag_v2_surface_projects RENAME CONSTRAINT supertag_v2_surface_objectives_tag_id_fkey TO supertag_v2_surface_projects_tag_id_fkey;
ALTER TABLE supertag_v2_projects RENAME CONSTRAINT supertag_v2_objectives_notification_task_id_fkey TO supertag_v2_projects_notification_task_id_fkey;
ALTER TABLE supertag_v2_projects RENAME CONSTRAINT supertag_v2_objectives_home_task_id_fkey TO supertag_v2_projects_home_task_id_fkey;
ALTER TABLE supertag_v2_schedules RENAME CONSTRAINT supertag_v2_schedules_objective_id_fkey TO supertag_v2_schedules_project_id_fkey;
ALTER TABLE supertag_v2_teams RENAME CONSTRAINT supertag_v2_teams_wake_objective_hourly_limit_check TO supertag_v2_teams_wake_project_hourly_limit_check;
ALTER TABLE supertag_v2_project_asks RENAME CONSTRAINT supertag_v2_objective_asks_check TO supertag_v2_project_asks_check;
ALTER TABLE supertag_v2_project_asks RENAME CONSTRAINT supertag_v2_objective_asks_message_id_fkey TO supertag_v2_project_asks_message_id_fkey;
ALTER TABLE supertag_v2_project_asks RENAME CONSTRAINT supertag_v2_objective_asks_objective_id_fkey TO supertag_v2_project_asks_project_id_fkey;
ALTER TABLE supertag_v2_project_asks RENAME CONSTRAINT supertag_v2_objective_asks_task_id_fkey TO supertag_v2_project_asks_task_id_fkey;
ALTER TABLE supertag_v2_project_asks RENAME CONSTRAINT supertag_v2_objective_asks_answer_message_id_fkey TO supertag_v2_project_asks_answer_message_id_fkey;
ALTER TABLE supertag_v2_project_asks RENAME CONSTRAINT supertag_v2_objective_asks_answer_task_id_fkey TO supertag_v2_project_asks_answer_task_id_fkey;
ALTER TABLE supertag_v2_team_halted_projects RENAME CONSTRAINT supertag_v2_team_halted_objectives_team_id_fkey TO supertag_v2_team_halted_projects_team_id_fkey;
ALTER TABLE supertag_v2_team_halted_projects RENAME CONSTRAINT supertag_v2_team_halted_objectives_objective_id_fkey TO supertag_v2_team_halted_projects_project_id_fkey;
ALTER TABLE supertag_v2_standing_projects RENAME CONSTRAINT supertag_v2_standing_objectives_objective_id_fkey TO supertag_v2_standing_projects_project_id_fkey;

ALTER TRIGGER supertag_v2_watch_objective_task_linked ON supertag_v2_project_tasks RENAME TO supertag_v2_watch_project_task_linked;
ALTER TRIGGER supertag_v2_watch_objective_created ON supertag_v2_projects RENAME TO supertag_v2_watch_project_created;
ALTER TRIGGER supertag_v2_watch_objective_changed ON supertag_v2_projects RENAME TO supertag_v2_watch_project_changed;
ALTER FUNCTION supertag_v2_watch_objective_task_linked() RENAME TO supertag_v2_watch_project_task_linked;
ALTER FUNCTION supertag_v2_watch_objective_created() RENAME TO supertag_v2_watch_project_created;
ALTER FUNCTION supertag_v2_watch_objective_changed() RENAME TO supertag_v2_watch_project_changed;

-- Trigger functions name tables and columns in their bodies, which a rename does not rewrite.
CREATE OR REPLACE FUNCTION supertag_v2_watch_append_notice() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE supertag_v2_watch_state SET head = head + 1 WHERE singleton = 1;
    INSERT INTO supertag_v2_watch_notices
    SELECT head, NEW.kind, NEW.reason, NEW.resource_id, NEW.tag_id, NEW.session_id,
           NEW.project_id, NEW.team_id, NEW.conversation, NEW.owner, CAST(EXTRACT(EPOCH FROM clock_timestamp()) * 1000 AS BIGINT)
    FROM supertag_v2_watch_state WHERE singleton = 1;
    RETURN NEW;
END;
$$;
CREATE OR REPLACE FUNCTION supertag_v2_watch_task_created() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 1, task_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_tasks WHERE task_id = NEW.task_id;
    RETURN NULL;
END;
$$;
CREATE OR REPLACE FUNCTION supertag_v2_watch_task_changed() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 2, task_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_tasks WHERE task_id = NEW.task_id;
    RETURN NULL;
END;
$$;
CREATE OR REPLACE FUNCTION supertag_v2_watch_project_task_linked() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 2, task_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_tasks WHERE task_id = NEW.task_id;
    RETURN NULL;
END;
$$;
CREATE OR REPLACE FUNCTION supertag_v2_watch_project_created() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 4, 1, NEW.project_id, NEW.owner_tag_id, '', NEW.project_id, '', '',
               CASE WHEN substr(NEW.created_by, 1, 5) = 'user:' OR substr(NEW.created_by, 1, 7) = 'client:' THEN NEW.created_by ELSE '' END;
    RETURN NULL;
END;
$$;
CREATE OR REPLACE FUNCTION supertag_v2_watch_project_changed() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 4, 2, NEW.project_id, NEW.owner_tag_id, '', NEW.project_id, '', '',
               CASE WHEN substr(NEW.created_by, 1, 5) = 'user:' OR substr(NEW.created_by, 1, 7) = 'client:' THEN NEW.created_by ELSE '' END;
    RETURN NULL;
END;
$$;
CREATE OR REPLACE FUNCTION supertag_v2_watch_work_session_task_linked() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 1, task_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_tasks
        WHERE task_id = NEW.task_id AND (NEW.kind = 1 OR owner <> '');
    INSERT INTO supertag_v2_watch_append
        SELECT 3, 1, task_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_tasks
        WHERE task_id = NEW.task_id AND NEW.kind = 2 AND owner <> '';
    RETURN NULL;
END;
$$;
CREATE OR REPLACE FUNCTION supertag_v2_watch_schedule() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    item supertag_v2_schedules%ROWTYPE;
    reason BIGINT;
BEGIN
    IF TG_OP = 'DELETE' THEN
        item := OLD;
        reason := 3;
    ELSE
        item := NEW;
        reason := CASE WHEN TG_OP = 'INSERT' THEN 1 ELSE 2 END;
    END IF;
    INSERT INTO supertag_v2_watch_append
        SELECT 7, reason, item.schedule_id, item.tag_id, item.session_id,
               COALESCE(item.project_id, ''), '', '', COALESCE(item.audience_principal, '');
    RETURN NULL;
END;
$$;
CREATE OR REPLACE FUNCTION supertag_v2_watch_mailbox_message() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 9, 1, m.message_id, NEW.tag_id, '', COALESCE(m.project_id, ''), '', '', ''
        FROM supertag_v2_messages m
        JOIN supertag_v2_conversations c ON c.conversation_id = m.conversation_id AND c.kind = 1
        WHERE m.conversation_id = NEW.conversation_id AND m.seq = NEW.seq;
    RETURN NULL;
END;
$$;
CREATE OR REPLACE FUNCTION supertag_v2_watch_conversation_turn() RETURNS trigger LANGUAGE plpgsql AS $$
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
    RETURN NULL;
END;
$$;
CREATE OR REPLACE FUNCTION supertag_v2_watch_session_input_offer() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 3, 2, task_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_tasks WHERE task_id = NEW.admitted_task_id AND owner <> '';
    RETURN NULL;
END;
$$;
CREATE OR REPLACE FUNCTION supertag_v2_watch_person_admission() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 1, task_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_tasks WHERE task_id = NEW.task_id;
    RETURN NULL;
END;
$$;

-- A Project's own turns are session inputs keyed `project` or `project-home`, and one whose
-- creator is unknown acts as `project:<id>`. Inputs join a run only with the same requester.
UPDATE supertag_v2_session_inputs SET source_key = 'project' || substr(source_key, 10)
WHERE substr(source_key, 1, 10) = 'objective' || chr(10);
UPDATE supertag_v2_session_inputs SET source_key = 'project-home' || substr(source_key, 15)
WHERE substr(source_key, 1, 15) = 'objective-home' || chr(10);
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
