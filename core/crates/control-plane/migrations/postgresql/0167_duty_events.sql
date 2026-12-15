ALTER TABLE supertag_v2_schedules ADD COLUMN role_id TEXT;
ALTER TABLE supertag_v2_schedules ADD COLUMN responsibility_id TEXT;
ALTER TABLE supertag_v2_triggers ADD COLUMN role_id TEXT;
ALTER TABLE supertag_v2_triggers ADD COLUMN responsibility_id TEXT;
ALTER TABLE supertag_v2_trigger_deliveries ADD COLUMN role_id TEXT;
ALTER TABLE supertag_v2_trigger_deliveries ADD COLUMN responsibility_id TEXT;

-- The intended recipient is the duty, even when a different Tag takes over.
CREATE INDEX supertag_v2_delivery_duty ON supertag_v2_trigger_deliveries
    (role_id, responsibility_id, dedupe_id, received_at_ms);
-- Deleting a Trigger removes its deliveries, but other Triggers for the same
-- duty still need to recognize its accepted event IDs for seven days.
CREATE TABLE supertag_v2_deleted_trigger_receipts (
    role_id TEXT NOT NULL,
    responsibility_id TEXT NOT NULL,
    dedupe_id TEXT NOT NULL,
    received_at_ms BIGINT NOT NULL
);
CREATE INDEX supertag_v2_deleted_trigger_expiry ON supertag_v2_deleted_trigger_receipts (received_at_ms);
CREATE INDEX supertag_v2_deleted_trigger_duty ON supertag_v2_deleted_trigger_receipts (role_id, responsibility_id, dedupe_id);
UPDATE supertag_v2_schema SET version=167 WHERE version=166;
