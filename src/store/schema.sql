CREATE TABLE meta (
  id            INTEGER PRIMARY KEY CHECK (id = 1),
  viewer_login  TEXT NOT NULL
) STRICT;

CREATE TABLE repo (
  id             TEXT PRIMARY KEY,
  name           TEXT NOT NULL,
  owner          TEXT NOT NULL,
  visibility     TEXT NOT NULL,
  is_fork        INTEGER NOT NULL,
  pushed_at      INTEGER,
  open_prs       INTEGER,                    -- NULL: never fetched by the repos tier
  open_issues    INTEGER,
  ci_state       TEXT,
  fetched_at     INTEGER NOT NULL,
  prs_fetched_at INTEGER                     -- last full open-PR list
) STRICT;

CREATE TABLE pr (
  id               TEXT PRIMARY KEY,
  repo_id          TEXT NOT NULL REFERENCES repo(id) ON DELETE CASCADE,
  number           INTEGER NOT NULL,
  title            TEXT NOT NULL,
  url              TEXT NOT NULL,
  author           TEXT,                     -- NULL: deleted account
  is_draft         INTEGER NOT NULL,
  additions        INTEGER NOT NULL,
  deletions        INTEGER NOT NULL,
  review_decision  TEXT,
  ci_state         TEXT,
  head_oid         TEXT NOT NULL,
  my_review_oid    TEXT,
  my_review_state  TEXT,
  created_at       INTEGER NOT NULL,
  updated_at       INTEGER NOT NULL,
  fetched_at       INTEGER NOT NULL
) STRICT;
CREATE INDEX pr_by_repo ON pr(repo_id);

CREATE TABLE pr_reason (
  pr_id   TEXT NOT NULL REFERENCES pr(id) ON DELETE CASCADE,
  reason  TEXT NOT NULL CHECK (reason IN ('direct','team','rereview','mine')),
  teams   TEXT,                              -- JSON array of team slugs; 'team' only
  PRIMARY KEY (pr_id, reason)
) STRICT, WITHOUT ROWID;

CREATE TABLE pr_detail (
  pr_id       TEXT PRIMARY KEY REFERENCES pr(id) ON DELETE CASCADE,
  json        TEXT NOT NULL,                 -- the PullRequest node from pr_detail.graphql
  fetched_at  INTEGER NOT NULL
) STRICT;

CREATE TABLE sync_state (
  tier             TEXT PRIMARY KEY,
  last_success_at  INTEGER,
  next_due_at      INTEGER NOT NULL,
  failures         INTEGER NOT NULL DEFAULT 0,
  last_error       TEXT
) STRICT;
INSERT INTO sync_state (tier, next_due_at) VALUES ('queue', 0), ('repos', 0), ('orgs', 0);

CREATE TABLE rate_limit (
  id             INTEGER PRIMARY KEY CHECK (id = 1),
  remaining      INTEGER,
  reset_at       INTEGER,
  blocked_until  INTEGER,                    -- from retry-after or backoff
  backoffs       INTEGER NOT NULL DEFAULT 0  -- rate limits in a row, for doubling
) STRICT;
INSERT INTO rate_limit (id) VALUES (1);

CREATE TABLE org_access (
  org         TEXT PRIMARY KEY,
  status      TEXT NOT NULL CHECK (status IN ('ok','sso','denied','unknown')),
  checked_at  INTEGER NOT NULL
) STRICT;
