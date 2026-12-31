use std::fs;
use std::os::unix::fs::PermissionsExt;

use tempfile::TempDir;

use super::*;
use crate::domain::fixtures::{hit, pr, repo};
use crate::domain::{Access, Queue, Repo, SearchHit, Tier};

const DAY: i64 = 24 * 60 * 60;

fn empty() -> (TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("cache.db")).unwrap();
    (dir, store)
}

fn complete(tier: Tier, sent_at: i64) -> Batch {
    Batch {
        tier,
        sent_at,
        next_due_at: sent_at + tier.interval(),
        protected: Some(vec![]),
        error: None,
        recheck_orgs: false,
    }
}

fn direct(hits: Vec<SearchHit>) -> Queue {
    Queue {
        requested: hits.clone(),
        direct: hits,
        ..Default::default()
    }
}

impl Store {
    fn sync_queue(&mut self, queue: &Queue, sent_at: i64) {
        let batch = complete(Tier::Queue, sent_at);
        self.write_queue("you", queue, &batch).unwrap();
    }

    fn sync_repos(&mut self, repos: &[Repo], sent_at: i64) {
        let batch = complete(Tier::Repos, sent_at);
        self.write_repos("you", repos, &batch).unwrap();
    }

    fn strings(&self, sql: &str) -> Vec<String> {
        self.rows(sql, [], |row| row.get(0)).unwrap()
    }

    fn queued(&self) -> Vec<String> {
        self.strings("SELECT pr_id FROM pr_reason ORDER BY pr_id")
    }

    fn repos(&self) -> Vec<String> {
        self.strings("SELECT name FROM repo ORDER BY name")
    }

    fn titles(&self) -> Vec<String> {
        self.strings("SELECT title FROM pr ORDER BY number")
    }
}

#[test]
fn an_older_answer_never_replaces_a_newer_one() {
    let (_dir, mut store) = empty();
    store.sync_repos(&[repo("acme/api")], 100);
    let titled = |title: &str| {
        let mut pr = pr("acme/api", 1);
        pr.title = title.into();
        [pr]
    };

    store
        .write_repo_prs("R_acme/api", &titled("new"), 200, true)
        .unwrap();
    store
        .write_repo_prs("R_acme/api", &titled("old"), 199, true)
        .unwrap();
    assert_eq!(store.titles(), ["new"]);
    store
        .write_repo_prs("R_acme/api", &titled("same second"), 200, true)
        .unwrap();
    assert_eq!(store.titles(), ["same second"]);
}

#[test]
fn a_complete_queue_replaces_every_reason() {
    let (_dir, mut store) = empty();
    store.sync_queue(&direct(vec![hit("acme/api", 1), hit("beta/web", 2)]), 100);
    store.sync_queue(&direct(vec![hit("acme/api", 3)]), 200);
    assert_eq!(store.queued(), ["PR_acme/api#3"]);
}

#[test]
fn hidden_rows_of_a_blocked_org_stay() {
    let (_dir, mut store) = empty();
    store.sync_queue(&direct(vec![hit("acme/api", 1), hit("beta/web", 2)]), 100);

    let batch = Batch {
        protected: Some(vec!["beta".into()]),
        ..complete(Tier::Queue, 200)
    };
    store.write_queue("you", &Queue::default(), &batch).unwrap();
    assert_eq!(store.queued(), ["PR_beta/web#2"]);

    let batch = Batch {
        protected: Some(vec!["beta".into()]),
        ..complete(Tier::Repos, 100 + 2 * DAY)
    };
    store.write_repos("you", &[], &batch).unwrap();
    assert_eq!(store.repos(), ["beta/web"]);
}

#[test]
fn an_unexplained_gap_removes_nothing() {
    let (_dir, mut store) = empty();
    store.sync_queue(&direct(vec![hit("acme/api", 1)]), 100);
    store.sync_repos(&[repo("acme/api"), repo("acme/web")], 100);

    let gap = |tier, sent_at| Batch {
        protected: None,
        error: Some("Something went wrong".into()),
        ..complete(tier, sent_at)
    };
    let later = 100 + 2 * DAY;
    store
        .write_queue(
            "you",
            &direct(vec![hit("acme/api", 2)]),
            &gap(Tier::Queue, later),
        )
        .unwrap();
    store
        .write_repos("you", &[], &gap(Tier::Repos, later))
        .unwrap();

    assert_eq!(store.queued(), ["PR_acme/api#1", "PR_acme/api#2"]);
    assert_eq!(store.repos(), ["acme/api", "acme/web"]);
    let state = store.tier(Tier::Queue).unwrap();
    assert_eq!((state.last_success_at, state.failures), (Some(100), 1));
    assert_eq!(state.last_error.as_deref(), Some("Something went wrong"));
}

#[test]
fn repos_with_queued_prs_outlive_the_repo_list() {
    let (_dir, mut store) = empty();
    store.sync_queue(&direct(vec![hit("oss/lib", 1)]), 100);
    store.sync_repos(&[repo("acme/api"), repo("acme/web")], 100);
    store.sync_repos(&[repo("acme/api")], 200);
    assert_eq!(store.repos(), ["acme/api", "oss/lib"]);

    store.sync_queue(&Queue::default(), 300);
    store.sync_repos(&[repo("acme/api")], 300);
    assert_eq!(store.repos(), ["acme/api"]);
}

#[test]
fn the_queue_only_refreshes_repos_the_repo_list_lacks() {
    let (_dir, mut store) = empty();
    let pushed = |name: &str, at| {
        let mut hit = hit(name, 1);
        hit.repo.pushed_at = Some(at);
        hit
    };
    store.sync_repos(&[repo("acme/api")], 100);
    store.sync_queue(
        &direct(vec![pushed("acme/api", 7), pushed("oss/lib", 7)]),
        100,
    );
    store.sync_queue(
        &direct(vec![pushed("acme/api", 8), pushed("oss/lib", 8)]),
        200,
    );

    let rows = store.board(0, Scope::All).unwrap();
    let row = |name| rows.iter().find(|row| row.name == name).unwrap();
    assert_eq!(
        (row("acme/api").pushed_at, row("acme/api").open_prs),
        (Some(1_000), Some(1))
    );
    assert_eq!(
        (row("oss/lib").pushed_at, row("oss/lib").open_prs),
        (Some(8), None)
    );
}

#[test]
fn a_repo_sync_drops_closed_prs_but_not_newer_ones() {
    let (_dir, mut store) = empty();
    store.sync_queue(&direct(vec![hit("acme/api", 1), hit("acme/api", 2)]), 100);
    store.sync_queue(&direct(vec![hit("acme/api", 3)]), 201);

    store
        .write_repo_prs("R_acme/api", &[pr("acme/api", 2)], 200, false)
        .unwrap();
    assert_eq!(store.titles(), ["Change 1", "Change 2", "Change 3"]);
    store
        .write_repo_prs("R_acme/api", &[pr("acme/api", 2)], 200, true)
        .unwrap();
    assert_eq!(store.titles(), ["Change 2", "Change 3"]);
}

#[test]
fn unqueued_prs_expire_after_a_day() {
    let (_dir, mut store) = empty();
    store.sync_queue(&direct(vec![hit("acme/api", 1)]), 100);
    store.sync_queue(&Queue::default(), 100 + DAY);
    assert_eq!(store.titles(), ["Change 1"]);
    store.sync_queue(&Queue::default(), 101 + DAY);
    assert_eq!(store.titles(), [""; 0]);
}

#[test]
fn orgs_you_left_disappear() {
    let (_dir, mut store) = empty();
    let orgs = |names: &[&str]| -> Vec<_> {
        names
            .iter()
            .map(|name| (name.to_string(), Access::Ok))
            .collect()
    };
    store
        .write_orgs(&orgs(&["acme", "beta"]), &complete(Tier::Orgs, 100))
        .unwrap();
    store
        .write_orgs(&orgs(&["acme"]), &complete(Tier::Orgs, 200))
        .unwrap();
    assert_eq!(store.orgs().unwrap(), [("acme".into(), "ok".into())]);
}

#[test]
fn another_login_starts_from_scratch() {
    let (_dir, mut store) = empty();
    store.sync_queue(&direct(vec![hit("acme/api", 1)]), 100);
    let batch = complete(Tier::Queue, 200);
    store
        .write_queue("someone-else", &Queue::default(), &batch)
        .unwrap();

    assert_eq!(store.repos(), [""; 0]);
    assert_eq!(
        store.strings("SELECT viewer_login FROM meta"),
        ["someone-else"]
    );
    assert_eq!(store.tier(Tier::Repos).unwrap().next_due_at, 0);
    assert_eq!(store.tier(Tier::Queue).unwrap().last_success_at, Some(200));
}

#[test]
fn another_schema_version_is_rebuilt_in_place() {
    let (dir, mut store) = empty();
    let path = dir.path().join("cache.db");
    store.sync_queue(&direct(vec![hit("acme/api", 1)]), 100);
    store.conn.pragma_update(None, "user_version", 99).unwrap();
    assert!(Store::open_read_only(&path).is_err());

    let rebuilt = Store::open(&path).unwrap();
    assert_eq!(rebuilt.repos(), [""; 0]);
    assert_eq!(rebuilt.tier(Tier::Queue).unwrap().next_due_at, 0);
    assert!(Store::open_read_only(&path).is_ok());
}

#[test]
fn a_reader_keeps_its_snapshot_while_a_sync_writes() {
    let (dir, mut store) = empty();
    store.sync_repos(&[repo("acme/api")], 100);
    let reader = Store::open_read_only(&dir.path().join("cache.db")).unwrap();

    reader.conn.execute_batch("BEGIN").unwrap();
    assert_eq!(reader.repos(), ["acme/api"]);
    store.sync_repos(&[repo("acme/web")], 200);
    assert_eq!(reader.repos(), ["acme/api"]);
    reader.conn.execute_batch("COMMIT").unwrap();
    assert_eq!(reader.repos(), ["acme/web"]);
}

#[test]
fn a_reader_notices_commits_by_others() {
    let (dir, mut store) = empty();
    let reader = Store::open_read_only(&dir.path().join("cache.db")).unwrap();
    let before = reader.data_version().unwrap();
    assert_eq!(reader.data_version().unwrap(), before);

    store.sync_repos(&[repo("acme/api")], 100);
    assert_ne!(reader.data_version().unwrap(), before);
    assert!(reader.is_current().unwrap());

    store.conn.pragma_update(None, "user_version", 99).unwrap();
    assert!(!reader.is_current().unwrap());
}

#[test]
fn a_reader_works_after_the_last_writer_has_left() {
    let (dir, mut store) = empty();
    store.sync_repos(&[repo("acme/api")], 100);
    drop(store);
    assert!(!dir.path().join("cache.db-wal").exists());

    let reader = Store::open_read_only(&dir.path().join("cache.db")).unwrap();
    assert_eq!(reader.repos(), ["acme/api"]);
}

#[test]
fn readers_cannot_write() {
    let (dir, _store) = empty();
    let reader = Store::open_read_only(&dir.path().join("cache.db")).unwrap();
    assert!(reader.conn.execute("DELETE FROM repo", []).is_err());
}

#[test]
fn only_you_can_read_the_files() {
    let (dir, mut store) = empty();
    store.sync_repos(&[repo("acme/api")], 100);
    for file in ["cache.db", "cache.db-wal", "cache.db-shm"] {
        let mode = fs::metadata(dir.path().join(file))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "{file}");
    }
}

#[test]
fn the_board_shows_active_repos_and_any_that_need_you() {
    let (_dir, mut store) = empty();
    let with = |name: &str, pushed_at, is_fork| Repo {
        pushed_at,
        is_fork,
        ..repo(name)
    };
    store.sync_repos(
        &[
            with("acme/active", Some(500), false),
            with("acme/newer", Some(600), false),
            with("acme/old", Some(1), false),
            with("acme/never-pushed", None, false),
            with("you/fork", Some(500), true),
            with("you/old-fork", Some(1), true),
        ],
        1_000,
    );
    store.sync_queue(
        &Queue {
            mine: vec![hit("acme/old", 1), hit("acme/newer", 2)],
            ..direct(vec![hit("you/old-fork", 3), hit("you/old-fork", 4)])
        },
        1_000,
    );

    let board = store.board(500, Scope::All).unwrap();
    let rows: Vec<_> = board
        .iter()
        .map(|row| (&*row.name, row.review, row.mine))
        .collect();
    assert_eq!(
        rows,
        [
            ("you/old-fork", 2, 0),
            ("acme/newer", 0, 1),
            ("acme/active", 0, 0),
            ("acme/old", 0, 1),
        ]
    );
}

#[test]
fn the_queue_lists_each_pr_once_under_its_first_reason() {
    let (_dir, mut store) = empty();
    let mut via_team = hit("acme/api", 2);
    via_team.teams = vec!["acme/core".into(), "acme/web".into()];
    store.sync_queue(
        &Queue {
            direct: vec![hit("acme/api", 1)],
            requested: vec![hit("acme/api", 1), via_team.clone()],
            reviewed: vec![],
            mine: vec![via_team, hit("acme/api", 3)],
        },
        100,
    );

    let queue = store.queue(Scope::All).unwrap();
    let rows: Vec<_> = queue
        .iter()
        .map(|row| (row.number, row.reason.as_deref()))
        .collect();
    let expected = [(1, "direct"), (2, "team"), (3, "mine")];
    assert_eq!(rows, expected.map(|(pr, reason)| (pr, Some(reason))));
    assert_eq!(
        queue[1].teams,
        Some(serde_json::json!(["acme/core", "acme/web"]))
    );
}

#[test]
fn a_repo_lists_all_its_prs_with_yours_first() {
    let (_dir, mut store) = empty();
    let updated = |number, at| {
        let mut pr = pr("acme/api", number);
        pr.updated_at = at;
        pr
    };
    store.sync_queue(
        &Queue {
            mine: vec![hit("acme/api", 1)],
            ..direct(vec![hit("acme/api", 2), hit("acme/web", 9)])
        },
        100,
    );
    let prs = [1, 2, 3, 4].map(|number| updated(number, number));
    store.write_repo_prs("R_acme/api", &prs, 200, true).unwrap();

    let numbers = |rows: Vec<PrRow>| -> Vec<_> { rows.iter().map(|row| row.number).collect() };
    assert_eq!(
        numbers(store.repo_prs("R_acme/api", Scope::All).unwrap()),
        [2, 1, 4, 3]
    );
    assert_eq!(store.prs_fetched_at("R_acme/api").unwrap(), Some(200));
    assert_eq!(store.prs_fetched_at("R_acme/web").unwrap(), None);
    assert_eq!(store.pr("PR_acme/api#3").unwrap().unwrap().reason, None);
    assert!(store.pr("PR_gone").unwrap().is_none());
    assert_eq!(numbers(store.queue(Scope::All).unwrap()), [9, 2, 1]);
}

#[test]
fn keeps_the_newest_pr_detail() {
    let (_dir, mut store) = empty();
    store.sync_queue(&direct(vec![hit("acme/api", 1)]), 100);
    assert_eq!(store.pr_detail("PR_acme/api#1").unwrap(), None);
    store.write_pr_detail("PR_acme/api#1", "new", 200).unwrap();
    store.write_pr_detail("PR_acme/api#1", "old", 199).unwrap();
    let detail = store.pr_detail("PR_acme/api#1").unwrap();
    assert_eq!(detail, Some(("new".into(), 200)));
}

#[test]
fn personal_keeps_owned_repos_and_contributions_elsewhere() {
    let (_dir, mut store) = empty();
    store.sync_repos(&[repo("you/solo"), repo("acme/other")], 100);
    let mut contribution = hit("alice/public", 3);
    contribution.repo.visibility = "PUBLIC".into();
    contribution.pr.author = Some("you".into());
    store.sync_queue(
        &Queue {
            mine: vec![contribution],
            ..direct(vec![
                hit("YOU/api", 1),
                hit("acme/other", 2),
                hit("alice/public", 4),
            ])
        },
        200,
    );

    let board = store.board(0, Scope::Personal).unwrap();
    assert_eq!(board.len(), 3);
    assert!(board.iter().any(|row| row.name == "you/solo"));
    let public = board.iter().find(|row| row.name == "alice/public").unwrap();
    assert_eq!((public.review, public.mine), (0, 1));
    let numbers = |rows: Vec<PrRow>| rows.into_iter().map(|row| row.number).collect::<Vec<_>>();
    assert_eq!(numbers(store.queue(Scope::Personal).unwrap()), [1, 3]);
    assert_eq!(
        numbers(store.repo_prs("R_alice/public", Scope::Personal).unwrap()),
        [3]
    );
    assert_eq!(store.queue(Scope::All).unwrap().len(), 4);
    assert_eq!(store.board(0, Scope::All).unwrap().len(), 4);
}
