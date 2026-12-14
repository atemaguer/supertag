-- A Task is now a Run, and a Task Attempt an Attempt. This renames every table, column, index,
-- trigger and view that carried the old name, and rewrites the stored keys that code reads back by
-- prefix. Rows and IDs are unchanged; audit entries keep the action and target names they were
-- recorded with.


-- SQLite cannot rename a view's columns or an index, so the views and triggers that name a Task,
-- and the indexes named after one, are dropped here and created again below under the new names.

DROP TRIGGER supertag_v2_watch_conversation_turn;
DROP TRIGGER supertag_v2_watch_person_admission;
DROP TRIGGER supertag_v2_watch_project_task_linked;
DROP TRIGGER supertag_v2_watch_session_input_offer;
DROP TRIGGER supertag_v2_watch_task_changed;
DROP TRIGGER supertag_v2_watch_task_created;
DROP TRIGGER supertag_v2_watch_work_session_task_linked;
DROP VIEW supertag_v2_task_audience;
DROP VIEW supertag_v2_watch_tasks;
DROP INDEX supertag_v2_approvals_task;
DROP INDEX supertag_v2_artifact_captures_task;
DROP INDEX supertag_v2_attempt_usage_task;
DROP INDEX supertag_v2_checkpoints_task;
DROP INDEX supertag_v2_claims_task;
DROP INDEX supertag_v2_native_usage_task;
DROP INDEX supertag_v2_project_questions_task;
DROP INDEX supertag_v2_project_tasks_parent;
DROP INDEX supertag_v2_projects_home_task;
DROP INDEX supertag_v2_session_conflict_wakes_task;
DROP INDEX supertag_v2_session_messages_task;
DROP INDEX supertag_v2_task_file_locations_task;
DROP INDEX supertag_v2_task_traces_session;
DROP INDEX supertag_v2_task_traces_task;
DROP INDEX supertag_v2_tasks_halt_requeue;
DROP INDEX supertag_v2_tasks_host_generation;
DROP INDEX supertag_v2_tasks_lease_expiry;
DROP INDEX supertag_v2_tasks_pending;
DROP INDEX supertag_v2_tasks_session_order;
DROP INDEX supertag_v2_tasks_session_queue;
DROP INDEX supertag_v2_work_session_questions_task;
DROP INDEX supertag_v2_work_session_tasks_session;
DROP INDEX supertag_v2_work_session_tasks_starter;

ALTER TABLE supertag_v2_project_tasks RENAME TO supertag_v2_project_runs;
ALTER TABLE supertag_v2_task_events RENAME TO supertag_v2_run_events;
ALTER TABLE supertag_v2_task_file_locations RENAME TO supertag_v2_run_file_locations;
ALTER TABLE supertag_v2_task_trace_objects RENAME TO supertag_v2_run_trace_objects;
ALTER TABLE supertag_v2_task_traces RENAME TO supertag_v2_run_traces;
ALTER TABLE supertag_v2_tasks RENAME TO supertag_v2_runs;
ALTER TABLE supertag_v2_work_session_tasks RENAME TO supertag_v2_work_session_runs;

ALTER TABLE supertag_v2_admissions RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_approval_continuation_stops RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_approval_continuation_stops RENAME COLUMN notice_task_id TO notice_run_id;
ALTER TABLE supertag_v2_approval_wait_requests RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_approval_waits RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_approval_waits RENAME COLUMN continuation_task_id TO continuation_run_id;
ALTER TABLE supertag_v2_approvals RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_artifact_acquisitions RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_artifact_captures RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_artifact_context_grants RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_artifact_review_evidence RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_attempt_changed_paths RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_attempt_context_resolutions RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_attempt_credentials RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_attempt_network_logs RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_attempt_resolutions RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_attempt_usage RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_checkpoints RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_claims RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_commit_reviews RENAME COLUMN source_task_id TO source_run_id;
ALTER TABLE supertag_v2_commit_reviews RENAME COLUMN verdict_task_id TO verdict_run_id;
ALTER TABLE supertag_v2_commit_reviews RENAME COLUMN notice_task_id TO notice_run_id;
ALTER TABLE supertag_v2_context_resolutions RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_effect_receipts RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_github_deliveries RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_github_sources RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_inbound_events RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_landing_check_failures RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_lark_events RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_lark_messages RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_linear_deliveries RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_linear_sources RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_local_landings RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_mcp_effects RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_memory_reviews RENAME COLUMN review_task_id TO review_run_id;
ALTER TABLE supertag_v2_message_asks RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_message_asks RENAME COLUMN answer_task_id TO answer_run_id;
ALTER TABLE supertag_v2_messages RENAME COLUMN source_task_id TO source_run_id;
ALTER TABLE supertag_v2_messages RENAME COLUMN origin_task_id TO origin_run_id;
ALTER TABLE supertag_v2_messages RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_microsoft_teams_activities RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_native_memory_stores RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_native_memory_volume_heads RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_native_usage RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_owed_turns RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_owed_turns RENAME COLUMN carrier_task_id TO carrier_run_id;
ALTER TABLE supertag_v2_proactive_posts RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_project_asks RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_project_asks RENAME COLUMN answer_task_id TO answer_run_id;
ALTER TABLE supertag_v2_project_notices RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_project_operations RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_project_questions RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_project_questions RENAME COLUMN answer_task_id TO answer_run_id;
ALTER TABLE supertag_v2_project_runs RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_projects RENAME COLUMN starting_task_id TO starting_run_id;
ALTER TABLE supertag_v2_projects RENAME COLUMN notification_task_id TO notification_run_id;
ALTER TABLE supertag_v2_projects RENAME COLUMN home_task_id TO home_run_id;
ALTER TABLE supertag_v2_question_answers RENAME COLUMN answer_task_id TO answer_run_id;
ALTER TABLE supertag_v2_replies RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_reply_progress RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_reply_progress_claims RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_resource_entries RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_schedule_fires RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_schedules RENAME COLUMN origin_task_id TO origin_run_id;
ALTER TABLE supertag_v2_schedules RENAME COLUMN last_task_id TO last_run_id;
ALTER TABLE supertag_v2_session_conflict_wakes RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_session_inputs RENAME COLUMN admitted_task_id TO admitted_run_id;
ALTER TABLE supertag_v2_session_inputs RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_session_inputs RENAME COLUMN offer_task_id TO offer_run_id;
ALTER TABLE supertag_v2_session_inputs RENAME COLUMN origin_task_id TO origin_run_id;
ALTER TABLE supertag_v2_session_inputs RENAME COLUMN release_task_id TO release_run_id;
ALTER TABLE supertag_v2_session_messages RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_session_summaries RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_slack_events RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_slack_messages RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_run_events RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_run_file_locations RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_run_traces RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_runs RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_trace_steps RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_trigger_deliveries RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_wake_pairs RENAME COLUMN origin_task_id TO origin_run_id;
ALTER TABLE supertag_v2_work_session_continuations RENAME COLUMN starter_task_id TO starter_run_id;
ALTER TABLE supertag_v2_work_session_continuations RENAME COLUMN child_task_id TO child_run_id;
ALTER TABLE supertag_v2_work_session_questions RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_work_session_questions RENAME COLUMN answer_task_id TO answer_run_id;
ALTER TABLE supertag_v2_work_session_reports RENAME COLUMN child_task_id TO child_run_id;
ALTER TABLE supertag_v2_work_session_reports RENAME COLUMN report_task_id TO report_run_id;
ALTER TABLE supertag_v2_work_session_starts RENAME COLUMN starter_task_id TO starter_run_id;
ALTER TABLE supertag_v2_work_session_starts RENAME COLUMN child_task_id TO child_run_id;
ALTER TABLE supertag_v2_work_session_runs RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_work_session_runs RENAME COLUMN starter_task_id TO starter_run_id;
ALTER TABLE supertag_v2_work_sessions RENAME COLUMN starter_task_id TO starter_run_id;
ALTER TABLE supertag_v2_work_sessions RENAME COLUMN latest_task_id TO latest_run_id;
ALTER TABLE supertag_v2_workspace_deliveries RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_workspace_landings RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_workspace_mcp_attempts RENAME COLUMN task_id TO run_id;
ALTER TABLE supertag_v2_workspace_mount_writes RENAME COLUMN task_id TO run_id;

CREATE INDEX supertag_v2_approvals_run ON supertag_v2_approvals(run_id,attempt_id);
CREATE INDEX supertag_v2_artifact_captures_run ON supertag_v2_artifact_captures(run_id, committed_order DESC)
    WHERE committed_order IS NOT NULL;
CREATE INDEX supertag_v2_attempt_usage_run ON supertag_v2_attempt_usage(run_id);
CREATE INDEX supertag_v2_checkpoints_run ON supertag_v2_checkpoints(run_id);
CREATE INDEX supertag_v2_claims_run ON supertag_v2_claims (run_id);
CREATE INDEX supertag_v2_native_usage_run ON supertag_v2_native_usage(run_id,attempt_id,sequence);
CREATE INDEX supertag_v2_project_questions_run ON supertag_v2_project_questions(run_id, attempt_id);
CREATE INDEX supertag_v2_project_runs_parent ON supertag_v2_project_runs(project_id, run_id);
CREATE UNIQUE INDEX supertag_v2_projects_home_run ON supertag_v2_projects(home_run_id);
CREATE INDEX supertag_v2_session_conflict_wakes_run
    ON supertag_v2_session_conflict_wakes(run_id);
CREATE INDEX supertag_v2_session_messages_run ON supertag_v2_session_messages(run_id);
CREATE INDEX supertag_v2_run_file_locations_run ON supertag_v2_run_file_locations (run_id);
CREATE INDEX supertag_v2_run_traces_session
    ON supertag_v2_run_traces (tag_id, session_id, created_at_ms);
CREATE INDEX supertag_v2_run_traces_run ON supertag_v2_run_traces (run_id, created_at_ms);
CREATE INDEX supertag_v2_runs_halt_requeue ON supertag_v2_runs(run_id) WHERE halt_requeue = 1;
CREATE INDEX supertag_v2_runs_host_generation ON supertag_v2_runs(host_principal, host_generation, state);
CREATE INDEX supertag_v2_runs_lease_expiry ON supertag_v2_runs(state, lease_expires_at_ms);
CREATE INDEX supertag_v2_runs_pending ON supertag_v2_runs(state, accepted_order);
CREATE INDEX supertag_v2_runs_session_order
    ON supertag_v2_runs (tag_id, session_id, accepted_order);
CREATE INDEX supertag_v2_runs_session_queue ON supertag_v2_runs(tag_id, session_id, state, accepted_order);
CREATE INDEX supertag_v2_work_session_questions_run ON supertag_v2_work_session_questions(run_id);
CREATE INDEX supertag_v2_work_session_runs_session
    ON supertag_v2_work_session_runs (work_session_id, kind);
CREATE INDEX supertag_v2_work_session_runs_starter ON supertag_v2_work_session_runs(starter_run_id, kind);

CREATE VIEW supertag_v2_run_audience AS
SELECT t.run_id, t.tag_id, t.session_id, COALESCE(o.project_id, ws.project_id, '') AS project_id,
       '' AS conversation,
       COALESCE(c.principal, parent.principal,
                CASE WHEN substr(obj.created_by, 1, 5) = 'user:' OR substr(obj.created_by, 1, 7) = 'client:' THEN obj.created_by END,
                NULLIF(mr.audience_principal, ''),
                CASE WHEN substr(ad.principal, 1, 5) = 'user:' THEN ad.principal END, '') AS owner
FROM supertag_v2_runs t
LEFT JOIN supertag_v2_messages m ON m.run_id = t.run_id
LEFT JOIN supertag_v2_conversation_sessions c ON c.session_id = t.session_id AND c.tag_id = t.tag_id
LEFT JOIN supertag_v2_work_session_runs wt ON wt.run_id = t.run_id
LEFT JOIN supertag_v2_work_sessions ws ON ws.work_session_id = wt.work_session_id
LEFT JOIN supertag_v2_conversation_sessions parent ON parent.session_id = ws.parent_session_id
    AND parent.tag_id = ws.parent_tag_id
LEFT JOIN supertag_v2_project_runs o ON o.run_id = t.run_id
LEFT JOIN supertag_v2_projects obj ON obj.project_id = COALESCE(o.project_id, ws.project_id)
LEFT JOIN supertag_v2_memory_reviews mr ON mr.tag_id = t.tag_id AND mr.session_id = t.session_id
LEFT JOIN supertag_v2_admissions ad ON ad.run_id = t.run_id
WHERE (substr(t.session_id, 1, 5) <> 'work/'
       OR (wt.kind = 1 AND ws.work_session_id = t.session_id AND ws.tag_id = t.tag_id
           AND (substr(ws.parent_session_id, 1, 13) <> 'conversation/' OR parent.session_id IS NOT NULL)))
  AND (substr(t.session_id, 1, 13) <> 'conversation/'
       OR (c.session_id IS NOT NULL AND (m.run_id IS NOT NULL
           OR (wt.kind = 2 AND ws.parent_session_id = t.session_id AND ws.parent_tag_id = t.tag_id))));
CREATE VIEW supertag_v2_watch_runs AS
SELECT run_id, tag_id, session_id, project_id, conversation, owner
FROM supertag_v2_run_audience;

CREATE TRIGGER supertag_v2_watch_run_created AFTER INSERT ON supertag_v2_runs
WHEN substr(NEW.session_id, 1, 13) <> 'conversation/'
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 1, run_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_runs WHERE run_id = NEW.run_id;
END;
CREATE TRIGGER supertag_v2_watch_run_changed AFTER UPDATE ON supertag_v2_runs
WHEN NEW.state <> OLD.state OR NEW.result IS DISTINCT FROM OLD.result
    OR NEW.attempt_id IS DISTINCT FROM OLD.attempt_id OR NEW.next_sequence <> OLD.next_sequence
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 2, run_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_runs WHERE run_id = NEW.run_id;
END;
CREATE TRIGGER supertag_v2_watch_project_run_linked AFTER INSERT ON supertag_v2_project_runs
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 2, run_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_runs WHERE run_id = NEW.run_id;
END;
CREATE TRIGGER supertag_v2_watch_work_session_run_linked AFTER INSERT ON supertag_v2_work_session_runs
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 1, run_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_runs
        WHERE run_id = NEW.run_id AND (NEW.kind = 1 OR owner <> '');
    INSERT INTO supertag_v2_watch_append
        SELECT 3, 1, run_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_runs
        WHERE run_id = NEW.run_id AND NEW.kind = 2 AND owner <> '';
END;
CREATE TRIGGER supertag_v2_watch_conversation_turn AFTER INSERT ON supertag_v2_messages
WHEN NEW.run_id IS NOT NULL
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 1, run_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_runs WHERE run_id = NEW.run_id
          AND NOT EXISTS (SELECT 1 FROM supertag_v2_work_session_runs r
                          WHERE r.run_id = NEW.run_id AND r.kind = 2);
    INSERT INTO supertag_v2_watch_append
        SELECT 3, 1, run_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_runs WHERE run_id = NEW.run_id
          AND NOT EXISTS (SELECT 1 FROM supertag_v2_work_session_runs r
                          WHERE r.run_id = NEW.run_id AND r.kind = 2);
END;
CREATE TRIGGER supertag_v2_watch_session_input_offer
AFTER UPDATE OF offer_state ON supertag_v2_session_inputs
WHEN OLD.offer_state IS NOT NULL AND NEW.offer_state IS NOT OLD.offer_state
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 3, 2, run_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_runs WHERE run_id = NEW.admitted_run_id AND owner <> '';
END;
CREATE TRIGGER supertag_v2_watch_person_admission AFTER INSERT ON supertag_v2_admissions
WHEN substr(NEW.principal, 1, 5) = 'user:'
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 1, run_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_runs WHERE run_id = NEW.run_id;
END;

-- Inbox items for a Run that needs attention are keyed by kind, and a notification is sent once
-- per key.
UPDATE supertag_v2_operator_notification_items SET item_key = 'run_attention:' || substr(item_key, 16)
WHERE substr(item_key, 1, 15) = 'task_attention:';
UPDATE supertag_v2_operator_notification_items SET item_key = 'run_interrupted:' || substr(item_key, 18)
WHERE substr(item_key, 1, 17) = 'task_interrupted:';
UPDATE supertag_v2_operator_notifications
SET item_keys = replace(replace(item_keys, '"task_attention:', '"run_attention:'), '"task_interrupted:', '"run_interrupted:')
WHERE item_keys LIKE '%"task_%';
-- A Team manifest's wake limit field, whose manager is recorded by path.
UPDATE supertag_v2_manifest_fields SET path = 'spec.wakeLimits.mutualPerRun'
WHERE path = 'spec.wakeLimits.mutualPerTask';
UPDATE supertag_v2_schema SET version=161 WHERE version=160;
