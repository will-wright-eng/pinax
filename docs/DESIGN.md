# pinax: design document

**Status:** v1 implemented · **Date:** 2026-12-28 · **Platform:** macOS · **Language:** Rust

## 1. Summary

pinax is a terminal app that shows the current state of every GitHub repo you can access, across your personal account and your organizations, with the repos that need your review at the top.

A short-lived sync command, run by launchd, fetches state from GitHub into a local SQLite database. The TUI reads only from that database, so it opens instantly and never waits on the network to draw.

### Goals

- Show your active, non-archived repos in one list, ranked by whether they need you.
- Show which open PRs need your review, and why.
- Drill down from repo to PR list to PR detail.
- Narrow the board with a sensible default filter and a name search.
- Authenticate through the existing `gh` login, with no personal access token.
- Use only a small share of the GitHub API budget.

### Non-goals for v1

- A notification inbox, or desktop notifications.
- History, trends or an audit trail.
- Writing to GitHub: approving, commenting or merging. Pressing `b` opens the browser instead.
- Muting repos.
- Filter keys (org, visibility, archived, forks, activity) and saved filters.
- Manual refresh. Data refreshes on a schedule, on launch and on drill-in.
- Tuning for accounts with thousands of repos.
- GitHub Enterprise Server, multiple simultaneous accounts, Linux or Windows.

## 2. Decisions

| # | Decision | Main reason | Rejected |
|---|---|---|---|
| D1 | Rust | Dense styled table, strict state types, one explicit SQLite connection | Go |
| D2 | Repo board as the home screen | Matches the goal: the state of repos, not a feed | PR queue as home; three-pane browser |
| D3 | One-shot sync run by launchd | No process lifecycle or IPC to manage | Resident daemon; sync only while the TUI is open |
| D4 | SQLite in WAL mode | The TUI can read while a sync writes | Rollback journal; JSON files |
| D5 | Store current state only | Recency matters, history doesn't | Event log |
| D6 | The database is a disposable cache | Everything in it can be fetched again | Versioned migrations |
| D7 | GraphQL for all v1 queries | One call returns many repos or PRs with nested data | REST, which needs many more calls |
| D8 | Blocking I/O, no async runtime | Requests are serial and the process is short | `tokio` with `octocrab` |

## 3. Architecture

```
 launchd, every 120s ──▶ pinax sync ──▶ gh auth token
                              │    ▲
                              │    └────── GitHub GraphQL API
                              ▼
                        cache.db (SQLite, WAL)
                              │
                              ▼
 you ──▶ pinax (TUI) ── reads only
              └── spawns `pinax sync ...` when data is overdue and for drill-in
```

Two rules keep this simple:

1. **Only `sync` uses the network or writes to the database.**
2. **The TUI opens the database read-only.** When it needs newer data, it starts a `sync` subprocess and shows cached data in the meantime.

If there is no database yet, the TUI starts `pinax sync`, shows a "first sync" screen, and opens the database once it exists and its schema is ready. Sync errors appear on that screen.

The TUI watches every sync it starts. If one exits with a nonzero code, the footer shows the last line of its stderr next to the data's age.

### Commands

| Command | Purpose |
|---|---|
| `pinax` | Open the TUI |
| `pinax sync` | Refresh whatever is due, then exit |
| `pinax sync --repo ID` | Refresh one repo's open PRs |
| `pinax sync --pr ID` | Refresh one PR's detail |
| `pinax list [--queue] [--json]` | Print the board or queue without the TUI |
| `pinax doctor` | Check `gh`, scopes, org access, launchd and data age |
| `pinax agent install\|uninstall\|status` | Manage the launchd job |

`list` shows the same rows as the TUI, with the default filter and order, and never starts a sync. `--json` prints an array of objects with the board or queue columns under their section 6.5 names, plus `fetched_at`.

## 4. User interface

### 4.1 Repo board (home)

```
 Board │ Queue 4  non-archived  no forks  active 90d     synced 40s ago
 REPO               REVIEW  MINE  OPEN  CI  PUSHED
▸acme/api                3     1    12  ✗   2h
 acme/web                1     0     7  ✓   5h
 you/dotfiles            0     0     1  ✓   3d

 ⚠ beta: SSO authorization needed
 Enter open  / search  Tab queue  b browser  ? help  q quit
```

- **REVIEW** counts PRs that need your review. **MINE** counts your own open PRs. **OPEN** counts all open PRs.
- **CI** is the status of the default branch.
- Repos sort by REVIEW, then by most recent push.
- The number after **Queue** counts the PRs in the review queue that aren't your own.

**Default filter:** non-archived, public and private, no forks, and pushed in the last 90 days. A repo with a PR waiting on you, or with your own open PR, shows regardless of forks and age. `/` narrows the list further by matching `owner/name`, so typing an org name shows only that org.

### 4.2 Drill-down

| Level | Shows |
|---|---|
| 1. Board | Repos |
| 2. Repo | All open PRs in the repo, with those needing you first |
| 3. PR | Description, reviews, unresolved threads, checks and changed files |

Each level draws cached data at once, shows its age, and starts a targeted sync if the data is more than 60 seconds old.

PR detail is one request with no paging:

| Section | Limit |
|---|---|
| Description | Full text |
| Reviews | Latest per reviewer, up to 50 |
| Threads | Last 50 fetched, only unresolved ones shown, first 10 comments each |
| Checks | First 100, failures at the top |
| Files | First 100, with path and added and deleted line counts, but no diff |

When a section is cut off, it says so, for example "50 of 120, press `b` for the rest".

Descriptions and comments drop HTML tags and comments. `<details>` blocks start collapsed, as on GitHub, and `Enter` shows them. A merged or closed PR says so at the top. On the PR list, `/` matches the number, title and author.

### 4.3 Review queue

`Tab` switches from the board to a list of PRs across all repos, grouped by reason. It uses the same data and the same `/` search.

| Group | Meaning |
|---|---|
| DIRECT | You were asked by name |
| VIA TEAM | A team you belong to was asked. The row names every team asked on the PR |
| RE-REVIEW | You reviewed it, and the head commit has changed since |
| MINE | You opened it |

A PR can have several reasons. The queue shows it once, under the first that applies in the order above.

In a narrow window, the queue first drops repo owners. Both PR lists then drop the REVIEW, LINES and AUTHOR columns in that order, so titles keep at least 36 characters.

### 4.4 Keys

| Key | Action | Key | Action |
|---|---|---|---|
| `j` `k` or arrows | Move | `/` | Search by name |
| `Enter` | Drill in | `b` | Open in browser |
| `Esc` | Go back | `?` | Help |
| `Tab` | Board or queue | `q` | Quit |
| `PgUp` `PgDn` | Scroll a PR by a page | | |

The bottom line hints at the keys that work on the current screen. While you type a search, it shows only the search keys. In a narrow window, hints disappear from the right, but `? help` always stays. `?` lists every key, with those that work on the current screen first. Both come from one table in `keys.rs`.

An empty list says why: nothing matched the search, there's nothing to show, or the data is still loading.

### 4.5 Live updates

The TUI checks SQLite's `PRAGMA data_version` once a second on a long-lived connection. The value changes when another process commits, and the TUI then reloads the current view. The selection follows the item's ID, not its row number, so a refresh never moves the cursor to a different item. While a sync it started is running, the TUI checks five times a second.

## 5. Sync

### 5.1 Tiers

launchd wakes `sync` every 120 seconds. Each tier runs only if it's due.

| Tier | Fetches | Interval | Est. points per run |
|---|---|---|---|
| `queue` | The four PR searches | 2 min | 2 |
| `repos` | Non-archived repos, 50 per page | 10 min | 1 per page |
| `orgs` | Your org list and access status | 6 h | 1 |
| Targeted | One repo's PRs, or one PR's detail | On drill-in | 1 |

A tier counts as due up to 10 seconds early. Otherwise, small timer drift would make a 120-second tier skip every other run.

These intervals are fixed in v1, except that `orgs` also runs whenever a sync may have missed rows, and with every queue sync while an org is blocked. That way, access warnings appear and clear quickly.

The `repos` tier covers repos you own, repos in your orgs and repos where you're a collaborator. Its query must set both `affiliations` and `ownerAffiliations` to `OWNER`, `COLLABORATOR` and `ORGANIZATION_MEMBER`. Without `ownerAffiliations`, GitHub leaves out org repos.

### 5.2 Review queue searches

Every search starts with `is:pr is:open archived:false`.

| Search | Added terms |
|---|---|
| `direct` | `draft:false user-review-requested:@me` |
| `requested` | `draft:false review-requested:@me` |
| `reviewed` | `draft:false reviewed-by:@me -author:@me` |
| `mine` | `author:@me` |

Reasons are derived as follows:

- **direct:** in `direct`.
- **team:** in `requested` but not in `direct`.
- **rereview:** in `reviewed`, not in `requested`, and the commit of your latest review differs from the PR's head commit.
- **mine:** in `mine`.

The `reviewed` search is necessary because GitHub drops a PR from `review-requested` once you submit a review ([search docs][search]). Without it, commits pushed after your review would go unnoticed. A rebase or a merge from the base branch also changes the head commit, so RE-REVIEW will have some false positives. It includes PRs you've already approved, so commits pushed after an approval aren't missed.

### 5.3 Run sequence

1. Take an exclusive file lock. If another scheduled sync holds it, exit successfully.
2. Read `sync_state` and `rate_limit`, and list the tiers that are due and allowed.
3. Get a token from `gh`.
4. For each due tier, fetch **every page into memory**.
5. Write the tier in **one transaction**: upsert rows, remove missing ones, and update `sync_state`.
6. Exit. A 90-second deadline covers the whole run, because launchd won't start a second copy while one is still running.

The deadline never kills `gh`. A token refresh replaces the stored login, and interrupting it can log you out ([manual][token]). `gh` runs in its own process group, so it also survives Ctrl-C and launchd's cleanup. At the deadline, `sync` just stops waiting for it.

Targeted syncs skip the lock but still check `rate_limit`, so drilling in never waits for a scheduled sync. The stale-write guard in section 6.3 makes the overlap safe.

### 5.4 Rate limits

GitHub allows 5,000 GraphQL points per hour per user, and stops any request that runs longer than 10 seconds ([limits][limits]). With 300 repos, the estimated use is:

| Work | Points per hour |
|---|---|
| Queue: 30 runs × 2 | 60 |
| Repos: 6 runs × 6 pages × 1 | 36 |
| Drill-ins, assuming 50 | 50 |
| **Total** | **~150, or 3%** |

The points per query were measured on one account. Every query also requests `rateLimit { cost remaining resetAt }`, and `sync` logs the real cost.

The budget is shared with `gh` and anything else using the same login, so `sync` backs off early:

| Points remaining | Behavior |
|---|---|
| 1,000 or more | Normal |
| 250–999 | Queue tier and drill-ins only |
| Under 250 | Nothing until `resetAt` |

The single-row `rate_limit` table carries this state between runs. Every sync, including targeted ones, reads it before calling GitHub and updates it from the headers of each response. Once `reset_at` has passed, the stored `remaining` is ignored.

### 5.5 Failures

| Failure | Response |
|---|---|
| Offline or DNS error | Keep the data, retry on the next tick |
| 401 | Get a new token once, then record an auth error |
| 403 or 429 with `retry-after` | Set `blocked_until` from the header |
| Rate limited without the header, which can arrive as a 200 | Set `blocked_until` at least 1 minute ahead, doubling up to 1 hour |
| 502 or 504 | Halve the page size and retry once |
| 200 with an `errors` array | Treat as incomplete: upsert what arrived. If the error names an org, keep that org's rows and clean up the rest. Otherwise, delete nothing |
| An error inside a row that did arrive | Log it. No rows are missing, so clean up as usual |

Offline and token errors end the run, because the other tiers would fail the same way.

Backoff has to be stored in the database, because a one-shot process remembers nothing between runs. Rate-limit backoff goes in `rate_limit`, which applies to every sync, and other tier failures go in `sync_state`.

The rows about errors in a 200 matter because GitHub can return partial results when a query uses too many resources ([changelog][resource]).

## 6. Data

### 6.1 What WAL does here

Write-ahead logging and "recent data only" are separate decisions:

- **WAL is a concurrency choice.** Readers keep a stable snapshot while a writer commits. The log is folded back into the main file regularly and isn't a history.
- **Recency over history is a schema choice.** Each repo or PR has one row, which each sync overwrites.

### 6.2 ACID choices

| Property | Choice | What we accept |
|---|---|---|
| Atomicity | One transaction per tier, written only after the fetch finishes | A failed sync leaves older but complete data |
| Consistency | Foreign keys on, `STRICT` tables, and no deletions of rows an incomplete fetch may have missed | Closed PRs can linger until the next complete sync |
| Isolation | Short read transactions in the TUI, snapshot reads through WAL | Board and detail can differ in age, so each shows its own |
| Durability | `synchronous=NORMAL` | A power cut can lose the last commits, which the next sync restores |

Across the network, the app is only **eventually consistent** with GitHub. The TUI always shows data age and never implies the view is live.

The TUI must not hold a read transaction open between redraws. A long-lived reader stops SQLite from resetting the log, which would then keep growing.

### 6.3 Stale-write guard

A targeted sync and a scheduled sync can overlap, so an older response could arrive last. `fetched_at` therefore records when the request was **sent**, and every upsert is conditional:

```sql
ON CONFLICT(id) DO UPDATE SET ...
WHERE excluded.fetched_at >= pr.fetched_at
```

GitHub's `updatedAt` isn't used for this, because CI status can change without changing it.

### 6.4 Removing rows

| After a complete... | Remove |
|---|---|
| `queue` sync | All `pr_reason` rows, then insert the new set |
| `repos` sync | Repos not in the result, unless a PR with a reason refers to them |
| `--repo` sync | That repo's PRs not in the result and older than the request |

If an error is tied to one org, the same removals run but skip that org's rows, including the `pr_reason` rows of its PRs. If an error can't be tied to an org, nothing is removed.

PRs with no reason that haven't been fetched for 24 hours are also removed.

The exception for repos matters because you can be asked to review in a repo that isn't in your own repo list. In that case, the queue sync adds the repo row, with `open_prs` left empty, and keeps it up to date. Once the `repos` tier has fetched a row, that tier owns all updates to it, because the queue query doesn't return PR counts, issue counts or CI state.

### 6.5 Schema

```sql
CREATE TABLE meta (
  id            INTEGER PRIMARY KEY CHECK (id = 1),
  viewer_login  TEXT NOT NULL
) STRICT;

CREATE TABLE repo (
  id             TEXT PRIMARY KEY,           -- GitHub node ID
  name           TEXT NOT NULL,              -- owner/name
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
  tier             TEXT PRIMARY KEY,         -- queue, repos, orgs
  last_success_at  INTEGER,
  next_due_at      INTEGER NOT NULL,
  failures         INTEGER NOT NULL DEFAULT 0,
  last_error       TEXT
) STRICT;

CREATE TABLE rate_limit (
  id             INTEGER PRIMARY KEY CHECK (id = 1),
  remaining      INTEGER,
  reset_at       INTEGER,
  blocked_until  INTEGER,                    -- from retry-after or backoff
  backoffs       INTEGER NOT NULL DEFAULT 0  -- rate limits in a row, for doubling
) STRICT;

CREATE TABLE org_access (
  org         TEXT PRIMARY KEY,
  status      TEXT NOT NULL CHECK (status IN ('ok','sso','denied','unknown')),
  checked_at  INTEGER NOT NULL
) STRICT;
```

Times are Unix seconds. PR detail is stored as JSON because it's always read whole and never filtered.

Pragmas: `journal_mode=WAL`, `synchronous=NORMAL`, `foreign_keys=ON`, `busy_timeout=5000`. Writers use `BEGIN IMMEDIATE`.

**Schema changes:** `PRAGMA user_version` holds the schema version. On a mismatch, `sync` drops and recreates all tables in one transaction and marks every tier due. It doesn't delete the file, because a TUI may have it open. A TUI that sees an unfamiliar version asks to be restarted. The same reset runs if `viewer_login` changes.

### 6.6 Board query

```sql
SELECT r.name,
       COUNT(DISTINCT CASE WHEN x.reason <> 'mine' THEN p.id END) AS review,
       COUNT(DISTINCT CASE WHEN x.reason =  'mine' THEN p.id END) AS mine,
       r.open_prs, r.ci_state, r.pushed_at
FROM repo r
LEFT JOIN pr p        ON p.repo_id = r.id
LEFT JOIN pr_reason x ON x.pr_id = p.id
GROUP BY r.id
HAVING review > 0 OR mine > 0 OR (r.is_fork = 0 AND r.pushed_at >= :cutoff)
ORDER BY review DESC, r.pushed_at DESC;
```

This is the default filter. The TUI applies `/` search to the result in memory.

### 6.7 Files

| Path | Contents | Safe to delete |
|---|---|---|
| `~/.config/pinax/cache.db` | GitHub state | Yes, with the TUI closed |
| `~/.config/pinax/config.toml` | Settings you edit | No |
| `~/.config/pinax/sync.log` | Sync log, capped at 1 MB | Yes |
| `~/.config/pinax/sync.lock` | Keeps scheduled syncs from overlapping | Yes |

Only the binary and the launchd job in section 8 live elsewhere.

```toml
# config.toml
active_days = 90
expected_orgs = ["acme", "beta"]   # doctor warns if one is missing
```

## 7. Authentication and org access

`sync` runs `gh auth token --hostname github.com` on every run and keeps the result in memory only. It never writes the token to disk or logs. Asking each time also lets `gh` handle any token refresh ([manual][token]).

- **Environment:** `sync` removes `GH_TOKEN` and `GITHUB_TOKEN` when calling `gh`. Otherwise a sync started from your shell could use a different identity from one started by launchd.
- **Path:** `agent install` records the full path to `gh`, because launchd's default `PATH` doesn't include Homebrew.

### Orgs that don't show up

This is the main correctness risk. An org can restrict OAuth apps ([docs][oauth]) or require SSO authorization ([docs][sso]). An empty queue could then mean "no access" rather than "nothing to review".

- Each org has a status in `org_access`, and the board footer shows any that isn't `ok`.
- `expected_orgs` catches orgs that GitHub leaves out altogether.
- `doctor` prints the likely fix for each org.
- If an error names an org, only that org's rows are protected from deletion. If it can't be tied to one org, that tier deletes nothing.

GitHub reports each case differently. This comes from public bug reports, some about projects rather than repos, because the test account has no blocked org:

| Case | What GraphQL returns | Status |
|---|---|---|
| OAuth apps restricted | The org is listed and its counts look normal, but each private item is an error that names the org ([1][restricted1], [2][restricted2]) | `denied` |
| SSO needed | Errors with `saml_failure` that never name the org. They replace hidden search results ([3][sso1]), and null the whole org once a list such as its repos is requested ([4][sso2]) | `sso` |
| Anything else, such as an IP allow list | Another error | `unknown` |

The `Orgs` query therefore asks for one private repo per org, to trigger the error, and fetches the org names separately, so they survive it. Other tiers tie their unnamed SSO errors to the orgs marked `sso`. If none is marked yet, they delete nothing.

## 8. launchd job

`agent install` writes `~/Library/LaunchAgents/dev.pinax.sync.plist`:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN"
  "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>             <string>dev.pinax.sync</string>
  <key>ProgramArguments</key>
  <array>
    <string>/Users/you/.cargo/bin/pinax</string>
    <string>sync</string>
    <string>--gh-path</string>
    <string>/opt/homebrew/bin/gh</string>
  </array>
  <key>StartInterval</key>     <integer>120</integer>
  <key>RunAtLoad</key>         <true/>
  <key>ProcessType</key>       <string>Background</string>
</dict>
</plist>
```

The paths are the `pinax` that ran `install` and the first `gh` on your `PATH`. Running `install` again replaces the job, for example after moving either one. `agent status` and `doctor` report a recorded path that no longer exists, and `doctor` also flags data older than three intervals.

It's a LaunchAgent, not a LaunchDaemon, because it must run in your login session to reach the `gh` keychain entry. Runs missed during sleep aren't made up, so data can be up to one interval old after waking. The TUI also starts a sync on launch if the queue is overdue.

## 9. Security

- The database holds private PR titles, descriptions and comments. Its directory is created with mode `0700` and the file with `0600`.
- Text from GitHub is untrusted. Control characters are stripped before drawing, so a PR title can't send escape sequences to your terminal.
- `b` opens only `https://github.com/` URLs, passed as an argument and never through a shell.
- The app sends no mutations to GitHub. The `gh` token itself does have write access.

## 10. Implementation

### Crates

| Need | Crate | Version |
|---|---|---|
| TUI | `ratatui`, `crossterm` | 0.30.2, 0.29.0 |
| Text input | `tui-input` | 0.15.6 |
| Markdown | `tui-markdown` | 0.3.15 |
| GraphQL types | `graphql_client` | 0.16.1 |
| HTTP | `ureq` | 3.6.1 |
| SQLite | `rusqlite` with `bundled` | 0.44.0 |
| CLI | `clap` | 4.6.10 |
| Config, JSON | `toml`, `serde`, `serde_json` | 1.2.3, 1.0.230, 1.0.157 |
| Time, errors | `jiff`, `anyhow` | 1.1.1, 1.0.105 |

File locking uses the standard library's `File::try_lock`.

`graphql_client` was chosen over `cynic` because queries stay in plain `.graphql` files that can be pasted into GitHub's explorer. It checks them against a vendored copy of [GitHub's schema][schema] at compile time.

### Modules

```
src/
  main.rs        CLI, dispatch and the sync lock
  gh.rs          token subprocess
  github/        HTTP transport, queries, conversion to domain types
  domain.rs      Repo, Pr, Queue and Reason; no I/O
  store/         schema, writes, reads
  sync/          tiers, backoff, budget, log
  tui/           app state, event loop, keys, board, queue, repo, pr, markdown
  list.rs        board and queue as text or JSON
  config.rs      config.toml
  agent.rs       launchd install and status
  doctor.rs
graphql/         schema.graphql and one file per query
```

The TUI is a state struct, a pure `update(state, event)` function and a `draw` function. A single loop waits up to a second for a key, then checks `data_version` and any sync it started. `sync` prints progress only to a terminal, so a full pipe can't block it while the TUI is waiting.

### Tests

| Area | Approach |
|---|---|
| Reasons, budget, due times | Unit tests on pure functions with a fake clock |
| Sync | Recorded GraphQL responses through a fake transport, including partial errors |
| Store | Temporary database: stale writes, incomplete fetches, reader during write |
| TUI | Snapshots using `ratatui`'s `TestBackend` |

## 11. Milestones

| # | Deliverable | Done when |
|---|---|---|
| 1 | `sync`, `list`, `doctor` | Every org appears or has an explained status, and real query costs are logged |
| 2 | `agent install` | Data stays fresh for a day, including sleep and network loss |
| 3 | Repo board with search and live updates | The board replaces `list` for daily use |
| 4 | Repo and PR drill-down | You can decide whether to review without opening a browser |
| 5 | Review queue, polish | v1 |

Milestone 1 comes first because org access is the biggest unknown.

## 12. Open questions

1. **Org access errors:** does a real blocked org behave as section 7 describes? `sync.log` keeps every GraphQL error in full, so the first one will show.

## Appendix A: Queries

### Review queue

```graphql
query Inbox($first: Int!, $direct: String!, $requested: String!, $reviewed: String!, $mine: String!) {
  rateLimit { cost remaining resetAt }
  viewer { login }
  direct: search(type: ISSUE, first: $first, query: $direct) { ...PrPage }
  requested: search(type: ISSUE, first: $first, query: $requested) { ...PrPage }
  reviewed: search(type: ISSUE, first: $first, query: $reviewed) { ...PrPage }
  mine: search(type: ISSUE, first: $first, query: $mine) { ...PrPage }
}
query InboxPage($first: Int!, $after: String!, $query: String!) {
  rateLimit { cost remaining resetAt }
  search(type: ISSUE, first: $first, after: $after, query: $query) { ...PrPage }
}
fragment PrPage on SearchResultItemConnection {
  issueCount
  pageInfo { hasNextPage endCursor }
  nodes {
    __typename
    ... on PullRequest {
      id number title url isDraft createdAt updatedAt
      additions deletions changedFiles headRefOid reviewDecision
      author { __typename login }
      repository { id nameWithOwner isArchived isFork visibility pushedAt owner { __typename login } }
      statusCheckRollup { state }
      viewerLatestReview { state submittedAt commit { oid } }
      reviewRequests(first: 10) { nodes { requestedReviewer { __typename ... on User { login } ... on Team { combinedSlug } } } }
    }
  }
}
```

`$first` is 50, and is halved after a timeout. If a search has more results than that, `InboxPage` fetches further pages for that search alone.

### Repos

```graphql
query Repos($first: Int!, $after: String) {
  rateLimit { cost remaining resetAt }
  viewer {
    login
    repositories(
      first: $first, after: $after, isArchived: false
      affiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER]
      ownerAffiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER]
    ) {
      pageInfo { hasNextPage endCursor }
      nodes {
        id nameWithOwner isFork visibility pushedAt
        owner { __typename login }
        pullRequests(states: OPEN) { totalCount }
        issues(states: OPEN) { totalCount }
        defaultBranchRef { target { __typename ... on Commit { statusCheckRollup { state } } } }
      }
    }
  }
}
```

### Orgs

```graphql
query Orgs($first: Int!, $after: String) {
  rateLimit { cost remaining resetAt }
  viewer {
    names: organizations(first: $first, after: $after) {
      pageInfo { hasNextPage endCursor }
      nodes { login }
    }
    access: organizations(first: $first, after: $after) {
      nodes { repositories(first: 1, privacy: PRIVATE) { nodes { id } } }
    }
  }
}
```

### Repo PRs

```graphql
query RepoPrs($id: ID!, $first: Int!, $after: String) {
  rateLimit { cost remaining resetAt }
  node(id: $id) {
    __typename
    ... on Repository {
      pullRequests(first: $first, after: $after, states: OPEN, orderBy: { field: UPDATED_AT, direction: DESC }) {
        pageInfo { hasNextPage endCursor }
        nodes {
          id number title url isDraft createdAt updatedAt
          additions deletions headRefOid reviewDecision
          author { __typename login }
          statusCheckRollup { state }
          viewerLatestReview { state submittedAt commit { oid } }
        }
      }
    }
  }
}
```

### PR detail

```graphql
query PrDetail($id: ID!) {
  rateLimit { cost remaining resetAt }
  node(id: $id) {
    __typename
    ... on PullRequest {
      state body
      latestReviews(first: 50) {
        totalCount
        nodes { state submittedAt author { __typename login } body }
      }
      reviewThreads(last: 50) {
        totalCount
        nodes {
          isResolved isOutdated path line
          comments(first: 10) { totalCount nodes { author { __typename login } body createdAt } }
        }
      }
      files(first: 100) {
        totalCount
        nodes { path additions deletions changeType }
      }
      statusCheckRollup {
        state
        contexts(first: 100) {
          totalCount
          nodes {
            __typename
            ... on CheckRun { name status conclusion }
            ... on StatusContext { context state }
          }
        }
      }
    }
  }
}
```

## Appendix B: What has been tested

**Tested in a throwaway project on Linux:**

- The listed crates resolve and build together. A clean debug build took about a minute, and a rebuild about a second.
- A reader kept its snapshot while a writer committed in WAL mode, and `data_version` changed after the commit.
- A second file handle couldn't take the file lock while the first held it.
- The stale-write guard rejects older data, and the board query took about 8 ms with 2,000 repos and 10,000 PRs.

**Tested on macOS with one live account (56 active repos, one accessible org):**

- All the queries in Appendix A run without errors. `Inbox` costs 2 points and the others cost 1 each.
- The queue query took 3.4–5.2 seconds. The repos query took 4.2–6.0 seconds for 56 repos, which is why its page size is 50.
- The listed crates build together, the schema and board query load, and the launchd plist parses.
- `gh auth token` works with an empty environment.
- The queries compile with `graphql_client` against the full schema, and a rebuild takes about 1.5 seconds.
- After a live sync, the DIRECT and MINE groups matched GitHub's REST search exactly.
- Of 100 PRs the account had reviewed, all had the reviewed commit that RE-REVIEW compares, and 12 had newer commits.
- A slow stand-in for `gh` finished its work after Ctrl-C, and after `sync`'s whole process group was killed.
- The installed launchd job syncs, and `gh` can read the keychain from it. launchd counts the 120 seconds from the end of a run, so runs start about 124 seconds apart and are never early.
- The board shows commits from other processes within about a second and keeps its cursor on the same repo. With it open, 9,000 commits left the SQLite log at 4 MB, and idling used about 0.5% of a CPU.
- After `Enter`, a repo's 18 PRs arrived in about 2 seconds and a PR's details in about 1. Scrolling a 65 KB description takes about 1 ms per step.

**Not tested yet:** a real blocked org, VIA TEAM with live data (no PR has reached the test account through a team alone), and a full day under launchd with sleep and network loss.

[search]: https://docs.github.com/en/search-github/searching-on-github/searching-issues-and-pull-requests
[limits]: https://docs.github.com/en/graphql/overview/rate-limits-and-query-limits-for-the-graphql-api
[resource]: https://github.blog/changelog/2025-09-01-graphql-api-resource-limits/
[token]: https://cli.github.com/manual/gh_auth_token
[oauth]: https://docs.github.com/en/organizations/managing-oauth-access-to-your-organizations-data/about-oauth-app-access-restrictions
[sso]: https://docs.github.com/en/enterprise-cloud@latest/authentication/authenticating-with-single-sign-on/authorizing-an-app-for-single-sign-on
[schema]: https://docs.github.com/public/fpt/schema.docs.graphql
[restricted1]: https://github.com/ahrenatechnology/ahrena-console/issues/340
[restricted2]: https://github.com/octokit/octokit.graphql.net/issues/134
[sso1]: https://github.com/cli/cli/issues/5587
[sso2]: https://github.com/stablyai/orca/issues/84689
