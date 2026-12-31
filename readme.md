# pinax

The state of every GitHub repo you can access, in your terminal, with the ones that need your review at the top.

```
 Board │ Queue 4  All repos  active 90d                  synced 40s ago
 REPO               REVIEW  MINE  OPEN  CI  PUSHED
▸acme/api                3     1    12  ✗   2h
 acme/web                1     0     7  ✓   5h
 you/dotfiles            0     0     1  ✓   3d

 Enter open  / search  Tab queue  a personal  b browser  ? help  q quit
```

A background job refreshes a local cache every 2 minutes through your existing `gh` login. The app reads only that cache, so it opens instantly and still works offline. It never writes to GitHub.

## Install

You need macOS, a Rust toolchain, and the [GitHub CLI][gh] logged in with `gh auth login`.

```sh
git clone https://github.com/will-wright-eng/pinax.git
cd pinax
make install
pinax agent install    # sync every 2 minutes, starting now
pinax
```

To remove it, run `pinax agent uninstall`, then `cargo uninstall pinax`, then delete `~/.config/pinax`.

## Use

Pinax starts in **Personal**. You see your own repos and PRs you opened anywhere, including public projects owned by other people or organizations. Press `a` for **All repos** to include other repos and their review requests. Press it again to return to Personal. The setting lasts until you quit and leaves `pinax list` unchanged.

The bottom line shows the keys that work on the current screen, and `?` lists them all.

| Key | Action |
|---|---|
| `j` `k` or arrows | Move |
| `Enter` | Open a repo's PRs, then a PR. On a PR, show its collapsed parts |
| `Esc` | Go back, or clear the search |
| `Tab` | Switch between the board and the review queue |
| `a` | Toggle Personal and All repos on the board or queue |
| `/` | Search by name |
| `b` | Open in the browser |
| `PgUp` `PgDn` | Scroll a PR by a page |
| `?` | Help |
| `q` | Quit |

The review queue groups PRs by why they're there: you were asked (DIRECT), a team of yours was (VIA TEAM), there are new commits since your review (RE-REVIEW), or they're yours (MINE).

| Command | Purpose |
|---|---|
| `pinax list [--queue] [--json]` | Print the board or the queue, for scripts |
| `pinax doctor` | Check `gh`, org access, the background job and data age |
| `pinax sync` | Refresh whatever is due |
| `pinax agent install\|uninstall\|status` | Manage the background job |

## Configure

Settings are optional and live in `~/.config/pinax/config.toml`:

```toml
active_days = 90             # hide repos with no push for this long
expected_orgs = ["acme"]     # have doctor warn if GitHub doesn't list one
```

## When something looks wrong

Run `pinax doctor`. It names each problem and the likely fix, such as an org that needs SSO or hasn't approved the GitHub CLI. Every request and error is in `~/.config/pinax/sync.log`.

The cache, `~/.config/pinax/cache.db`, is safe to delete while the app is closed. It holds private PR data, so keep it out of any dotfiles repo.

## Develop

```sh
make          # list every command
make check    # formatting, clippy and tests
make audit    # dependencies and workflow files, needs cargo-deny and zizmor
```

CI runs the same checks.

Queries live in `graphql/` and are checked at compile time against a copy of GitHub's schema. `make schema` updates it.

### Release

Commit messages follow [Conventional Commits][commits]. On each push to `main`, [release-please][rp] opens or updates a release PR with the next version and changelog. Merging that PR tags the version and publishes a GitHub release.

Before 1.0, `feat` and breaking changes bump the minor version, and `fix` bumps the patch version.

## License

[GPL-3.0-or-later](LICENSE)

## References

- [Design document](docs/DESIGN.md): what pinax does, how it's built and why
- [GitHub CLI manual][gh]
- [GitHub GraphQL API][graphql]
- [Conventional Commits][commits]
- [release-please][rp]

[gh]: https://cli.github.com/manual/
[graphql]: https://docs.github.com/en/graphql
[commits]: https://www.conventionalcommits.org/en/v1.0.0/
[rp]: https://github.com/googleapis/release-please
