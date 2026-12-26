-- Null means ordinary compute. A replacement host cannot inherit a desktop session.
ALTER TABLE supertag_v2_work_sessions ADD COLUMN environment TEXT;
ALTER TABLE supertag_v2_work_sessions ADD COLUMN environment_host TEXT;
CREATE INDEX supertag_v2_environment_sessions ON supertag_v2_work_sessions(environment_host,closed_at_ms);
UPDATE supertag_v2_schema SET version=171 WHERE version=170;
