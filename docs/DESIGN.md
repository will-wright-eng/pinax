# pinax: design

pinax is a macOS terminal app that shows the state of every GitHub repo you can access, with the ones that need your review at the top.

This document covers what pinax does, how it's built and why. It leaves schemas, queries and module layout to the code. Usage is in the [readme](../readme.md).

## Goals

- Show your active repos in one list, ranked by whether they need you.
- Show which open PRs need your review, and why.
- Give enough detail on a PR to decide whether to review it without opening a browser.
- Open instantly, and work offline with the last known data.
- Use the existing `gh` login, with no token to create or store.
- Use only a small share of the GitHub API budget.

### Non-goals

- Writing to GitHub. pinax surfaces PRs, and the browser is where you act on them.
- Notifications, history or trends.
- Muting repos, saved filters or manual refresh.
- Accounts with thousands of repos.
- GitHub Enterprise Server, several accounts at once, Linux or Windows.

## Decisions

| Decision | Main reason | Rejected |
|---|---|---|
| Repos as the home screen | The goal is the state of repos, not a feed | A PR queue as home |
| Short-lived sync run by launchd | No long-running process to manage | A daemon; syncing only while the app is open |
| Local SQLite cache in WAL mode | The app can read while a sync writes | JSON files |
| Current state only | Recency matters, history doesn't | An event log |
| The cache is disposable | Everything in it can be fetched again, so an upgrade can rebuild it | Migrations |
| GraphQL | One request returns many repos or PRs with nested data | REST, which needs many more requests |
| Rust, with blocking I/O | One small binary; requests run one at a time | An async runtime |

## Architecture

```
 launchd ──▶ sync ──▶ GitHub
              │
              ▼
            cache
              │
              ▼
 you ─────▶ app ── starts a sync when it needs newer data
```

Two rules keep this simple:

1. **Only a sync uses the network or writes to the cache.**
2. **The app only reads the cache.** When it needs newer data, it starts a sync as a separate process and shows what it has in the meantime.

The app notices when a sync commits and reloads what's on screen. The cursor follows the selected item, so a refresh never moves it to a different one.

## What it shows

**Board.** Active repos, sorted by how many PRs need your review, then by latest push. By default it hides archived repos, forks and anything without a recent push. A repo with a PR that needs you, or one of your own, always shows.

**Review queue.** PRs across all repos, grouped by why they're there. A PR with several reasons appears once, under the first that applies:

| Group | Meaning |
|---|---|
| DIRECT | You were asked by name |
| VIA TEAM | A team you belong to was asked |
| RE-REVIEW | The PR has new commits since your review |
| MINE | You opened it |

RE-REVIEW exists because GitHub stops listing a PR as waiting for you once you review it, so later commits would go unnoticed. A rebase also counts as new commits, so some entries are false alarms.

**Drill-down.** A repo opens its PRs, and a PR opens its description, reviews, unresolved threads, checks and changed files. Long lists are cut off, and say so.

**Scripts.** The board and queue are also available as plain text or JSON.

### Honesty about data

The app is always a little behind GitHub, so it never implies the view is live:

- Every view shows the age of its data. The board combines two syncs and shows the age of the older one.
- An empty list says why: nothing matched, there's nothing to show, or the data hasn't loaded.
- Sync failures and blocked orgs appear on screen, so missing data can't pass for "nothing to review".

## Sync

Data refreshes in tiers, each on its own schedule:

| Tier | Refreshes |
|---|---|
| Review queue | Every 2 minutes |
| Repos | Every 10 minutes |
| Org access | Every 6 hours, and sooner while there's an access problem |
| One repo or PR | When you open it, if the cached copy is over a minute old |

launchd doesn't make up runs missed during sleep, so data catches up on the first run after waking. The app also starts a sync on launch if one is overdue.

### Consistency

- Each tier is fetched completely, then written in one transaction. A failed sync leaves older but complete data.
- Rows are removed only when GitHub's answer accounts for them. If an error hides one org's rows, that org's data stays and the rest is cleaned up. If the error can't be tied to an org, nothing is removed.
- Scheduled syncs never overlap. Drill-in syncs can, so an older answer never replaces a newer one.

### API budget

GitHub limits points per hour, shared by everything that uses the same login. A typical account uses a few percent. When points run low, pinax drops the repo and org tiers first, then stops until the limit resets. If GitHub asks it to wait, it does, and backs off for longer each time.

### Failures

Network and server errors keep the existing data and are retried on the next run. Every request and error is logged locally, without the token.

## Authentication and org access

pinax asks `gh` for its token on every sync and keeps it in memory only. The `repo` and `read:org` scopes are enough, because pinax only reads. It ignores tokens set in the environment, so a sync started from a shell uses the same identity as a scheduled one.

**The main correctness risk is an org that blocks access.** An org can require SSO or restrict OAuth apps, and an empty queue could then mean "no access" rather than "nothing to review". pinax checks access to each org, warns on screen about any that is blocked, and has `doctor` suggest a fix. You can also list the orgs you expect, to catch any that GitHub leaves out altogether.

## Security

- The cache holds private PR data. Only your user account can read it.
- Text from GitHub is untrusted. Control characters are stripped, so a PR title can't send commands to your terminal.
- Only GitHub links open in the browser, and never through a shell.
- pinax never writes to GitHub, although the `gh` token it borrows could.

## Known limits

- **Blocked orgs are untested against a real one.** Detection follows public reports of GitHub's errors for SSO and restricted OAuth apps.
- **VIA TEAM is untested with live data.** Automated tests cover it, but no team request has reached the test account.

Scheduled syncing has run for over a day on one Mac, through sleep and network loss, and recovered each time.

## References

- [GitHub GraphQL rate limits](https://docs.github.com/en/graphql/overview/rate-limits-and-query-limits-for-the-graphql-api)
- [Searching issues and pull requests](https://docs.github.com/en/search-github/searching-on-github/searching-issues-and-pull-requests)
- [OAuth app access restrictions](https://docs.github.com/en/organizations/managing-oauth-access-to-your-organizations-data/about-oauth-app-access-restrictions)
- [Authorizing an app for SSO](https://docs.github.com/en/enterprise-cloud@latest/authentication/authenticating-with-single-sign-on/authorizing-an-app-for-single-sign-on)
- [`gh auth token`](https://cli.github.com/manual/gh_auth_token)
- Reports of blocked-org errors: [restricted OAuth apps](https://github.com/octokit/octokit.graphql.net/issues/134), [SSO](https://github.com/cli/cli/issues/5587)
- [SQLite write-ahead logging](https://www.sqlite.org/wal.html)
