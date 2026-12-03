-- An empty landing claim no longer records a receipt: replaying one claims again, which is
-- safe because its caller holds no lease. Hosts poll for landings, so the receipts of empty
-- claims grew without bound (3.9 million rows on one deployment). Drop them.
DELETE FROM supertag_v2_workspace_landing_operations WHERE length(response) = 0;

UPDATE supertag_v2_schema SET version=138 WHERE version=137;
