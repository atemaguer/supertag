-- Teams become the organization's unit. A Team may sit under one other Team, in a tree at most
-- three levels deep, and may name a lead: a User, or one of its member Tags. Users may be
-- members beside Tags. A Tag in several Teams marks one membership as its home.
ALTER TABLE supertag_v2_teams ADD COLUMN parent_team_id TEXT REFERENCES supertag_v2_teams(team_id);
ALTER TABLE supertag_v2_teams ADD COLUMN lead_user TEXT REFERENCES supertag_v2_users(name);
ALTER TABLE supertag_v2_teams ADD COLUMN lead_tag_id TEXT REFERENCES supertag_v2_tags(tag_id);
CREATE INDEX supertag_v2_teams_parent ON supertag_v2_teams(parent_team_id) WHERE parent_team_id IS NOT NULL;
CREATE INDEX supertag_v2_teams_lead_user ON supertag_v2_teams(lead_user) WHERE lead_user IS NOT NULL;

CREATE TABLE supertag_v2_team_users (
    team_id TEXT NOT NULL REFERENCES supertag_v2_teams(team_id) ON DELETE CASCADE,
    user_name TEXT NOT NULL REFERENCES supertag_v2_users(name),
    PRIMARY KEY (team_id, user_name)
);
CREATE INDEX supertag_v2_team_users_user ON supertag_v2_team_users(user_name, team_id);

ALTER TABLE supertag_v2_team_members ADD COLUMN home INTEGER NOT NULL DEFAULT 0 CHECK (home IN (0, 1));
CREATE UNIQUE INDEX supertag_v2_team_members_home ON supertag_v2_team_members(tag_id) WHERE home = 1;

UPDATE supertag_v2_schema SET version=138 WHERE version=137;
