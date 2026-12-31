use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use serde_json::json;
use tempfile::TempDir;

use super::*;
use crate::github::Reply;
use crate::store::Scope;

const NOW: i64 = 1_800_000_000;
const SAML: &str = "Resource protected by organization SAML enforcement. You must grant your OAuth token access to this organization.";

type Response = Result<Reply, String>;

struct World {
    dir: TempDir,
    now: Cell<i64>,
    time_left: Cell<Duration>,
    tokens: Cell<u32>,
    replies: RefCell<Vec<(&'static str, Response)>>,
    requests: RefCell<Vec<(String, Value)>>,
}

impl Transport for World {
    fn post(&self, token: &str, body: &str, _: Duration) -> Response {
        let request: Value = serde_json::from_str(body).unwrap();
        let operation = request["operationName"].as_str().unwrap().to_owned();
        self.requests.borrow_mut().push((token.to_owned(), request));
        let mut replies = self.replies.borrow_mut();
        let next = replies.iter().position(|(name, _)| *name == operation);
        replies
            .remove(next.unwrap_or_else(|| panic!("no reply for {operation}")))
            .1
    }
}

impl World {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            now: Cell::new(NOW),
            time_left: Cell::new(Duration::from_secs(90)),
            tokens: Cell::new(0),
            replies: RefCell::default(),
            requests: RefCell::default(),
        }
    }

    fn database(&self) -> PathBuf {
        self.dir.path().join("cache.db")
    }

    fn store(&self) -> Store {
        Store::open_read_only(&self.database()).unwrap()
    }

    fn on(&self, operation: &'static str, reply: Response) -> &Self {
        self.replies.borrow_mut().push((operation, reply));
        self
    }

    /// Answers one run of every tier, with `queue` as the PRs that need a review.
    fn on_all(&self, queue: &[Value]) -> &Self {
        self.on("Inbox", inbox(queue, []))
            .on("Repos", repos(&["acme/api"]))
            .on("Orgs", orgs(&["acme"], []))
    }

    fn sync<T>(&self, work: impl FnOnce(&mut Syncer) -> Result<T>) -> Result<T> {
        let clock = || self.now.get();
        let gh_token = || {
            self.tokens.set(self.tokens.get() + 1);
            Ok(format!("token-{}", self.tokens.get()))
        };
        let mut log = Log::open(&self.dir.path().join("sync.log"))?;
        let mut sync = Syncer::new(
            Store::open(&self.database())?,
            self,
            &gh_token,
            &clock,
            Instant::now() + self.time_left.get(),
            &mut log,
        );
        work(&mut sync)
    }

    fn run(&self) -> Result<()> {
        self.sync(|sync| sync.sync_due())
    }

    fn run_error(&self) -> String {
        self.run().unwrap_err().to_string()
    }

    fn after(&self, seconds: i64) -> &Self {
        self.now.set(self.now.get() + seconds);
        self
    }

    fn operations(&self) -> Vec<String> {
        let requests = self.requests.take().into_iter();
        requests
            .map(|(_, request)| request["operationName"].as_str().unwrap().to_owned())
            .collect()
    }

    fn queued(&self) -> Vec<i64> {
        let queue = self.store().queue(Scope::All).unwrap();
        let mut numbers: Vec<_> = queue.iter().map(|row| row.number).collect();
        numbers.sort();
        numbers
    }

    fn orgs(&self) -> Vec<(String, String)> {
        self.store().orgs().unwrap()
    }
}

fn reply(status: u16, body: Value) -> Reply {
    Reply {
        status,
        retry_after: None,
        remaining: Some(4_900),
        reset_at: Some(NOW + 3_600),
        body: body.to_string(),
    }
}

fn status(status: u16) -> Response {
    Ok(reply(status, json!({"message": "Nope"})))
}

fn answer<const N: usize>(data: Value, errors: [Value; N]) -> Response {
    Ok(reply(
        200,
        json!({"data": data, "errors": errors.as_slice()}),
    ))
}

fn pr(repo: &str, number: i64) -> Value {
    let owner = repo.split('/').next().unwrap();
    json!({
        "__typename": "PullRequest",
        "id": format!("PR_{number}"), "number": number, "title": "Change",
        "url": format!("https://github.com/{repo}/pull/{number}"), "isDraft": false,
        "createdAt": "2026-12-01T00:00:00Z", "updatedAt": "2026-12-02T00:00:00Z",
        "additions": 1, "deletions": 1, "changedFiles": 1, "headRefOid": "head",
        "reviewDecision": null, "author": {"__typename": "User", "login": "alice"},
        "repository": {
            "id": format!("R_{repo}"), "nameWithOwner": repo, "isArchived": false,
            "isFork": false, "visibility": "PRIVATE", "pushedAt": "2026-12-02T00:00:00Z",
            "owner": {"__typename": "Organization", "login": owner},
        },
        "statusCheckRollup": null, "viewerLatestReview": null, "reviewRequests": {"nodes": []},
    })
}

fn page(nodes: &[Value], next: Option<&str>) -> Value {
    json!({
        "issueCount": nodes.len(),
        "pageInfo": {"hasNextPage": next.is_some(), "endCursor": next},
        "nodes": nodes,
    })
}

fn inbox<const N: usize>(direct: &[Value], errors: [Value; N]) -> Response {
    let hits = page(direct, None);
    let data = json!({
        "rateLimit": {"cost": 2, "remaining": 4900, "resetAt": "2027-01-15T09:00:00Z"},
        "viewer": {"login": "you"},
        "direct": hits, "requested": hits, "reviewed": page(&[], None), "mine": page(&[], None),
    });
    answer(data, errors)
}

fn repos(names: &[&str]) -> Response {
    let node = |name: &&str| {
        json!({
            "id": format!("R_{name}"), "nameWithOwner": name, "isFork": false,
            "visibility": "PRIVATE", "pushedAt": "2027-01-01T00:00:00Z",
            "owner": {"__typename": "Organization", "login": name.split('/').next()},
            "pullRequests": {"totalCount": 3}, "issues": {"totalCount": 0},
            "defaultBranchRef": {"target": {
                "__typename": "Commit", "statusCheckRollup": {"state": "SUCCESS"},
            }},
        })
    };
    let nodes: Vec<_> = names.iter().map(node).collect();
    let viewer = json!({"login": "you", "repositories": page(&nodes, None)});
    answer(json!({"rateLimit": null, "viewer": viewer}), [])
}

fn orgs<const N: usize>(names: &[&str], errors: [Value; N]) -> Response {
    let nodes: Vec<_> = names.iter().map(|name| json!({"login": name})).collect();
    let access = vec![json!({"repositories": {"nodes": []}}); names.len()];
    let viewer = json!({"names": page(&nodes, None), "access": {"nodes": access}});
    answer(json!({"rateLimit": null, "viewer": viewer}), errors)
}

fn sso_error(path: Value) -> Value {
    json!({
        "type": "FORBIDDEN", "path": path, "message": SAML,
        "extensions": {"saml_failure": true},
    })
}

#[test]
fn each_tier_runs_when_it_is_due() {
    let world = World::new();
    world.on_all(&[pr("acme/api", 1)]).run().unwrap();
    assert_eq!(world.operations(), ["Inbox", "Repos", "Orgs"]);
    assert_eq!(world.queued(), [1]);
    assert_eq!(world.tokens.get(), 1);
    let board = world.store().board(0, Scope::All).unwrap();
    assert_eq!((board[0].review, board[0].open_prs), (1, Some(3)));

    world.after(100).run().unwrap();
    assert_eq!(world.operations(), [""; 0]);
    assert_eq!(world.tokens.get(), 1);

    world.on("Inbox", inbox(&[], []));
    world.after(15).run().unwrap();
    assert_eq!(world.operations(), ["Inbox"]);
}

#[test]
fn fetches_more_pages_only_for_the_search_that_has_them() {
    let world = World::new();
    let first = json!({
        "rateLimit": null, "viewer": {"login": "you"},
        "direct": page(&[pr("acme/api", 1)], Some("next")),
        "requested": page(&[pr("acme/api", 1)], None),
        "reviewed": page(&[], None), "mine": page(&[], None),
    });
    let second = json!({"rateLimit": null, "search": page(&[pr("acme/api", 2)], None)});
    world
        .on("Inbox", answer(first, []))
        .on("InboxPage", answer(second, []))
        .on("Repos", repos(&["acme/api"]))
        .on("Orgs", orgs(&[], []));
    world.run().unwrap();

    assert_eq!(world.queued(), [1, 2]);
    let variables = &world.requests.borrow()[1].1["variables"];
    assert_eq!(
        *variables,
        json!({"first": 50, "after": "next", "query": DIRECT})
    );
}

#[test]
fn a_timeout_is_retried_once_with_smaller_pages() {
    let world = World::new();
    world.on("Inbox", status(502)).on_all(&[pr("acme/api", 1)]);
    world.run().unwrap();
    let sizes: Vec<_> = world
        .requests
        .take()
        .into_iter()
        .map(|(_, r)| r["variables"]["first"].clone())
        .collect();
    assert_eq!(sizes, [50, 25, 25, 25]);

    world.on("Inbox", status(504)).on("Inbox", status(504));
    let error = world.after(120).run_error();
    assert_eq!(error, "queue: GitHub timed out, even with smaller pages");
    assert_eq!(world.queued(), [1]);
}

#[test]
fn a_rejected_token_is_replaced_once() {
    let world = World::new();
    world.on("Inbox", status(401)).on_all(&[]).run().unwrap();
    let tokens: Vec<_> = world
        .requests
        .take()
        .into_iter()
        .map(|(token, _)| token)
        .collect();
    assert_eq!(tokens, ["token-1", "token-2", "token-2", "token-2"]);

    world.on("Inbox", status(401)).on("Inbox", status(401));
    assert!(world.after(120).run_error().contains("gh auth login"));
}

#[test]
fn failures_keep_the_data_and_retry_on_the_next_tick() {
    let world = World::new();
    world.on_all(&[pr("acme/api", 1)]).run().unwrap();
    world.on("Inbox", Err("no route".into()));
    let error = world.after(120).run_error();
    assert_eq!(error, "queue: can't reach GitHub: no route");
    assert_eq!(world.queued(), [1]);
    let state = world.store().tier(Tier::Queue).unwrap();
    assert_eq!((state.last_success_at, state.failures), (Some(NOW), 1));

    world.on("Inbox", inbox(&[], []));
    world.after(1).run().unwrap();
    assert_eq!(world.store().tier(Tier::Queue).unwrap().last_error, None);
}

#[test]
fn being_offline_ends_the_run_at_the_first_tier() {
    let world = World::new();
    world.on("Inbox", Err("no route".into()));
    assert_eq!(world.run_error(), "queue: can't reach GitHub: no route");
    assert_eq!(world.operations(), ["Inbox"]);
}

#[test]
fn one_broken_tier_does_not_stop_the_others() {
    let world = World::new();
    world
        .on("Inbox", inbox(&[], []))
        .on("Repos", status(500))
        .on("Orgs", orgs(&["acme"], []));
    assert_eq!(world.run_error(), "repos: Nope");
    assert_eq!(world.orgs().len(), 1);
}

#[test]
fn a_rate_limit_stops_every_sync_and_doubles() {
    let limited = |retry_after| {
        let mut reply = reply(
            403,
            json!({"message": "You have exceeded a secondary rate limit"}),
        );
        reply.retry_after = retry_after;
        Ok(reply)
    };
    let world = World::new();
    world.on_all(&[pr("acme/api", 1)]).run().unwrap();
    world.operations();

    world.after(120).on("Inbox", limited(None));
    assert!(world.run_error().contains("rate limiting"));
    assert!(world.after(59).run_error().contains("used up until"));
    let targeted = world.sync(|sync| sync.sync_pr("PR_1")).unwrap_err();
    assert!(targeted.to_string().contains("used up until"));
    assert_eq!(world.operations(), ["Inbox"]);

    world.after(1).on("Inbox", limited(None)).run_error();
    let blocked_until = || world.store().rate_limit().unwrap().blocked_until.unwrap();
    assert_eq!(blocked_until() - world.now.get(), 120);
    world.after(120).on("Inbox", limited(Some(7))).run_error();
    assert_eq!(blocked_until() - world.now.get(), 7);

    world.after(7).on("Inbox", inbox(&[], [])).run().unwrap();
    assert_eq!(world.store().rate_limit().unwrap().backoffs, 0);
}

#[test]
fn a_low_budget_is_saved_for_the_queue() {
    let world = World::new();
    let low = inbox(&[], []).map(|reply| Reply {
        remaining: Some(999),
        ..reply
    });
    world.on("Inbox", low).run().unwrap();
    assert_eq!(world.operations(), ["Inbox"]);
}

#[test]
fn an_unexplained_error_removes_nothing() {
    let world = World::new();
    world.on_all(&[pr("acme/api", 1)]).run().unwrap();
    let error = json!({"message": "Something went wrong", "path": ["direct", "nodes", 0]});
    world
        .on("Inbox", inbox(&[Value::Null], [error]))
        .on("Orgs", orgs(&["acme"], []));
    let message = world.after(120).run_error();
    assert_eq!(message, "queue: Something went wrong");
    assert_eq!(world.queued(), [1]);
}

#[test]
fn an_error_inside_a_pr_does_not_stop_the_cleanup() {
    let world = World::new();
    world
        .on_all(&[pr("acme/api", 1), pr("acme/api", 2)])
        .run()
        .unwrap();
    let error = json!({
        "message": "Something went wrong",
        "path": ["direct", "nodes", 0, "statusCheckRollup"],
    });
    world.on("Inbox", inbox(&[pr("acme/api", 1)], [error]));
    world.after(120).run().unwrap();
    assert_eq!(world.queued(), [1]);
}

#[test]
fn an_org_that_loses_sso_keeps_its_prs_while_others_are_cleaned() {
    let world = World::new();
    let blocked_org = || {
        let path = json!(["viewer", "access", "nodes", 1, "repositories"]);
        orgs(&["acme", "beta"], [sso_error(path)])
    };
    let blocked_queue = || {
        let error = sso_error(json!(["direct", "nodes", 0]));
        inbox(&[Value::Null], [error])
    };
    world
        .on("Inbox", inbox(&[pr("acme/api", 1), pr("beta/web", 2)], []))
        .on("Repos", repos(&["acme/api", "beta/web"]))
        .on("Orgs", orgs(&["acme", "beta"], []));
    world.run().unwrap();

    world.on("Inbox", blocked_queue()).on("Orgs", blocked_org());
    world.after(120).run_error();
    assert_eq!(world.queued(), [1, 2]);
    let beta_is = |status: &str| ("beta".to_owned(), status.to_owned());
    assert_eq!(world.orgs()[1], beta_is("sso"));

    world.on("Inbox", blocked_queue()).on("Orgs", blocked_org());
    world.after(120).run().unwrap();
    assert_eq!(world.queued(), [2]);

    world
        .on("Inbox", inbox(&[pr("beta/web", 2)], []))
        .on("Orgs", orgs(&["acme", "beta"], []));
    world.after(120).run().unwrap();
    assert_eq!(world.orgs()[1], beta_is("ok"));

    world.operations();
    world.on("Inbox", inbox(&[], []));
    world.after(120).run().unwrap();
    assert_eq!(world.operations(), ["Inbox"]);
}

#[test]
fn an_org_that_restricts_oauth_apps_is_denied() {
    let world = World::new();
    let error = json!({
        "type": "FORBIDDEN", "extensions": {"saml_failure": false},
        "path": ["viewer", "access", "nodes", 0, "repositories", "nodes", 0],
        "message": "Although you appear to have the correct authorization credentials, the `beta` organization has enabled OAuth App access restrictions",
    });
    world
        .on("Inbox", inbox(&[], []))
        .on("Repos", repos(&[]))
        .on("Orgs", orgs(&["beta"], [error]));
    world.run().unwrap();
    assert_eq!(world.orgs(), [("beta".into(), "denied".into())]);
}

#[test]
fn targeted_syncs_refresh_one_repo_and_one_pr() {
    let world = World::new();
    world.on_all(&[pr("acme/api", 1)]).run().unwrap();

    let node =
        json!({"__typename": "Repository", "pullRequests": page(&[pr("acme/api", 2)], None)});
    world.on("RepoPrs", answer(json!({"node": node}), []));
    world
        .after(60)
        .sync(|sync| sync.sync_repo("R_acme/api"))
        .unwrap();
    let queued = world.queued();
    assert_eq!(
        queued, [0; 0],
        "the closed PR is gone, along with its reason"
    );

    let node = json!({"__typename": "PullRequest", "body": "Why"});
    world.on("PrDetail", answer(json!({"node": node}), []));
    world.sync(|sync| sync.sync_pr("PR_2")).unwrap();

    let gone = json!({"type": "NOT_FOUND", "path": ["node"], "message": "Could not resolve"});
    world.on("PrDetail", answer(json!({"node": null}), [gone]));
    let error = world.sync(|sync| sync.sync_pr("PR_2")).unwrap_err();
    assert_eq!(error.to_string(), "Could not resolve");

    let unknown = world.sync(|sync| sync.sync_repo("R_nope")).unwrap_err();
    assert!(unknown.to_string().contains("R_nope"));
}

#[test]
fn a_run_stops_at_its_deadline() {
    let world = World::new();
    world.time_left.set(Duration::ZERO);
    assert!(world.run_error().contains("ran out of time"));
    assert_eq!(world.operations(), [""; 0]);
}
