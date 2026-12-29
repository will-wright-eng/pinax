use std::path::Path;
use std::time::Instant;

use anyhow::Result;

use crate::agent;
use crate::config::{Config, Paths};
use crate::domain::Tier;
use crate::gh;
use crate::list::{age, org_problem};
use crate::store::Store;
use crate::sync::{Budget, budget};

#[derive(Default)]
pub struct Report {
    pub text: String,
    pub problems: usize,
}

impl Report {
    fn ok(&mut self, text: String) {
        self.text += &format!("✓ {text}\n");
    }

    fn problem(&mut self, text: String) {
        self.text += &format!("✗ {text}\n");
        self.problems += 1;
    }
}

pub fn run(paths: &Paths, config: &Config, now: i64, deadline: Instant) -> Result<Report> {
    let mut report = Report::default();
    check_gh(&mut report, deadline);
    match agent::status(paths) {
        Ok(status) => report.ok(format!("launchd: {status}")),
        Err(problem) => report.problem(format!("launchd: {problem:#}")),
    }
    match Store::open_read_only(&paths.database()) {
        Ok(store) => {
            check_orgs(&mut report, &store, config)?;
            check_data(&mut report, &store, now)?;
        }
        Err(error) => report.problem(format!("cache: {error:#}")),
    }
    Ok(report)
}

fn check_gh(report: &mut Report, deadline: Instant) {
    let login = match gh::login(Path::new("gh"), deadline) {
        Ok(login) if login["state"] == "success" => login,
        Ok(_) => return report.problem("gh: not logged in, run `gh auth login`".into()),
        Err(error) => return report.problem(format!("gh: {error:#}")),
    };
    let name = login["login"].as_str().unwrap_or_default();
    report.ok(format!("gh: logged in as {name}"));

    let scopes = login["scopes"].as_str().unwrap_or_default();
    let missing: Vec<_> = ["repo", "read:org"]
        .into_iter()
        .filter(|needed| !scopes.split(", ").any(|scope| scope == *needed))
        .collect();
    if missing.is_empty() {
        report.ok(format!("scopes: {scopes}"));
    } else {
        let missing = missing.join(",");
        report.problem(format!(
            "scopes: missing {missing}, run `gh auth refresh -h github.com -s {missing}`"
        ));
    }
}

fn check_orgs(report: &mut Report, store: &Store, config: &Config) -> Result<()> {
    let orgs = store.orgs()?;
    for (org, status) in &orgs {
        let Some(problem) = org_problem(status) else {
            report.ok(format!("{org}: accessible"));
            continue;
        };
        let fix = match status.as_str() {
            "sso" => {
                "sign in to it at https://github.com/settings/sso, then run `gh auth refresh -h github.com`"
            }
            "denied" => {
                "open https://github.com/settings/applications, choose GitHub CLI and request access"
            }
            _ => "see ~/Library/Logs/pinax/sync.log for its answer",
        };
        report.problem(format!("{org}: {problem}, {fix}"));
    }
    if store.tier(Tier::Orgs)?.last_success_at.is_none() {
        return Ok(());
    }
    for org in &config.expected_orgs {
        if !orgs.iter().any(|(seen, _)| seen.eq_ignore_ascii_case(org)) {
            report.problem(format!(
                "{org}: expected but GitHub doesn't list it, check that you're a member and that it approved GitHub CLI"
            ));
        }
    }
    Ok(())
}

fn check_data(report: &mut Report, store: &Store, now: i64) -> Result<()> {
    if let Budget::Nothing { until } = budget(&store.rate_limit()?, now) {
        let wait = age(until - now);
        report.problem(format!("rate limit: used up, syncing resumes in {wait}"));
    }
    for tier in Tier::ALL {
        let state = store.tier(tier)?;
        let name = tier.name();
        let synced = match state.last_success_at {
            Some(at) => format!("synced {} ago", age(now - at)),
            None => "never synced".into(),
        };
        let is_fresh = |at| now - at <= 3 * tier.interval();
        match state.last_error {
            Some(error) if state.failures == 0 => {
                report.problem(format!("{name}: {synced}, some rows are hidden: {error}"));
            }
            Some(error) => report.problem(format!(
                "{name}: {synced}, failed runs since: {}, last error: {error}",
                state.failures
            )),
            None if state.last_success_at.is_some_and(is_fresh) => {
                report.ok(format!("{name}: {synced}"));
            }
            None => {
                let interval = age(tier.interval());
                report.problem(format!("{name}: {synced}, expected every {interval}"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::Access;
    use crate::store::Batch;

    #[test]
    fn explains_blocked_missing_and_stale_data() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("cache.db")).unwrap();
        let config = Config {
            expected_orgs: vec!["ACME".into(), "gamma".into()],
            ..Default::default()
        };

        let mut before = Report::default();
        check_orgs(&mut before, &store, &config).unwrap();
        assert_eq!(before.text, "");

        let orgs = [
            ("acme".to_owned(), Access::Ok),
            ("beta".to_owned(), Access::Sso),
        ];
        let batch = Batch {
            tier: Tier::Orgs,
            sent_at: 100,
            next_due_at: 220,
            protected: Some(vec![]),
            error: None,
            recheck_orgs: false,
        };
        store.write_orgs(&orgs, &batch).unwrap();
        store
            .tier_failed(Tier::Queue, "can't reach GitHub")
            .unwrap();

        let mut report = Report::default();
        check_orgs(&mut report, &store, &config).unwrap();
        check_data(&mut report, &store, 160).unwrap();
        let lines: Vec<_> = report.text.lines().collect();
        assert_eq!(lines[0], "✓ acme: accessible");
        assert!(lines[1].starts_with("✗ beta: SSO") && lines[1].contains("settings/sso"));
        assert!(lines[2].starts_with("✗ gamma: expected"));
        assert_eq!(
            lines[3..],
            [
                "✗ queue: never synced, failed runs since: 1, last error: can't reach GitHub",
                "✗ repos: never synced, expected every 10m",
                "✓ orgs: synced 1m ago",
            ]
        );
        assert_eq!(report.problems, 4);

        let mut later = Report::default();
        check_data(&mut later, &store, 100 + 19 * 60 * 60).unwrap();
        assert!(
            later
                .text
                .ends_with("✗ orgs: synced 19h ago, expected every 6h\n")
        );
    }
}
