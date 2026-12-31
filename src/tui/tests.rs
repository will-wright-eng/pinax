use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use serde_json::{Value, json};

use super::app::{App, Effect};
use super::draw;
use crate::store::{BoardRow, PrRow, Scope};

const NOW: i64 = 1_798_600_000;
const HOUR: i64 = 60 * 60;

fn row(name: &str, review: i64) -> BoardRow {
    BoardRow {
        id: format!("R_{name}"),
        name: name.into(),
        review,
        mine: 0,
        open_prs: Some(1),
        ci_state: Some("SUCCESS".into()),
        pushed_at: Some(NOW - HOUR),
        fetched_at: NOW,
    }
}

fn rows(names: &[&str]) -> Vec<BoardRow> {
    names.iter().map(|name| row(name, 0)).collect()
}

fn app(names: &[&str]) -> App {
    let mut app = App::new(90);
    app.board.load(rows(names));
    app.synced_at = Some(NOW - 40);
    app.repos_synced_at = Some(NOW - 40);
    app
}

fn pr(number: i64, title: &str) -> PrRow {
    PrRow {
        id: format!("PR_{number}"),
        reason: None,
        teams: None,
        name: "acme/api".into(),
        number,
        ci_state: Some("SUCCESS".into()),
        updated_at: NOW - 2 * HOUR,
        author: Some("alice".into()),
        title: title.into(),
        fetched_at: NOW,
        url: format!("https://github.com/acme/api/pull/{number}"),
        is_draft: false,
        additions: 5,
        deletions: 3,
        review_decision: None,
    }
}

/// An app showing the PRs of acme/api.
fn repo_app(prs: Vec<PrRow>) -> App {
    let mut app = app(&["acme/api"]);
    assert_eq!(press(&mut app, KeyCode::Enter), Some(Effect::Load));
    let view = app.repo.as_mut().unwrap();
    view.prs.load(prs);
    view.synced_at = Some(NOW - 4);
    app
}

/// An app showing one PR, with `detail` merged into an otherwise empty answer.
fn pr_app(row: PrRow, detail: Value) -> App {
    let mut app = repo_app(vec![row]);
    assert_eq!(press(&mut app, KeyCode::Enter), Some(Effect::Load));
    let mut node = json!({
        "__typename": "PullRequest", "state": "OPEN", "body": "",
        "latestReviews": {"totalCount": 0, "nodes": []},
        "reviewThreads": {"totalCount": 0, "nodes": []},
        "files": {"totalCount": 0, "nodes": []},
        "statusCheckRollup": null,
    });
    for (key, value) in detail.as_object().unwrap() {
        node[key] = value.clone();
    }
    let view = app.pr.as_mut().unwrap();
    view.detail = Some(serde_json::from_value(node).unwrap());
    view.synced_at = Some(NOW - 4);
    app
}

fn press(app: &mut App, code: KeyCode) -> Option<Effect> {
    app.update(&Event::Key(KeyEvent::from(code)))
}

fn type_keys(app: &mut App, keys: &str) {
    for key in keys.chars() {
        assert_eq!(press(app, KeyCode::Char(key)), None);
    }
}

fn selected(app: &App) -> &str {
    &app.board.selected().unwrap().name
}

fn visible(app: &App) -> Vec<&str> {
    app.board.visible().map(|row| &*row.name).collect()
}

/// Everything above the hint bar, which `hints` covers.
fn screen(app: &mut App, width: u16, height: u16) -> String {
    let mut lines = full_screen(app, width, height + 1);
    let above = lines.trim_end_matches('\n').rfind('\n').unwrap() + 1;
    lines.truncate(above);
    lines
}

fn hints(app: &mut App, width: u16) -> String {
    full_screen(app, width, 6)
        .lines()
        .last()
        .unwrap()
        .to_owned()
}

fn full_screen(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| draw::draw(frame, app, NOW)).unwrap();
    let cells = terminal.backend().buffer().content().chunks(width.into());
    let lines = cells.map(|line| line.iter().map(|cell| cell.symbol()).collect::<String>());
    lines.map(|line| format!("{}\n", line.trim_end())).collect()
}

#[test]
fn the_board_looks_like_the_design() {
    let mut app = App::new(90);
    app.board.load(vec![
        BoardRow {
            mine: 1,
            open_prs: Some(12),
            ci_state: Some("FAILURE".into()),
            pushed_at: Some(NOW - 2 * HOUR),
            ..row("acme/api", 3)
        },
        BoardRow {
            open_prs: Some(7),
            pushed_at: Some(NOW - 5 * HOUR),
            ..row("acme/web", 1)
        },
        BoardRow {
            pushed_at: Some(NOW - 72 * HOUR),
            ..row("you/dotfiles", 0)
        },
    ]);
    app.synced_at = Some(NOW - 40);
    app.repos_synced_at = Some(NOW - 40);
    app.warnings = vec!["beta: SSO authorization needed".into()];

    assert_eq!(
        full_screen(&mut app, 72, 8),
        " Board │ Queue  Personal  active 90d                     synced 40s ago
 REPO          REVIEW  MINE  OPEN  CI  PUSHED
▸acme/api           3     1    12  ✗   2h
 acme/web           1     0     7  ✓   5h
 you/dotfiles       0     0     1  ✓   3d

 ⚠ beta: SSO authorization needed
 Enter open  / search  Tab queue  a all repos  b browser  ? help  q quit
"
    );
}

#[test]
fn numbers_stay_readable_in_a_narrow_window() {
    let mut app = app(&["a-long-organization/a-long-repository"]);
    let screen = screen(&mut app, 46, 3);
    let table: Vec<_> = screen.lines().skip(1).collect();
    assert_eq!(
        table,
        [
            " REPO           REVIEW  MINE  OPEN  CI  PUSHED",
            "▸a-long-organi       0     0     1  ✓   1h",
        ]
    );
}

#[test]
fn moves_within_the_list() {
    let mut app = app(&["a/1", "a/2", "a/3"]);
    assert_eq!(selected(&app), "a/1");
    type_keys(&mut app, "jj");
    assert_eq!(selected(&app), "a/3");
    press(&mut app, KeyCode::Down);
    assert_eq!(selected(&app), "a/3");
    type_keys(&mut app, "k");
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Up);
    assert_eq!(selected(&app), "a/1");
}

#[test]
fn the_cursor_stays_on_its_repo_when_data_changes() {
    let mut app = app(&["a/1", "a/2", "a/3"]);
    type_keys(&mut app, "j");
    app.board.load(rows(&["a/3", "a/new", "a/1", "a/2"]));
    assert_eq!(selected(&app), "a/2");

    app.board.load(rows(&["a/3", "a/new", "a/1"]));
    assert_eq!(selected(&app), "a/1");
    app.board.load(vec![]);
    assert!(app.board.selected().is_none());
    app.board.load(rows(&["a/3", "a/1"]));
    assert_eq!(selected(&app), "a/1");
}

#[test]
fn search_narrows_the_board() {
    let mut app = app(&["acme/api", "acme/web", "you/jq-book"]);
    type_keys(&mut app, "j/");
    type_keys(&mut app, "ACME");
    assert_eq!(visible(&app), ["acme/api", "acme/web"]);
    assert_eq!(selected(&app), "acme/web");
    assert!(screen(&mut app, 60, 5).starts_with(" Board │ Queue  Personal  /ACME "));

    press(&mut app, KeyCode::Up);
    assert_eq!(press(&mut app, KeyCode::Enter), None);
    assert_eq!(selected(&app), "acme/api");
    type_keys(&mut app, "j");
    assert_eq!(selected(&app), "acme/web");

    press(&mut app, KeyCode::Esc);
    assert_eq!(visible(&app).len(), 3);
    assert_eq!(selected(&app), "acme/web");

    type_keys(&mut app, "/jq-b");
    assert_eq!(visible(&app), ["you/jq-book"]);
    type_keys(&mut app, "x");
    press(&mut app, KeyCode::Enter);
    assert_eq!(press(&mut app, KeyCode::Char('b')), None);
    assert_eq!(press(&mut app, KeyCode::Enter), None);
    press(&mut app, KeyCode::Esc);
    assert_eq!(selected(&app), "you/jq-book");
}

#[test]
fn drills_in_and_back_out() {
    let mut app = app(&["acme/api", "acme/web"]);
    assert_eq!(app.target(), None);
    type_keys(&mut app, "j");
    assert_eq!(press(&mut app, KeyCode::Enter), Some(Effect::Load));
    let target = ["--repo".into(), "R_acme/web".into()];
    assert_eq!(app.target(), Some((target, None)));
    assert_eq!(
        press(&mut app, KeyCode::Enter),
        None,
        "there are no PRs yet"
    );

    let view = app.repo.as_mut().unwrap();
    view.prs.load(vec![pr(1, "One"), pr(2, "Two")]);
    view.synced_at = Some(NOW);
    type_keys(&mut app, "j");
    assert_eq!(press(&mut app, KeyCode::Enter), Some(Effect::Load));
    assert_eq!(app.target(), Some((["--pr".into(), "PR_2".into()], None)));

    assert_eq!(press(&mut app, KeyCode::Esc), Some(Effect::Load));
    assert_eq!(app.repo.as_ref().unwrap().prs.selected().unwrap().number, 2);
    assert_eq!(press(&mut app, KeyCode::Esc), Some(Effect::Load));
    assert!(app.repo.is_none());
    assert_eq!(selected(&app), "acme/web");
    assert_eq!(press(&mut app, KeyCode::Esc), None);
}

#[test]
fn searches_a_repos_prs_and_escapes_in_two_steps() {
    let mut app = repo_app(vec![pr(1, "Fix login"), pr(2, "Add quota")]);
    type_keys(&mut app, "/quo");
    let shown = screen(&mut app, 90, 5);
    assert!(shown.starts_with(" acme/api  2 open PRs  /quo "));
    assert!(shown.contains("Add quota") && !shown.contains("Fix login"));
    assert_eq!(press(&mut app, KeyCode::Esc), None);
    assert_eq!(app.repo.as_ref().unwrap().prs.visible().count(), 2);
    assert_eq!(press(&mut app, KeyCode::Esc), Some(Effect::Load));
}

#[test]
fn a_repo_lists_what_helps_you_choose() {
    let mut app = repo_app(vec![
        PrRow {
            reason: Some("team".into()),
            ci_state: Some("FAILURE".into()),
            review_decision: Some("CHANGES_REQUESTED".into()),
            additions: 1_234,
            ..pr(123, "Fix the login flow")
        },
        PrRow {
            is_draft: true,
            author: None,
            ci_state: None,
            ..pr(7, "Try a new cache")
        },
    ]);
    assert_eq!(
        screen(&mut app, 86, 4),
        " acme/api  2 open PRs                                                   synced 4s ago
 PR    REASON    CI  REVIEW      LINES  UPDATED  AUTHOR  TITLE
▸#123  VIA TEAM  ✗   changes  +1234 −3  2h       alice   Fix the login flow
 #7                              +5 −3  2h       ghost   draft Try a new cache
"
    );
}

fn queue_app() -> App {
    let queued = |reason: &str, number, title: &str| PrRow {
        reason: Some(reason.into()),
        ..pr(number, title)
    };
    let mut app = app(&["acme/api", "you/dotfiles"]);
    app.queue.load(vec![
        queued("direct", 123, "Fix the login flow"),
        PrRow {
            name: "you/dotfiles".into(),
            url: "https://github.com/you/dotfiles/pull/7".into(),
            ..queued("direct", 7, "Tidy up")
        },
        PrRow {
            teams: Some(json!(["acme/core", "other/web"])),
            ..queued("team", 45, "Add a quota")
        },
        queued("mine", 50, "Drop the old API"),
    ]);
    assert_eq!(press(&mut app, KeyCode::Tab), None);
    app
}

#[test]
fn the_queue_groups_prs_by_reason_and_names_teams() {
    let mut app = queue_app();
    assert_eq!(
        screen(&mut app, 110, 9),
        " Board │ Queue 3  Personal  3 to review  1 mine                                                synced 40s ago
 REASON    PR              CI  REVIEW  LINES  UPDATED  AUTHOR  TITLE
▸DIRECT    acme/api#123    ✓           +5 −3  2h       alice   Fix the login flow
 DIRECT    you/dotfiles#7  ✓           +5 −3  2h       alice   Tidy up

 VIA TEAM  acme/api#45     ✓           +5 −3  2h       alice   (core, other/web) Add a quota

 MINE      acme/api#50     ✓           +5 −3  2h       alice   Drop the old API

"
    );
}

#[test]
fn a_narrow_window_keeps_room_for_titles() {
    let long = "A title that is quite a bit longer than the room there is for it";
    let mut app = queue_app();
    app.queue.load(vec![PrRow {
        reason: Some("rereview".into()),
        review_decision: Some("REVIEW_REQUIRED".into()),
        author: Some("a-long-login".into()),
        ..pr(123, long)
    }]);
    let mut lines = |width| {
        let screen = screen(&mut app, width, 3);
        let table: Vec<_> = screen.lines().skip(1).map(str::to_owned).collect();
        table
    };
    for (width, columns) in [
        (
            106,
            "PR            CI  REVIEW    LINES  UPDATED  AUTHOR        TITLE",
        ),
        (
            105,
            "PR       CI  REVIEW    LINES  UPDATED  AUTHOR        TITLE",
        ),
        (100, "PR       CI  LINES  UPDATED  AUTHOR        TITLE"),
        (90, "PR       CI  UPDATED  AUTHOR        TITLE"),
    ] {
        let header = &lines(width)[0];
        assert!(
            header.ends_with(&format!("REASON     {columns}")),
            "{width}: {header}"
        );
    }
    assert_eq!(
        lines(70),
        [
            " REASON     PR       CI  UPDATED  TITLE",
            "▸RE-REVIEW  api#123  ✓   2h       A title that is quite a bit longer t",
        ]
    );
}

#[test]
fn tab_switches_views_and_keeps_the_search() {
    let mut app = queue_app();
    type_keys(&mut app, "/you/");
    assert_eq!(app.queue.visible().count(), 1);
    press(&mut app, KeyCode::Tab);
    assert_eq!(visible(&app), ["you/dotfiles"]);
    type_keys(&mut app, "k");
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.queue.visible().count(), 4);
    assert_eq!(app.queue.selected().unwrap().number, 7);
}

#[test]
fn a_queued_pr_opens_directly_and_goes_back_to_the_queue() {
    let mut app = queue_app();
    type_keys(&mut app, "j");
    let url = "https://github.com/you/dotfiles/pull/7".to_owned();
    assert_eq!(press(&mut app, KeyCode::Char('b')), Some(Effect::Open(url)));
    assert_eq!(app.target(), None);

    assert_eq!(press(&mut app, KeyCode::Enter), Some(Effect::Load));
    assert_eq!(app.target(), Some((["--pr".into(), "PR_7".into()], None)));
    assert!(screen(&mut app, 80, 6).starts_with(" you/dotfiles#7  Tidy up"));
    press(&mut app, KeyCode::Tab);
    assert_eq!(press(&mut app, KeyCode::Esc), Some(Effect::Load));
    assert!(screen(&mut app, 80, 6).starts_with(" Board │ Queue 3  Personal  3 to review"));
}

#[test]
fn an_empty_queue_says_so_next_to_any_warning() {
    let mut app = queue_app();
    app.queue.load(vec![]);
    app.warnings = vec!["beta: SSO authorization needed".into()];
    let shown = screen(&mut app, 80, 6);
    assert!(shown.contains("\n No PRs are waiting for you\n"));
    assert!(shown.ends_with(" ⚠ beta: SSO authorization needed\n"));
}

#[test]
fn a_pr_shows_everything_the_design_lists() {
    let ago = |hours: i64| {
        jiff::Timestamp::from_second(NOW - hours * HOUR)
            .unwrap()
            .to_string()
    };
    let user = |login: &str| json!({"__typename": "User", "login": login});
    let comment =
        |login: &str, body: &str| json!({"author": user(login), "body": body, "createdAt": ago(1)});
    let run = |name: &str, status: &str, conclusion: Option<&str>| json!({"__typename": "CheckRun", "name": name, "status": status, "conclusion": conclusion});
    let detail = json!({
        "body": "Closes **#9**.\n\n<!-- template -->",
        "latestReviews": {"totalCount": 2, "nodes": [
            {"state": "APPROVED", "submittedAt": ago(3), "author": user("bob"), "body": ""},
            {"state": "CHANGES_REQUESTED", "submittedAt": ago(1), "author": null, "body": "Needs a test"},
        ]},
        "reviewThreads": {"totalCount": 120, "nodes": [
            {"isResolved": true, "isOutdated": false, "path": "src/done.rs", "line": 1,
             "comments": {"totalCount": 1, "nodes": [comment("bob", "Resolved")]}},
            {"isResolved": false, "isOutdated": true, "path": "src/login.rs", "line": 42,
             "comments": {"totalCount": 14, "nodes": [comment("carol", "Is this safe when the token has already expired?")]}},
        ]},
        "statusCheckRollup": {"state": "FAILURE", "contexts": {"totalCount": 5, "nodes": [
            run("lint", "COMPLETED", Some("SUCCESS")),
            run("deploy", "IN_PROGRESS", None),
            run("docs", "COMPLETED", Some("SKIPPED")),
            run("build", "COMPLETED", Some("TIMED_OUT")),
            {"__typename": "StatusContext", "context": "ci/legacy", "state": "ERROR"},
        ]}},
        "files": {"totalCount": 120, "nodes": [
            {"path": "src/login.rs", "additions": 120, "deletions": 4, "changeType": "MODIFIED"},
            {"path": "tests/login.rs", "additions": 10, "deletions": 0, "changeType": "ADDED"},
        ]},
    });
    let row = PrRow {
        reason: Some("direct".into()),
        review_decision: Some("REVIEW_REQUIRED".into()),
        ..pr(123, "Fix the login flow")
    };
    assert_eq!(
        screen(&mut pr_app(row, detail), 70, 35),
        " acme/api#123  Fix the login flow                       synced 4s ago
 alice  DIRECT  CI ✓  review required  +5 −3  updated 2h ago

 Description
 Closes #9.

 Reviews  2
 ✓ approved  bob  3h ago
 ✗ requested changes  ghost  1h ago
   Needs a test

 Unresolved threads  1 in the last 2 of 120, press `b` for the rest
 src/login.rs:42  outdated
   carol  1h ago
     Is this safe when the token has already expired?
   1 of 14, press `b` for the rest

 Checks  5
 ✗ build  timed out
 ✗ ci/legacy
 • deploy  pending
 ✓ lint
 - docs  skipped

 Files  2 of 120, press `b` for the rest
   +120     −4  src/login.rs
    +10     −0  tests/login.rs  added








"
    );
}

#[test]
fn wrapped_text_keeps_its_indent_and_scrolling_stops_at_the_end() {
    let body = "word ".repeat(30);
    let detail = json!({"body": "Top", "latestReviews": {"totalCount": 1, "nodes": [
        {"state": "COMMENTED", "submittedAt": null, "author": null, "body": body},
    ]}});
    let mut app = pr_app(pr(1, "Wrap"), detail);
    let wrapped = screen(&mut app, 40, 14);
    assert!(wrapped.contains("\n • commented  ghost\n   word word"));
    assert_eq!(wrapped.matches("\n   word").count(), 5);

    press(&mut app, KeyCode::PageDown);
    let below = screen(&mut app, 40, 14);
    assert!(!below.contains(" Top") && below.ends_with(" Files  0\n"));
    let end = app.pr.as_ref().unwrap().scroll;
    type_keys(&mut app, "jjjj");
    screen(&mut app, 40, 14);
    assert_eq!(app.pr.as_ref().unwrap().scroll, end);
    type_keys(&mut app, "k");
    assert_eq!(app.pr.as_ref().unwrap().scroll, end - 1);
    press(&mut app, KeyCode::PageUp);
    assert_eq!(app.pr.as_ref().unwrap().scroll, 0);
}

#[test]
fn enter_shows_the_collapsed_parts_of_a_pr() {
    let body = "Bumps x.\n\n<details>\n<summary>Notes</summary>\n\nHidden\n\n</details>";
    let mut app = pr_app(pr(1, "Bump"), json!({"body": body}));
    let collapsed = screen(&mut app, 60, 12);
    assert!(collapsed.contains("Enter shows the ▸ parts\n Bumps x.\n\n ▸ Notes\n"));
    assert!(!collapsed.contains("Hidden"));
    assert_eq!(press(&mut app, KeyCode::Enter), None);
    assert!(screen(&mut app, 60, 12).contains("Hidden"));
}

#[test]
fn a_merged_pr_says_so() {
    let mut app = pr_app(pr(1, "Done"), json!({"state": "MERGED"}));
    assert!(screen(&mut app, 60, 6).contains("\n MERGED  alice "));
}

#[test]
fn a_pr_without_details_says_what_is_going_on() {
    let mut app = repo_app(vec![pr(1, "New")]);
    press(&mut app, KeyCode::Enter);
    app.is_syncing = true;
    let loading = screen(&mut app, 60, 6);
    assert!(loading.contains("syncing…") && loading.contains("\n Loading…\n"));

    app.is_syncing = false;
    app.sync_error = Some("can't reach GitHub".into());
    let failed = screen(&mut app, 60, 6);
    assert!(failed.contains("\n No details yet\n"));
    assert!(failed.ends_with(" ⚠ can't reach GitHub\n"));
}

#[test]
fn escape_sequences_never_reach_the_terminal() {
    let evil = "\u{1b}[2J\u{9b}31mx";
    let detail = json!({"body": evil, "files": {"totalCount": 1, "nodes": [
        {"path": evil, "additions": 1, "deletions": 1, "changeType": "ADDED"},
    ]}});
    let mut app = pr_app(pr(1, evil), detail);
    let shown = screen(&mut app, 60, 20);
    assert_eq!(shown.matches("[2J31mx").count(), 3);
    assert!(!shown.replace('\n', "").contains(char::is_control));
}

#[test]
fn b_opens_what_is_selected() {
    let mut app = app(&["acme/api", "acme/web"]);
    let open = |url: &str| Some(Effect::Open(url.into()));
    type_keys(&mut app, "j");
    let b = KeyCode::Char('b');
    assert_eq!(press(&mut app, b), open("https://github.com/acme/web"));

    let mut app = pr_app(pr(5, "Five"), json!({}));
    let url = "https://github.com/acme/api/pull/5";
    assert_eq!(press(&mut app, b), open(url));
    press(&mut app, KeyCode::Esc);
    assert_eq!(press(&mut app, b), open(url));
}

#[test]
fn quits_from_anywhere_with_ctrl_c() {
    let mut app = app(&["acme/api"]);
    assert_eq!(press(&mut app, KeyCode::Char('q')), Some(Effect::Quit));
    type_keys(&mut app, "/q");
    let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(app.update(&Event::Key(ctrl_c)), Some(Effect::Quit));
}

#[test]
fn help_lists_the_keys_until_the_next_one() {
    let mut app = app(&["acme/api"]);
    type_keys(&mut app, "?");
    assert!(screen(&mut app, 70, 12).contains("│ b          Open in browser"));
    type_keys(&mut app, "q");
    assert!(!screen(&mut app, 70, 12).contains("Open in browser"));
}

#[test]
fn hints_follow_what_is_on_screen() {
    let mut app = queue_app();
    let queue = " Enter open  / search  Tab board  a all repos  b browser  ? help  q quit";
    assert_eq!(hints(&mut app, 80), queue);
    press(&mut app, KeyCode::Tab);
    assert_eq!(hints(&mut app, 80), queue.replace("board", "queue"));

    type_keys(&mut app, "/acme");
    assert_eq!(
        hints(&mut app, 80),
        " type to filter  Enter keep  Esc clear"
    );
    press(&mut app, KeyCode::Enter);
    assert!(hints(&mut app, 80).contains("/ search  Esc clear  Tab queue"));

    let mut app = repo_app(vec![pr(1, "One")]);
    let repo = " Enter open  / search  Esc back  b browser  ? help  q quit";
    assert_eq!(hints(&mut app, 80), repo);
    type_keys(&mut app, "/x");
    press(&mut app, KeyCode::Enter);
    let no_match = " / search  Esc clear  ? help  q quit";
    assert_eq!(hints(&mut app, 80), no_match);

    let mut app = pr_app(pr(1, "Plain"), json!({}));
    let plain = " j/k scroll  PgDn page  Esc back  b browser  ? help  q quit";
    assert_eq!(hints(&mut app, 80), plain);
    let body = "<details><summary>Notes</summary>Hidden</details>";
    let review = json!({"state": "COMMENTED", "submittedAt": null, "author": null, "body": body});
    for detail in [
        json!({"body": body}),
        json!({"latestReviews": {"totalCount": 1, "nodes": [review]}}),
    ] {
        let mut app = pr_app(pr(1, "Collapsed"), detail);
        assert!(hints(&mut app, 80).contains("PgDn page  Enter toggle ▸  Esc back"));
    }

    assert_eq!(hints(&mut App::new(90), 80), " ? help  q quit");
}

#[test]
fn a_narrow_window_keeps_the_help_hint() {
    let mut app = app(&["acme/api"]);
    for (width, expected) in [
        (58, " Enter open  / search  Tab queue  ? help  q quit"),
        (30, " Enter open  ? help  q quit"),
        (10, " ? help"),
    ] {
        assert_eq!(hints(&mut app, width), expected);
    }
}

#[test]
fn help_puts_the_keys_that_work_here_first() {
    let mut app = pr_app(pr(1, "One"), json!({}));
    type_keys(&mut app, "?");
    let shown = screen(&mut app, 80, 24);
    let (here, elsewhere) = shown.split_once("Elsewhere").unwrap();
    assert!(here.contains("Scroll a PR by a page") && here.contains("Go back"));
    assert!(elsewhere.contains("Switch to the board") && elsewhere.contains("Search the list"));
}

#[test]
fn empty_lists_say_why() {
    let mut board = app(&["acme/api"]);
    type_keys(&mut board, "/foo");
    let no_matches = "\n No matches for \"foo\", Esc to clear\n";
    assert!(screen(&mut board, 80, 5).contains(no_matches));
    press(&mut board, KeyCode::Tab);
    assert!(screen(&mut board, 80, 5).contains("\n No PRs are waiting for you\n"));

    let mut queue = queue_app();
    type_keys(&mut queue, "/foo");
    assert!(screen(&mut queue, 80, 5).contains(no_matches));

    let mut repo = repo_app(vec![]);
    let shown = screen(&mut repo, 80, 5);
    assert!(shown.contains("0 open PRs") && shown.contains("\n No open PRs\n"));
    repo.repo.as_mut().unwrap().synced_at = None;
    assert!(screen(&mut repo, 80, 5).contains("\n Couldn't load the PRs\n"));
    repo.is_syncing = true;
    let shown = screen(&mut repo, 80, 5);
    assert!(shown.contains("\n Loading…\n") && !shown.contains("0 open PRs"));

    let mut idle = app(&[]);
    idle.synced_at = None;
    assert!(screen(&mut idle, 80, 5).contains("Press a for all repos"));
    assert_eq!(press(&mut idle, KeyCode::Char('a')), Some(Effect::Load));
    idle.synced_at = Some(NOW);
    assert!(screen(&mut idle, 80, 5).contains("\n No repos were pushed to in the last 90 days\n"));

    idle.repos_synced_at = None;
    assert!(screen(&mut idle, 80, 5).contains("\n Repos haven't synced yet\n"));
    idle.is_syncing = true;
    assert!(screen(&mut idle, 80, 5).contains("\n Loading…\n"));
}

#[test]
fn the_board_is_only_as_fresh_as_its_oldest_data() {
    let mut app = app(&["acme/api"]);
    app.repos_synced_at = Some(NOW - 9 * 60);
    assert!(screen(&mut app, 80, 5).contains("synced 9m ago"));
    press(&mut app, KeyCode::Tab);
    assert!(screen(&mut app, 80, 5).contains("synced 40s ago"));

    app.repos_synced_at = None;
    press(&mut app, KeyCode::Tab);
    assert!(screen(&mut app, 80, 5).contains("never synced"));
}

#[test]
fn explains_itself_without_data() {
    let mut app = App::new(90);
    assert!(screen(&mut app, 60, 4).starts_with(" Syncing with GitHub"));

    app.sync_error = Some("`gh` has no token".into());
    let failed = screen(&mut app, 80, 4);
    assert!(failed.starts_with(" The first sync failed."));
    assert!(failed.ends_with("\n ⚠ `gh` has no token\n"));

    app.is_outdated = true;
    assert!(screen(&mut app, 80, 4).starts_with(" pinax was updated"));
}

#[test]
fn a_sync_error_shows_once() {
    let mut app = app(&["acme/api"]);
    app.warnings = vec!["queue: offline".into()];
    app.sync_error = Some("queue: offline; repos: offline".into());
    assert_eq!(screen(&mut app, 60, 6).matches('⚠').count(), 1);
    app.warnings.clear();
    assert!(screen(&mut app, 60, 6).ends_with(" ⚠ queue: offline; repos: offline\n"));
}

#[test]
fn scope_follows_tabs_and_leaves_search_intact() {
    let mut app = app(&["you/api"]);
    type_keys(&mut app, "/a");
    assert_eq!(app.scope, Scope::Personal);
    press(&mut app, KeyCode::Enter);
    assert_eq!(press(&mut app, KeyCode::Char('a')), Some(Effect::Load));
    assert_eq!(app.scope, Scope::All);
    press(&mut app, KeyCode::Tab);
    assert!(screen(&mut app, 80, 5).contains("All repos  /a"));
    assert!(hints(&mut app, 80).contains("a personal"));
    assert_eq!(press(&mut app, KeyCode::Char('a')), Some(Effect::Load));
    assert_eq!(app.scope, Scope::Personal);
    assert_eq!(app.queue.search.value(), "a");
}
