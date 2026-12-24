-- Old aliases cannot safely identify a host. Require explicit re-routing.
ALTER TABLE supertag_v2_session_credential_profiles RENAME TO supertag_v2_session_targets;
ALTER TABLE supertag_v2_session_targets RENAME COLUMN profile TO target_host;
ALTER TABLE supertag_v2_session_routes RENAME COLUMN profile TO target_host;
ALTER TABLE supertag_v2_runs RENAME COLUMN credential_profile TO target_host;
UPDATE supertag_v2_session_targets SET target_host=':unassigned:';
UPDATE supertag_v2_session_routes SET target_host=':unassigned:' WHERE target_host IS NOT NULL;
UPDATE supertag_v2_runs SET target_host=':unassigned:' WHERE target_host <> '';
UPDATE supertag_v2_schema SET version=181 WHERE version=180;
