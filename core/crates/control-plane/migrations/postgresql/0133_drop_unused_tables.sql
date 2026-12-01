-- Attempt usage moved to supertag_v2_attempt_usage in 0032; nothing has read these since.
DROP TABLE supertag_v2_objective_usage_events;
DROP TABLE supertag_v2_objective_usage;
-- The default notice Task went with SUPERTAG_OPERATOR_NOTIFICATION_TASK_ID.
DROP TABLE supertag_v2_notification_defaults;
UPDATE supertag_v2_schema SET version=133 WHERE version=132;
