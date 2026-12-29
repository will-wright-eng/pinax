# repoboard: design document

**Status:** Draft for review · **Date:** 2026-12-28 · **Platform:** macOS · **Language:** Rust

`repoboard` is a working name.

## 1. Summary

repoboard is a terminal app that shows the current state of every GitHub repo you can access, across your personal account and your organizations, with the repos that need your review at the top.

A short-lived sync command, run by launchd, fetches state from GitHub into a local SQLite database. The TUI reads only from that database, so it opens instantly and never waits on the network to draw.

### Goals

- Show all non-archived repos in one list, ranked by whether they need you.
- Show which open PRs need your review, and why.
- Drill down from repo to PR list to PR detail.
- Filter by org, visibility, archived state, forks and activity with single keys.
- Authenticate through the existing `gh` login, with no personal access token.
- Use only a small share of the GitHub API budget.

### Non-goals for v1

- A notification inbox, or desktop notifications.
- History, trends or an audit trail.
- Writing to GitHub: approving, commenting or merging. Pressing `b` opens the browser instead.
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
| D7 | Mutes and saved filters live outside the database | They can't be fetched again | A table in the cache |
| D8 | GraphQL for all v1 queries | One call returns many repos or PRs with nested data | REST, which needs many more calls |
| D9 | Blocking I/O, no async runtime | Requests are serial and the process is short | `tokio` with `octocrab` |

## 3. Architecture

```
 launchd, every 120s ──▶ repoboard sync ──▶ gh auth token
                              │    ▲
                              │    └────── GitHub GraphQL API
                              ▼
                        cache.db (SQLite, WAL)
                              │
                              ▼
 you ──▶ repoboard (TUI) ── reads only
              └── spawns `repoboard sync ...` for refresh and drill-in
```

Two rules keep this simple:

1. **Only `sync` uses the network or writes to the database.**
2. **The TUI opens the database read-only.** When it needs newer data, it starts a `sync` subprocess and shows cached data in the meantime.

### Commands

| Command | Purpose |
|---|---|
| `repoboard` | Open the TUI |
| `repoboard sync` | Refresh whatever is due, then exit |
| `repoboard sync --force` | Refresh the queue and repos now (the TUI's `r` key) |
| `repoboard sync --repo ID` | Refresh one repo's open PRs |
| `repoboard sync --pr ID` | Refresh one PR's detail |
| `repoboard list [--queue] [--json]` | Print the board or queue without the TUI |
| `repoboard doctor` | Check `gh`, scopes, org access, launchd and data age |
| `repoboard agent install\|uninstall\|status` | Manage the launchd job |

## 4. User interface

### 4.1 Repo board (home)

```
 all orgs ▾  non-archived  public+private  active 90d      synced 40s ago
 REPO               REVIEW  MINE  OPEN  CI  PUSHED
▸acme/api                3     1    12  ✗   2h
 acme/web                1     0     7  ✓   5h
 you/dotfiles            0     0     1  ✓   3d

 ⚠ beta: SSO authorization needed · 1 muted repo has reviews waiting
```

- **REVIEW** counts PRs that need your review. **MINE** counts your own open PRs. **OPEN** counts all open PRs.
- **CI** is the status of the default branch.
- Repos sort by REVIEW, then by most recent push.

**Default filter:** non-archived, public and private, no forks, and pushed in the last 90 days. A repo with a PR waiting on you, or with your own open PR, shows regardless of forks and age. Muting always wins, but the footer reports muted repos that have reviews waiting.

### 4.2 Drill-down

| Level | Shows |
|---|---|
| 1. Board | Repos |
| 2. Repo | All open PRs in the repo, with those needing you first |
| 3. PR | Description, reviews, unresolved threads, checks and changed files |

Each level draws cached data at once, shows its age, and starts a targeted sync if the data is more than 60 seconds old.

### 4.3 Review queue

`Tab` switches from the board to a list of PRs across all repos, grouped by reason. It uses the same data and filters.

| Group | Meaning |
|---|---|
| DIRECT | You were asked by name |
| VIA TEAM | A team you belong to was asked |
| RE-REVIEW | You reviewed it, and the head commit has changed since |
| MINE | You opened it |

A PR can have several reasons. The queue shows it once, under the first that applies in the order above.

### 4.4 Keys

| Key | Action | Key | Action |
|---|---|---|---|
| `j` `k` or arrows | Move | `o` | Choose org |
| `Enter` | Drill in | `v` | Cycle visibility |
| `Esc` | Go back | `a` | Toggle archived |
| `Tab` | Board or queue | `f` | Toggle forks |
| `/` | Search by name | `d` | Cycle activity window |
| `r` | Refresh | `m` | Mute or unmute repo |
| `b` | Open in browser | `?` `q` | Help, quit |

### 4.5 Live updates

The TUI checks SQLite's `PRAGMA data_version` once a second on a long-lived connection. The value changes when another process commits, and the TUI then reloads the current view. The selection follows the item's ID, not its row number, so a refresh never moves the cursor to a different item.

## 5. Sync

### 5.1 Tiers

launchd wakes `sync` every 120 seconds. Each tier runs only if it's due.

| Tier | Fetches | Interval | Est. points per run |
|---|---|---|---|
| `queue` | The four PR searches | 2 min | 2 |
| `repos` | Non-archived repos, 100 per page | 10 min | 2 per page |
| `archived` | Archived repos | 24 h | 2 per page |
| `orgs` | Your org list and access status | 6 h | 1 |
| Targeted | One repo's PRs, or one PR's detail | On drill-in | 1 |

A tier counts as due up to 10 seconds early. Otherwise, small timer drift would make a 120-second tier skip every other run.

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

The `reviewed` search is necessary because GitHub drops a PR from `review-requested` once you submit a review ([search docs][search]). Without it, commits pushed after your review would go unnoticed. A rebase or a merge from the base branch also changes the head commit, so RE-REVIEW will have some false positives.

### 5.3 Run sequence

1. Take an exclusive file lock. If another scheduled sync holds it, exit successfully.
2. Read `sync_state` and list the tiers that are due.
3. Get a token from `gh`.
4. For each due tier, fetch **every page into memory**.
5. Write the tier in **one transaction**: upsert rows, remove missing ones, and update `sync_state`.
6. Exit. A 90-second deadline covers the whole run, because launchd won't start a second copy while one is still running.

Targeted syncs skip the lock, so drilling in never waits for a scheduled sync. The stale-write guard in section 6.3 makes the overlap safe.

### 5.4 Rate limits

GitHub allows 5,000 GraphQL points per hour per user, and stops any request that runs longer than 10 seconds ([limits][limits]). With 300 repos, the estimated use is:

| Work | Points per hour |
|---|---|
| Queue: 30 runs × 2 | 60 |
| Repos: 6 runs × 3 pages × 2 | 36 |
| Drill-ins, assuming 50 | 50 |
| **Total** | **~150, or 3%** |

These figures come from GitHub's cost formula, not live measurements. Every query also requests `rateLimit { cost remaining resetAt }`, and `sync` logs the real cost.

The budget is shared with `gh` and anything else using the same login, so `sync` backs off early:

| Points remaining | Behavior |
|---|---|
| 1,000 or more | Normal |
| 250–999 | Queue tier and drill-ins only |
| Under 250 | Nothing until `resetAt` |

### 5.5 Failures

| Failure | Response |
|---|---|
| Offline or DNS error | Keep the data, retry on the next tick |
| 401 | Get a new token once, then record an auth error |
| 403 or 429 with `retry-after` | Set `next_due_at` from the header |
| Rate limited without the header | Wait at least 1 minute, doubling up to 1 hour |
| 502 or 504 | Halve the page size and retry once |
| 200 with an `errors` array | Treat as incomplete: upsert what arrived, delete nothing |

Backoff has to be stored in `sync_state`, because a one-shot process remembers nothing between runs. `--force` ignores a tier's normal interval but still respects backoff.

The last row matters because GitHub can return partial results with errors when a query uses too many resources ([changelog][resource]).

## 6. Data

### 6.1 What WAL does here

Write-ahead logging and "recent data only" are separate decisions:

- **WAL is a concurrency choice.** Readers keep a stable snapshot while a writer commits. The log is folded back into the main file regularly and isn't a history.
- **Recency over history is a schema choice.** Each repo or PR has one row, which each sync overwrites.

### 6.2 ACID choices

| Property | Choice | What we accept |
|---|---|---|
| Atomicity | One transaction per tier, written only after the fetch finishes | A failed sync leaves older but complete data |
| Consistency | Foreign keys on, `STRICT` tables, and no deletions after an incomplete fetch | Closed PRs can linger until the next complete sync |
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
| `repos` or `archived` sync | Repos of that kind not in the result, unless a PR with a reason refers to them |
| `--repo` sync | That repo's PRs not in the result and older than the request |

PRs with no reason that haven't been fetched for 24 hours are also removed.

The exception for repos matters because you can be asked to review in a repo that isn't in your own repo list. In that case, the queue sync adds the repo row, with `open_prs` left empty.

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
  is_archived    INTEGER NOT NULL,
  pushed_at      INTEGER,
  open_prs       INTEGER,                    -- NULL: not yet fetched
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
  PRIMARY KEY (pr_id, reason)
) STRICT, WITHOUT ROWID;

CREATE TABLE pr_detail (
  pr_id       TEXT PRIMARY KEY REFERENCES pr(id) ON DELETE CASCADE,
  json        TEXT NOT NULL,                 -- body, reviews, threads, files, checks
  fetched_at  INTEGER NOT NULL
) STRICT;

CREATE TABLE sync_state (
  tier             TEXT PRIMARY KEY,         -- queue, repos, archived, orgs
  last_success_at  INTEGER,
  next_due_at      INTEGER NOT NULL,
  failures         INTEGER NOT NULL DEFAULT 0,
  last_error       TEXT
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
WHERE r.is_archived = 0
GROUP BY r.id
HAVING review > 0 OR mine > 0 OR (r.is_fork = 0 AND r.pushed_at >= :cutoff)
ORDER BY review DESC, r.pushed_at DESC;
```

This is the default filter except for mutes, which the TUI applies in memory.

### 6.7 Files

| Path | Contents | Safe to delete |
|---|---|---|
| `~/Library/Caches/repoboard/cache.db` | GitHub state | Yes, with the TUI closed |
| `~/.config/repoboard/config.toml` | Settings you edit | No |
| `~/.config/repoboard/state.toml` | Mutes and saved filters, written by the app | No |
| `~/Library/Logs/repoboard/sync.log` | Sync log, capped at 1 MB | Yes |

`state.toml` is written to a temporary file and renamed, so a crash can't leave it half-written.

```toml
# config.toml
active_days = 90
expected_orgs = ["acme", "beta"]   # doctor warns if one is missing

[intervals]
queue = "2m"
repos = "10m"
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
- If an error can't be tied to one org, that tier deletes nothing.

How GitHub's GraphQL API reports each case needs testing with real orgs. That's part of milestone 1.

## 8. launchd job

`agent install` writes `~/Library/LaunchAgents/dev.repoboard.sync.plist`:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN"
  "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>             <string>dev.repoboard.sync</string>
  <key>ProgramArguments</key>
  <array>
    <string>/Users/you/.cargo/bin/repoboard</string>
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

`graphql_client` was chosen over `cynic` because queries stay in plain `.graphql` files that can be pasted into GitHub's explorer. It checks them against a vendored copy of GitHub's schema at compile time.

### Modules

```
src/
  main.rs        CLI and dispatch
  gh.rs          token subprocess
  github/        HTTP transport, queries, conversion to domain types
  domain.rs      Repo, Pr, Reason and ReviewState; no I/O
  store/         schema, writes, reads
  sync/          tiers, backoff, budget, lock
  tui/           app state, event loop, board, queue, repo, pr
  config.rs      config.toml and state.toml
  agent.rs       launchd install and status
  doctor.rs
graphql/         schema.graphql and one file per query
```

The TUI is a state struct, a pure `update(state, event)` function and a `draw` function. One thread reads the keyboard and another polls `data_version`. Both send events over a channel.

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
| 3 | Repo board with filters and live updates | The board replaces `list` for daily use |
| 4 | Repo and PR drill-down | You can decide whether to review without opening a browser |
| 5 | Review queue, mutes, polish | v1 |

Milestone 1 comes first because org access is the biggest unknown.

## 12. Open questions

1. **Org access errors:** what does GraphQL return for unapproved and SSO-protected orgs? Milestone 1 answers this.
2. **RE-REVIEW noise:** should it exclude PRs you've already approved? v1 includes them.
3. **Team requests:** should they count equally in REVIEW? v1 counts them. If your teams are noisy, a separate column may be better.
4. **Large orgs:** with thousands of repos, the `repos` tier may need a longer interval or an org allowlist.
5. **Name:** `repoboard` is a placeholder.

## Appendix A: Review queue query

```graphql
query Inbox($direct: String!, $requested: String!, $reviewed: String!, $mine: String!) {
  rateLimit { cost remaining resetAt }
  viewer { login }
  direct: search(type: ISSUE, first: 50, query: $direct) { ...PrPage }
  requested: search(type: ISSUE, first: 50, query: $requested) { ...PrPage }
  reviewed: search(type: ISSUE, first: 50, query: $reviewed) { ...PrPage }
  mine: search(type: ISSUE, first: 50, query: $mine) { ...PrPage }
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

If a search has more than 50 results, `sync` fetches further pages for that search alone.

## Appendix B: What has been tested

**Tested in a throwaway project on Linux:**

- All five planned queries (queue, repos, repo PRs, PR detail, orgs) are valid against GitHub's published schema and compile with `graphql_client`.
- The listed crates resolve and build together. A clean debug build took about a minute, and a rebuild about a second.
- A reader kept its snapshot while a writer committed in WAL mode, and `data_version` changed after the commit.
- A second file handle couldn't take the file lock while the first held it.
- The schema loads, the stale-write guard rejects older data, and the board query took about 8 ms with 2,000 repos and 10,000 PRs.

**Not tested yet:** live GitHub calls, actual query costs, org access errors, and anything on macOS, including launchd and keychain access.

[search]: https://docs.github.com/en/search-github/searching-on-github/searching-issues-and-pull-requests
[limits]: https://docs.github.com/en/graphql/overview/rate-limits-and-query-limits-for-the-graphql-api
[resource]: https://github.blog/changelog/2025-09-01-graphql-api-resource-limits/
[token]: https://cli.github.com/manual/gh_auth_token
[oauth]: https://docs.github.com/en/organizations/managing-oauth-access-to-your-organizations-data/about-oauth-app-access-restrictions
[sso]: https://docs.github.com/en/enterprise-cloud@latest/authentication/authenticating-with-single-sign-on/authorizing-an-app-for-single-sign-on
