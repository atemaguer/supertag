-- A Tag's Sponsor: the User accountable for a Tag that is not personal. A personal Tag's owner
-- is its Sponsor, so only a Tag with no owner names one here. The Sponsor decides the Tag's
-- approval requests and receives its questions, as an owner does for a personal Tag.
ALTER TABLE supertag_v2_tags ADD COLUMN sponsor_user TEXT REFERENCES supertag_v2_users(name);
CREATE INDEX supertag_v2_tags_sponsor ON supertag_v2_tags(sponsor_user) WHERE sponsor_user IS NOT NULL;

UPDATE supertag_v2_schema SET version=135 WHERE version=134;
