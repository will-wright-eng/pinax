use std::fmt::Write;

use anyhow::Result;
use serde_json::Value;

use crate::config::Config;
use crate::domain::{Tier, one_line};
use crate::store::{BoardRow, PrRow, Scope, Store};

pub fn board(store: &Store, config: &Config, json: bool, now: i64) -> Result<String> {
    let rows = store.board(config.pushed_since(now), Scope::All)?;
    if json {
        return Ok(serde_json::to_string_pretty(&rows)? + "\n");
    }
    Ok(board_table(&rows, now))
}

pub fn queue(store: &Store, json: bool, now: i64) -> Result<String> {
    let rows = store.queue(Scope::All)?;
    if json {
        return Ok(serde_json::to_string_pretty(&rows)? + "\n");
    }
    Ok(queue_table(&rows, now))
}

fn board_table(rows: &[BoardRow], now: i64) -> String {
    let width = rows.iter().map(|row| row.name.len()).max().unwrap_or(0);
    let mut out = format!("{:width$}  REVIEW  MINE  OPEN  CI  PUSHED\n", "REPO");
    for row in rows {
        let open = row.open_prs.map_or("-".into(), |open| open.to_string());
        let pushed = row.pushed_at.map_or("-".into(), |at| age(now - at));
        let ci = ci_mark(row.ci_state.as_deref());
        let _ = writeln!(
            out,
            "{:width$}  {:>6}  {:>4}  {open:>4}  {ci}   {pushed}",
            row.name, row.review, row.mine
        );
    }
    out
}

fn queue_table(rows: &[PrRow], now: i64) -> String {
    let pr = |row: &PrRow| format!("{}#{}", row.name, row.number);
    let author = |row: &PrRow| row.author.clone().unwrap_or_else(|| "ghost".into());
    let pr_width = rows.iter().map(|row| pr(row).len()).max().unwrap_or(0);
    let author_width = rows.iter().map(|row| author(row).len()).max().unwrap_or(0);

    let mut out = String::new();
    let mut group = "";
    for row in rows {
        let reason = row.reason.as_deref().unwrap_or_default();
        if group != reason {
            group = reason;
            let _ = writeln!(out, "{}", heading(group));
        }
        let teams = match teams(row) {
            teams if teams.is_empty() => teams,
            teams => format!("  ({teams})"),
        };
        let _ = writeln!(
            out,
            "  {:pr_width$}  {}  {:>3}  {:author_width$}  {}{teams}",
            pr(row),
            ci_mark(row.ci_state.as_deref()),
            age(now - row.updated_at),
            author(row),
            one_line(&row.title),
        );
    }
    out
}

pub fn teams(row: &PrRow) -> String {
    let teams = row.teams.iter().filter_map(Value::as_array).flatten();
    let teams: Vec<_> = teams.filter_map(Value::as_str).collect();
    teams.join(", ")
}

pub fn heading(reason: &str) -> &'static str {
    match reason {
        "direct" => "DIRECT",
        "team" => "VIA TEAM",
        "rereview" => "RE-REVIEW",
        _ => "MINE",
    }
}

pub fn ci_mark(state: Option<&str>) -> char {
    match state {
        Some("SUCCESS") => '✓',
        Some("FAILURE" | "ERROR") => '✗',
        Some(_) => '•',
        None => ' ',
    }
}

pub fn age(seconds: i64) -> String {
    match seconds.max(0) {
        s @ ..60 => format!("{s}s"),
        s @ ..3_600 => format!("{}m", s / 60),
        s @ ..86_400 => format!("{}h", s / 3_600),
        s => format!("{}d", s / 86_400),
    }
}

/// Data age and access problems, so an empty list can't pass for "nothing to review".
pub fn footer(store: &Store, now: i64) -> Result<String> {
    let mut out = String::new();
    for tier in [Tier::Queue, Tier::Repos] {
        let synced = synced(store.tier(tier)?.last_success_at, now);
        let _ = writeln!(out, "{} {synced}", tier.name());
    }
    for warning in warnings(store)? {
        let _ = writeln!(out, "⚠ {warning}");
    }
    Ok(out)
}

pub fn synced(at: Option<i64>, now: i64) -> String {
    at.map_or("never synced".into(), |at| {
        format!("synced {} ago", age(now - at))
    })
}

pub fn warnings(store: &Store) -> Result<Vec<String>> {
    let mut warnings = Vec::new();
    for (org, status) in store.orgs()? {
        warnings.extend(org_problem(&status).map(|problem| format!("{org}: {problem}")));
    }
    for tier in [Tier::Queue, Tier::Repos] {
        let state = store.tier(tier)?;
        let error = state.last_error.filter(|_| state.failures > 0);
        warnings.extend(error.map(|error| format!("{}: {error}", tier.name())));
    }
    Ok(warnings)
}

pub fn org_problem(status: &str) -> Option<&'static str> {
    match status {
        "ok" => None,
        "sso" => Some("SSO authorization needed"),
        "denied" => Some("GitHub CLI isn't approved by this org"),
        _ => Some("GitHub refused the access check"),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::domain::Queue;
    use crate::domain::fixtures::hit;
    use crate::store::Batch;

    const NOW: i64 = 1_000_000;

    #[test]
    fn board_columns_line_up() {
        let row = |name: &str, open_prs, ci_state: Option<&str>, pushed_at| BoardRow {
            id: name.into(),
            name: name.into(),
            review: 3,
            mine: 1,
            open_prs,
            ci_state: ci_state.map(str::to_owned),
            pushed_at,
            fetched_at: NOW,
        };
        let rows = [
            row("acme/api", Some(12), Some("FAILURE"), Some(NOW - 7_200)),
            row("oss/a-longer-name", None, None, None),
        ];
        assert_eq!(
            board_table(&rows, NOW),
            "\
REPO               REVIEW  MINE  OPEN  CI  PUSHED
acme/api                3     1    12  ✗   2h
oss/a-longer-name       3     1     -      -
"
        );
    }

    #[test]
    fn queue_groups_by_reason_and_names_the_teams() {
        let row = |reason: &str, number, title: &str, teams| PrRow {
            id: String::new(),
            reason: Some(reason.into()),
            teams,
            name: "acme/api".into(),
            number,
            ci_state: Some("SUCCESS".into()),
            updated_at: NOW - 90,
            author: None,
            title: title.into(),
            fetched_at: NOW,
            url: String::new(),
            is_draft: false,
            additions: 0,
            deletions: 0,
            review_decision: None,
        };
        let rows = [
            row("direct", 7, "Fix\u{1b}[2J it", None),
            row(
                "team",
                123,
                "Add login",
                Some(json!(["acme/core", "acme/web"])),
            ),
        ];
        assert_eq!(
            queue_table(&rows, NOW),
            "\
DIRECT
  acme/api#7    ✓   1m  ghost  Fix[2J it
VIA TEAM
  acme/api#123  ✓   1m  ghost  Add login  (acme/core, acme/web)
"
        );
    }

    #[test]
    fn queue_json_has_every_column() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("cache.db")).unwrap();
        let queue = Queue {
            direct: vec![hit("acme/api", 7)],
            ..Default::default()
        };
        let batch = Batch {
            tier: Tier::Queue,
            sent_at: NOW,
            next_due_at: NOW,
            protected: Some(vec![]),
            error: None,
            recheck_orgs: false,
        };
        store.write_queue("you", &queue, &batch).unwrap();

        let text = super::queue(&store, true, NOW).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            json!([{
                "reason": "direct",
                "teams": null,
                "name": "acme/api",
                "number": 7,
                "ci_state": null,
                "updated_at": 1_000,
                "author": "alice",
                "title": "Change 7",
                "fetched_at": NOW,
                "url": "https://github.com/acme/api/pull/7",
                "is_draft": false,
                "additions": 1,
                "deletions": 1,
                "review_decision": null,
            }])
        );
    }

    #[test]
    fn ages_use_the_largest_unit() {
        let ages = [-5, 59, 60, 3_600, 86_400, 90 * 86_400].map(age);
        assert_eq!(ages, ["0s", "59s", "1m", "1h", "1d", "90d"]);
    }
}
