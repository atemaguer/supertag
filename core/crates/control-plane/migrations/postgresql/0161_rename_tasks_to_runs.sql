-- A Task is now a Run, and a Task Attempt an Attempt. This renames every table, column, index,
-- trigger and view that carried the old name, and rewrites the stored keys that code reads back by
-- prefix. Rows and IDs are unchanged; audit entries keep the action and target names they were
-- recorded with.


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

-- A view keeps its own column names when the columns it reads are renamed.
ALTER VIEW supertag_v2_task_audience RENAME TO supertag_v2_run_audience;
ALTER VIEW supertag_v2_watch_tasks RENAME TO supertag_v2_watch_runs;
ALTER VIEW supertag_v2_run_audience RENAME COLUMN task_id TO run_id;
ALTER VIEW supertag_v2_watch_runs RENAME COLUMN task_id TO run_id;

ALTER INDEX supertag_v2_admissions_task_id_key RENAME TO supertag_v2_admissions_run_id_key;
ALTER INDEX supertag_v2_approval_continuation_stops_notice_task_id_key RENAME TO supertag_v2_approval_continuation_stops_notice_run_id_key;
ALTER INDEX supertag_v2_approval_waits_continuation_task_id_key RENAME TO supertag_v2_approval_waits_continuation_run_id_key;
ALTER INDEX supertag_v2_approvals_task RENAME TO supertag_v2_approvals_run;
ALTER INDEX supertag_v2_artifact_captures_task RENAME TO supertag_v2_artifact_captures_run;
ALTER INDEX supertag_v2_attempt_usage_task RENAME TO supertag_v2_attempt_usage_run;
ALTER INDEX supertag_v2_checkpoints_task RENAME TO supertag_v2_checkpoints_run;
ALTER INDEX supertag_v2_claims_task RENAME TO supertag_v2_claims_run;
ALTER INDEX supertag_v2_commit_reviews_notice_task_id_key RENAME TO supertag_v2_commit_reviews_notice_run_id_key;
ALTER INDEX supertag_v2_github_sources_task_id_key RENAME TO supertag_v2_github_sources_run_id_key;
ALTER INDEX supertag_v2_inbound_events_task_id_key RENAME TO supertag_v2_inbound_events_run_id_key;
ALTER INDEX supertag_v2_lark_messages_task_id_key RENAME TO supertag_v2_lark_messages_run_id_key;
ALTER INDEX supertag_v2_linear_sources_task_id_key RENAME TO supertag_v2_linear_sources_run_id_key;
ALTER INDEX supertag_v2_messages_task_id_key RENAME TO supertag_v2_messages_run_id_key;
ALTER INDEX supertag_v2_microsoft_teams_activities_task_id_key RENAME TO supertag_v2_microsoft_teams_activities_run_id_key;
ALTER INDEX supertag_v2_native_usage_task RENAME TO supertag_v2_native_usage_run;
ALTER INDEX supertag_v2_project_notices_task_id_key RENAME TO supertag_v2_project_notices_run_id_key;
ALTER INDEX supertag_v2_project_questions_answer_task_id_key RENAME TO supertag_v2_project_questions_answer_run_id_key;
ALTER INDEX supertag_v2_project_questions_task RENAME TO supertag_v2_project_questions_run;
ALTER INDEX supertag_v2_project_tasks_parent RENAME TO supertag_v2_project_runs_parent;
ALTER INDEX supertag_v2_project_tasks_pkey RENAME TO supertag_v2_project_runs_pkey;
ALTER INDEX supertag_v2_projects_home_task RENAME TO supertag_v2_projects_home_run;
ALTER INDEX supertag_v2_replies_task_id_key RENAME TO supertag_v2_replies_run_id_key;
ALTER INDEX supertag_v2_schedule_fires_task_id_key RENAME TO supertag_v2_schedule_fires_run_id_key;
ALTER INDEX supertag_v2_session_conflict_wakes_task RENAME TO supertag_v2_session_conflict_wakes_run;
ALTER INDEX supertag_v2_session_messages_task RENAME TO supertag_v2_session_messages_run;
ALTER INDEX supertag_v2_slack_messages_task_id_key RENAME TO supertag_v2_slack_messages_run_id_key;
ALTER INDEX supertag_v2_task_events_pkey RENAME TO supertag_v2_run_events_pkey;
ALTER INDEX supertag_v2_task_file_locations_pkey RENAME TO supertag_v2_run_file_locations_pkey;
ALTER INDEX supertag_v2_task_file_locations_task RENAME TO supertag_v2_run_file_locations_run;
ALTER INDEX supertag_v2_task_trace_objects_pkey RENAME TO supertag_v2_run_trace_objects_pkey;
ALTER INDEX supertag_v2_task_traces_pkey RENAME TO supertag_v2_run_traces_pkey;
ALTER INDEX supertag_v2_task_traces_session RENAME TO supertag_v2_run_traces_session;
ALTER INDEX supertag_v2_task_traces_task RENAME TO supertag_v2_run_traces_run;
ALTER INDEX supertag_v2_tasks_accepted_order_key RENAME TO supertag_v2_runs_accepted_order_key;
ALTER INDEX supertag_v2_tasks_attempt_id_key RENAME TO supertag_v2_runs_attempt_id_key;
ALTER INDEX supertag_v2_tasks_halt_requeue RENAME TO supertag_v2_runs_halt_requeue;
ALTER INDEX supertag_v2_tasks_host_generation RENAME TO supertag_v2_runs_host_generation;
ALTER INDEX supertag_v2_tasks_lease_expiry RENAME TO supertag_v2_runs_lease_expiry;
ALTER INDEX supertag_v2_tasks_pending RENAME TO supertag_v2_runs_pending;
ALTER INDEX supertag_v2_tasks_pkey RENAME TO supertag_v2_runs_pkey;
ALTER INDEX supertag_v2_tasks_session_order RENAME TO supertag_v2_runs_session_order;
ALTER INDEX supertag_v2_tasks_session_queue RENAME TO supertag_v2_runs_session_queue;
ALTER INDEX supertag_v2_work_session_continuations_child_task_id_key RENAME TO supertag_v2_work_session_continuations_child_run_id_key;
ALTER INDEX supertag_v2_work_session_questions_answer_task_id_key RENAME TO supertag_v2_work_session_questions_answer_run_id_key;
ALTER INDEX supertag_v2_work_session_questions_task RENAME TO supertag_v2_work_session_questions_run;
ALTER INDEX supertag_v2_work_session_reports_report_task_id_key RENAME TO supertag_v2_work_session_reports_report_run_id_key;
ALTER INDEX supertag_v2_work_session_tasks_pkey RENAME TO supertag_v2_work_session_runs_pkey;
ALTER INDEX supertag_v2_work_session_tasks_session RENAME TO supertag_v2_work_session_runs_session;
ALTER INDEX supertag_v2_work_session_tasks_starter RENAME TO supertag_v2_work_session_runs_starter;
ALTER INDEX supertag_v2_work_sessions_latest_task_id_key RENAME TO supertag_v2_work_sessions_latest_run_id_key;

ALTER TABLE supertag_v2_admissions RENAME CONSTRAINT supertag_v2_admissions_task_id_fkey TO supertag_v2_admissions_run_id_fkey;
ALTER TABLE supertag_v2_approval_continuation_stops RENAME CONSTRAINT supertag_v2_approval_continuation_stops_notice_task_id_fkey TO supertag_v2_approval_continuation_stops_notice_run_id_fkey;
ALTER TABLE supertag_v2_approval_continuation_stops RENAME CONSTRAINT supertag_v2_approval_continuation_stops_task_id_fkey TO supertag_v2_approval_continuation_stops_run_id_fkey;
ALTER TABLE supertag_v2_approval_wait_requests RENAME CONSTRAINT supertag_v2_approval_wait_requests_task_id_fkey TO supertag_v2_approval_wait_requests_run_id_fkey;
ALTER TABLE supertag_v2_approval_waits RENAME CONSTRAINT supertag_v2_approval_waits_continuation_task_id_fkey TO supertag_v2_approval_waits_continuation_run_id_fkey;
ALTER TABLE supertag_v2_approval_waits RENAME CONSTRAINT supertag_v2_approval_waits_task_id_fkey TO supertag_v2_approval_waits_run_id_fkey;
ALTER TABLE supertag_v2_approvals RENAME CONSTRAINT supertag_v2_approvals_task_id_fkey TO supertag_v2_approvals_run_id_fkey;
ALTER TABLE supertag_v2_artifact_acquisitions RENAME CONSTRAINT supertag_v2_artifact_acquisitions_task_id_fkey TO supertag_v2_artifact_acquisitions_run_id_fkey;
ALTER TABLE supertag_v2_artifact_captures RENAME CONSTRAINT supertag_v2_artifact_captures_task_id_fkey TO supertag_v2_artifact_captures_run_id_fkey;
ALTER TABLE supertag_v2_artifact_context_grants RENAME CONSTRAINT supertag_v2_artifact_context_grants_task_id_fkey TO supertag_v2_artifact_context_grants_run_id_fkey;
ALTER TABLE supertag_v2_artifact_review_evidence RENAME CONSTRAINT supertag_v2_artifact_review_evidence_task_id_fkey TO supertag_v2_artifact_review_evidence_run_id_fkey;
ALTER TABLE supertag_v2_attempt_context_resolutions RENAME CONSTRAINT supertag_v2_attempt_context_resolutions_task_id_fkey TO supertag_v2_attempt_context_resolutions_run_id_fkey;
ALTER TABLE supertag_v2_attempt_resolutions RENAME CONSTRAINT supertag_v2_attempt_resolutions_task_id_fkey TO supertag_v2_attempt_resolutions_run_id_fkey;
ALTER TABLE supertag_v2_attempt_usage RENAME CONSTRAINT supertag_v2_attempt_usage_task_id_fkey TO supertag_v2_attempt_usage_run_id_fkey;
ALTER TABLE supertag_v2_checkpoints RENAME CONSTRAINT supertag_v2_checkpoints_task_id_fkey TO supertag_v2_checkpoints_run_id_fkey;
ALTER TABLE supertag_v2_claims RENAME CONSTRAINT supertag_v2_claims_task_id_fkey TO supertag_v2_claims_run_id_fkey;
ALTER TABLE supertag_v2_commit_reviews RENAME CONSTRAINT supertag_v2_commit_reviews_notice_task_id_fkey TO supertag_v2_commit_reviews_notice_run_id_fkey;
ALTER TABLE supertag_v2_commit_reviews RENAME CONSTRAINT supertag_v2_commit_reviews_source_task_id_fkey TO supertag_v2_commit_reviews_source_run_id_fkey;
ALTER TABLE supertag_v2_commit_reviews RENAME CONSTRAINT supertag_v2_commit_reviews_verdict_task_id_fkey TO supertag_v2_commit_reviews_verdict_run_id_fkey;
ALTER TABLE supertag_v2_context_resolutions RENAME CONSTRAINT supertag_v2_context_resolutions_task_id_fkey TO supertag_v2_context_resolutions_run_id_fkey;
ALTER TABLE supertag_v2_github_deliveries RENAME CONSTRAINT supertag_v2_github_deliveries_task_id_fkey TO supertag_v2_github_deliveries_run_id_fkey;
ALTER TABLE supertag_v2_github_sources RENAME CONSTRAINT supertag_v2_github_sources_task_id_fkey TO supertag_v2_github_sources_run_id_fkey;
ALTER TABLE supertag_v2_inbound_events RENAME CONSTRAINT supertag_v2_inbound_events_task_id_fkey TO supertag_v2_inbound_events_run_id_fkey;
ALTER TABLE supertag_v2_landing_check_failures RENAME CONSTRAINT supertag_v2_landing_check_failures_task_id_fkey TO supertag_v2_landing_check_failures_run_id_fkey;
ALTER TABLE supertag_v2_lark_events RENAME CONSTRAINT supertag_v2_lark_events_task_id_fkey TO supertag_v2_lark_events_run_id_fkey;
ALTER TABLE supertag_v2_lark_messages RENAME CONSTRAINT supertag_v2_lark_messages_task_id_fkey TO supertag_v2_lark_messages_run_id_fkey;
ALTER TABLE supertag_v2_linear_deliveries RENAME CONSTRAINT supertag_v2_linear_deliveries_task_id_fkey TO supertag_v2_linear_deliveries_run_id_fkey;
ALTER TABLE supertag_v2_linear_sources RENAME CONSTRAINT supertag_v2_linear_sources_task_id_fkey TO supertag_v2_linear_sources_run_id_fkey;
ALTER TABLE supertag_v2_local_landings RENAME CONSTRAINT supertag_v2_local_landings_task_id_fkey TO supertag_v2_local_landings_run_id_fkey;
ALTER TABLE supertag_v2_mcp_effects RENAME CONSTRAINT supertag_v2_mcp_effects_task_id_fkey TO supertag_v2_mcp_effects_run_id_fkey;
ALTER TABLE supertag_v2_message_asks RENAME CONSTRAINT supertag_v2_message_asks_answer_task_id_fkey TO supertag_v2_message_asks_answer_run_id_fkey;
ALTER TABLE supertag_v2_message_asks RENAME CONSTRAINT supertag_v2_message_asks_task_id_fkey TO supertag_v2_message_asks_run_id_fkey;
ALTER TABLE supertag_v2_messages RENAME CONSTRAINT supertag_v2_messages_source_task_id_fkey TO supertag_v2_messages_source_run_id_fkey;
ALTER TABLE supertag_v2_messages RENAME CONSTRAINT supertag_v2_messages_task_id_fkey TO supertag_v2_messages_run_id_fkey;
ALTER TABLE supertag_v2_microsoft_teams_activities RENAME CONSTRAINT supertag_v2_microsoft_teams_activities_task_id_fkey TO supertag_v2_microsoft_teams_activities_run_id_fkey;
ALTER TABLE supertag_v2_native_usage RENAME CONSTRAINT supertag_v2_native_usage_task_id_fkey TO supertag_v2_native_usage_run_id_fkey;
ALTER TABLE supertag_v2_owed_turns RENAME CONSTRAINT supertag_v2_owed_turns_carrier_task_id_fkey TO supertag_v2_owed_turns_carrier_run_id_fkey;
ALTER TABLE supertag_v2_owed_turns RENAME CONSTRAINT supertag_v2_owed_turns_task_id_fkey TO supertag_v2_owed_turns_run_id_fkey;
ALTER TABLE supertag_v2_proactive_posts RENAME CONSTRAINT supertag_v2_proactive_posts_task_id_fkey TO supertag_v2_proactive_posts_run_id_fkey;
ALTER TABLE supertag_v2_project_asks RENAME CONSTRAINT supertag_v2_project_asks_answer_task_id_fkey TO supertag_v2_project_asks_answer_run_id_fkey;
ALTER TABLE supertag_v2_project_asks RENAME CONSTRAINT supertag_v2_project_asks_task_id_fkey TO supertag_v2_project_asks_run_id_fkey;
ALTER TABLE supertag_v2_project_notices RENAME CONSTRAINT supertag_v2_project_notices_task_id_fkey TO supertag_v2_project_notices_run_id_fkey;
ALTER TABLE supertag_v2_project_operations RENAME CONSTRAINT supertag_v2_project_operations_task_id_fkey TO supertag_v2_project_operations_run_id_fkey;
ALTER TABLE supertag_v2_project_questions RENAME CONSTRAINT supertag_v2_project_questions_answer_task_id_fkey TO supertag_v2_project_questions_answer_run_id_fkey;
ALTER TABLE supertag_v2_project_questions RENAME CONSTRAINT supertag_v2_project_questions_task_id_fkey TO supertag_v2_project_questions_run_id_fkey;
ALTER TABLE supertag_v2_project_runs RENAME CONSTRAINT supertag_v2_project_tasks_kind_check TO supertag_v2_project_runs_kind_check;
ALTER TABLE supertag_v2_project_runs RENAME CONSTRAINT supertag_v2_project_tasks_project_id_fkey TO supertag_v2_project_runs_project_id_fkey;
ALTER TABLE supertag_v2_project_runs RENAME CONSTRAINT supertag_v2_project_tasks_task_id_fkey TO supertag_v2_project_runs_run_id_fkey;
ALTER TABLE supertag_v2_projects RENAME CONSTRAINT supertag_v2_projects_home_task_id_fkey TO supertag_v2_projects_home_run_id_fkey;
ALTER TABLE supertag_v2_projects RENAME CONSTRAINT supertag_v2_projects_notification_task_id_fkey TO supertag_v2_projects_notification_run_id_fkey;
ALTER TABLE supertag_v2_projects RENAME CONSTRAINT supertag_v2_projects_starting_task_id_fkey TO supertag_v2_projects_starting_run_id_fkey;
ALTER TABLE supertag_v2_question_answers RENAME CONSTRAINT supertag_v2_question_answers_answer_task_id_fkey TO supertag_v2_question_answers_answer_run_id_fkey;
ALTER TABLE supertag_v2_replies RENAME CONSTRAINT supertag_v2_replies_task_id_fkey TO supertag_v2_replies_run_id_fkey;
ALTER TABLE supertag_v2_reply_progress RENAME CONSTRAINT supertag_v2_reply_progress_task_id_fkey TO supertag_v2_reply_progress_run_id_fkey;
ALTER TABLE supertag_v2_reply_progress_claims RENAME CONSTRAINT supertag_v2_reply_progress_claims_task_id_fkey TO supertag_v2_reply_progress_claims_run_id_fkey;
ALTER TABLE supertag_v2_resource_entries RENAME CONSTRAINT supertag_v2_resource_entries_task_id_fkey TO supertag_v2_resource_entries_run_id_fkey;
ALTER TABLE supertag_v2_schedule_fires RENAME CONSTRAINT supertag_v2_schedule_fires_task_id_fkey TO supertag_v2_schedule_fires_run_id_fkey;
ALTER TABLE supertag_v2_schedules RENAME CONSTRAINT supertag_v2_schedules_last_task_id_fkey TO supertag_v2_schedules_last_run_id_fkey;
ALTER TABLE supertag_v2_schedules RENAME CONSTRAINT supertag_v2_schedules_origin_task_id_fkey TO supertag_v2_schedules_origin_run_id_fkey;
ALTER TABLE supertag_v2_session_conflict_wakes RENAME CONSTRAINT supertag_v2_session_conflict_wakes_task_id_fkey TO supertag_v2_session_conflict_wakes_run_id_fkey;
ALTER TABLE supertag_v2_session_inputs RENAME CONSTRAINT supertag_v2_session_inputs_admitted_task_id_fkey TO supertag_v2_session_inputs_admitted_run_id_fkey;
ALTER TABLE supertag_v2_session_inputs RENAME CONSTRAINT supertag_v2_session_inputs_offer_task_id_fkey TO supertag_v2_session_inputs_offer_run_id_fkey;
ALTER TABLE supertag_v2_session_inputs RENAME CONSTRAINT supertag_v2_session_inputs_task_id_fkey TO supertag_v2_session_inputs_run_id_fkey;
ALTER TABLE supertag_v2_session_messages RENAME CONSTRAINT supertag_v2_session_messages_task_id_fkey TO supertag_v2_session_messages_run_id_fkey;
ALTER TABLE supertag_v2_slack_events RENAME CONSTRAINT supertag_v2_slack_events_task_id_fkey TO supertag_v2_slack_events_run_id_fkey;
ALTER TABLE supertag_v2_slack_messages RENAME CONSTRAINT supertag_v2_slack_messages_task_id_fkey TO supertag_v2_slack_messages_run_id_fkey;
ALTER TABLE supertag_v2_run_events RENAME CONSTRAINT supertag_v2_task_events_kind_check TO supertag_v2_run_events_kind_check;
ALTER TABLE supertag_v2_run_events RENAME CONSTRAINT supertag_v2_task_events_sequence_check TO supertag_v2_run_events_sequence_check;
ALTER TABLE supertag_v2_run_events RENAME CONSTRAINT supertag_v2_task_events_task_id_fkey TO supertag_v2_run_events_run_id_fkey;
ALTER TABLE supertag_v2_run_file_locations RENAME CONSTRAINT supertag_v2_task_file_locations_task_id_fkey TO supertag_v2_run_file_locations_run_id_fkey;
ALTER TABLE supertag_v2_run_trace_objects RENAME CONSTRAINT supertag_v2_task_trace_objects_byte_length_check TO supertag_v2_run_trace_objects_byte_length_check;
ALTER TABLE supertag_v2_run_traces RENAME CONSTRAINT supertag_v2_task_traces_backend_check TO supertag_v2_run_traces_backend_check;
ALTER TABLE supertag_v2_runs RENAME CONSTRAINT supertag_v2_tasks_cleanup_observed_check TO supertag_v2_runs_cleanup_observed_check;
ALTER TABLE supertag_v2_runs RENAME CONSTRAINT supertag_v2_tasks_cleanup_pending_check TO supertag_v2_runs_cleanup_pending_check;
ALTER TABLE supertag_v2_runs RENAME CONSTRAINT supertag_v2_tasks_event_sequence_base_check TO supertag_v2_runs_event_sequence_base_check;
ALTER TABLE supertag_v2_runs RENAME CONSTRAINT supertag_v2_tasks_halt_requeue_check TO supertag_v2_runs_halt_requeue_check;
ALTER TABLE supertag_v2_runs RENAME CONSTRAINT supertag_v2_tasks_harness_kind_check TO supertag_v2_runs_harness_kind_check;
ALTER TABLE supertag_v2_runs RENAME CONSTRAINT supertag_v2_tasks_host_generation_check TO supertag_v2_runs_host_generation_check;
ALTER TABLE supertag_v2_runs RENAME CONSTRAINT supertag_v2_tasks_next_sequence_check TO supertag_v2_runs_next_sequence_check;
ALTER TABLE supertag_v2_runs RENAME CONSTRAINT supertag_v2_tasks_quiet_check TO supertag_v2_runs_quiet_check;
ALTER TABLE supertag_v2_runs RENAME CONSTRAINT supertag_v2_tasks_tag_id_fkey TO supertag_v2_runs_tag_id_fkey;
ALTER TABLE supertag_v2_runs RENAME CONSTRAINT supertag_v2_tasks_tag_revision_check TO supertag_v2_runs_tag_revision_check;
ALTER TABLE supertag_v2_trigger_deliveries RENAME CONSTRAINT supertag_v2_trigger_deliveries_task_id_fkey TO supertag_v2_trigger_deliveries_run_id_fkey;
ALTER TABLE supertag_v2_work_session_continuations RENAME CONSTRAINT supertag_v2_work_session_continuations_child_task_id_fkey TO supertag_v2_work_session_continuations_child_run_id_fkey;
ALTER TABLE supertag_v2_work_session_continuations RENAME CONSTRAINT supertag_v2_work_session_continuations_starter_task_id_fkey TO supertag_v2_work_session_continuations_starter_run_id_fkey;
ALTER TABLE supertag_v2_work_session_questions RENAME CONSTRAINT supertag_v2_work_session_questions_answer_task_id_fkey TO supertag_v2_work_session_questions_answer_run_id_fkey;
ALTER TABLE supertag_v2_work_session_questions RENAME CONSTRAINT supertag_v2_work_session_questions_task_id_fkey TO supertag_v2_work_session_questions_run_id_fkey;
ALTER TABLE supertag_v2_work_session_reports RENAME CONSTRAINT supertag_v2_work_session_reports_child_task_id_fkey TO supertag_v2_work_session_reports_child_run_id_fkey;
ALTER TABLE supertag_v2_work_session_reports RENAME CONSTRAINT supertag_v2_work_session_reports_report_task_id_fkey TO supertag_v2_work_session_reports_report_run_id_fkey;
ALTER TABLE supertag_v2_work_session_starts RENAME CONSTRAINT supertag_v2_work_session_starts_child_task_id_fkey TO supertag_v2_work_session_starts_child_run_id_fkey;
ALTER TABLE supertag_v2_work_session_starts RENAME CONSTRAINT supertag_v2_work_session_starts_starter_task_id_fkey TO supertag_v2_work_session_starts_starter_run_id_fkey;
ALTER TABLE supertag_v2_work_session_runs RENAME CONSTRAINT supertag_v2_work_session_tasks_kind_check TO supertag_v2_work_session_runs_kind_check;
ALTER TABLE supertag_v2_work_session_runs RENAME CONSTRAINT supertag_v2_work_session_tasks_starter_task_id_fkey TO supertag_v2_work_session_runs_starter_run_id_fkey;
ALTER TABLE supertag_v2_work_session_runs RENAME CONSTRAINT supertag_v2_work_session_tasks_task_id_fkey TO supertag_v2_work_session_runs_run_id_fkey;
ALTER TABLE supertag_v2_work_session_runs RENAME CONSTRAINT supertag_v2_work_session_tasks_work_session_id_fkey TO supertag_v2_work_session_runs_work_session_id_fkey;
ALTER TABLE supertag_v2_work_sessions RENAME CONSTRAINT supertag_v2_work_sessions_latest_task_id_fkey TO supertag_v2_work_sessions_latest_run_id_fkey;
ALTER TABLE supertag_v2_work_sessions RENAME CONSTRAINT supertag_v2_work_sessions_starter_task_id_fkey TO supertag_v2_work_sessions_starter_run_id_fkey;
ALTER TABLE supertag_v2_workspace_deliveries RENAME CONSTRAINT supertag_v2_workspace_deliveries_task_id_fkey TO supertag_v2_workspace_deliveries_run_id_fkey;
ALTER TABLE supertag_v2_workspace_landings RENAME CONSTRAINT supertag_v2_workspace_landings_task_id_fkey TO supertag_v2_workspace_landings_run_id_fkey;

ALTER TRIGGER supertag_v2_watch_project_task_linked ON supertag_v2_project_runs RENAME TO supertag_v2_watch_project_run_linked;
ALTER TRIGGER supertag_v2_watch_task_changed ON supertag_v2_runs RENAME TO supertag_v2_watch_run_changed;
ALTER TRIGGER supertag_v2_watch_task_created ON supertag_v2_runs RENAME TO supertag_v2_watch_run_created;
ALTER TRIGGER supertag_v2_watch_work_session_task_linked ON supertag_v2_work_session_runs RENAME TO supertag_v2_watch_work_session_run_linked;
ALTER FUNCTION supertag_v2_watch_project_task_linked() RENAME TO supertag_v2_watch_project_run_linked;
ALTER FUNCTION supertag_v2_watch_task_changed() RENAME TO supertag_v2_watch_run_changed;
ALTER FUNCTION supertag_v2_watch_task_created() RENAME TO supertag_v2_watch_run_created;
ALTER FUNCTION supertag_v2_watch_work_session_task_linked() RENAME TO supertag_v2_watch_work_session_run_linked;

-- Trigger functions name tables and columns in their bodies, which a rename does not rewrite.
CREATE OR REPLACE FUNCTION supertag_v2_watch_conversation_turn() RETURNS trigger LANGUAGE plpgsql AS $$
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
    RETURN NULL;
END;$$;
CREATE OR REPLACE FUNCTION supertag_v2_watch_person_admission() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 1, run_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_runs WHERE run_id = NEW.run_id;
    RETURN NULL;
END;$$;
CREATE OR REPLACE FUNCTION supertag_v2_watch_project_run_linked() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 2, run_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_runs WHERE run_id = NEW.run_id;
    RETURN NULL;
END;$$;
CREATE OR REPLACE FUNCTION supertag_v2_watch_session_input_offer() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 3, 2, run_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_runs WHERE run_id = NEW.admitted_run_id AND owner <> '';
    RETURN NULL;
END;$$;
CREATE OR REPLACE FUNCTION supertag_v2_watch_run_changed() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 2, run_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_runs WHERE run_id = NEW.run_id;
    RETURN NULL;
END;$$;
CREATE OR REPLACE FUNCTION supertag_v2_watch_run_created() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 1, run_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_runs WHERE run_id = NEW.run_id;
    RETURN NULL;
END;$$;
CREATE OR REPLACE FUNCTION supertag_v2_watch_work_session_run_linked() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO supertag_v2_watch_append
        SELECT 2, 1, run_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_runs
        WHERE run_id = NEW.run_id AND (NEW.kind = 1 OR owner <> '');
    INSERT INTO supertag_v2_watch_append
        SELECT 3, 1, run_id, tag_id, session_id, project_id, '', conversation, owner
        FROM supertag_v2_watch_runs
        WHERE run_id = NEW.run_id AND NEW.kind = 2 AND owner <> '';
    RETURN NULL;
END;$$;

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
