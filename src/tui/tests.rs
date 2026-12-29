use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

use super::app::{App, Effect};
use super::board;
use crate::store::BoardRow;

const NOW: i64 = 1_000_000;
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

fn app(names: &[&str]) -> App {
    let mut app = App::new(90);
    app.load(rows(names), Some(NOW - 40), vec![]);
    app
}

fn rows(names: &[&str]) -> Vec<BoardRow> {
    names.iter().map(|name| row(name, 0)).collect()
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
    let at = app.table.selected().unwrap();
    &app.visible().nth(at).unwrap().name
}

fn visible(app: &App) -> Vec<&str> {
    app.visible().map(|row| &*row.name).collect()
}

fn screen(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| board::draw(frame, app, NOW)).unwrap();
    let cells = terminal.backend().buffer().content().chunks(width.into());
    let lines = cells.map(|line| line.iter().map(|cell| cell.symbol()).collect::<String>());
    lines.map(|line| format!("{}\n", line.trim_end())).collect()
}

#[test]
fn looks_like_the_design() {
    let mut app = App::new(90);
    let rows = vec![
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
    ];
    let warnings = vec!["beta: SSO authorization needed".into()];
    app.load(rows, Some(NOW - 40), warnings);

    assert_eq!(
        screen(&mut app, 72, 7),
        " non-archived  no forks  active 90d                      synced 40s ago
 REPO          REVIEW  MINE  OPEN  CI  PUSHED
▸acme/api           3     1    12  ✗   2h
 acme/web           1     0     7  ✓   5h
 you/dotfiles       0     0     1  ✓   3d

 ⚠ beta: SSO authorization needed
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
    app.load(rows(&["a/3", "a/new", "a/1", "a/2"]), Some(NOW), vec![]);
    assert_eq!(selected(&app), "a/2");

    app.load(rows(&["a/3", "a/new", "a/1"]), Some(NOW), vec![]);
    assert_eq!(selected(&app), "a/1");
    app.load(vec![], Some(NOW), vec![]);
    assert_eq!(app.table.selected(), None);
    app.load(rows(&["a/1"]), Some(NOW), vec![]);
    assert_eq!(selected(&app), "a/1");
}

#[test]
fn search_narrows_the_board() {
    let mut app = app(&["acme/api", "acme/web", "you/jq-book"]);
    type_keys(&mut app, "j/");
    type_keys(&mut app, "ACME");
    assert_eq!(visible(&app), ["acme/api", "acme/web"]);
    assert_eq!(selected(&app), "acme/web");
    assert!(screen(&mut app, 60, 5).starts_with(" non-archived  no forks  active 90d  /ACME "));

    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Enter);
    assert_eq!(selected(&app), "acme/api");
    type_keys(&mut app, "j");
    assert_eq!(selected(&app), "acme/web");

    press(&mut app, KeyCode::Esc);
    assert_eq!(visible(&app).len(), 3);
    assert_eq!(selected(&app), "acme/web");

    type_keys(&mut app, "/jq-b");
    assert_eq!(visible(&app), ["you/jq-book"]);
    type_keys(&mut app, "x");
    assert_eq!(app.table.selected(), None);
    press(&mut app, KeyCode::Enter);
    assert_eq!(press(&mut app, KeyCode::Char('b')), None);
    press(&mut app, KeyCode::Esc);
    assert_eq!(selected(&app), "you/jq-book");
}

#[test]
fn b_opens_the_selected_repo() {
    let mut app = app(&["acme/api", "acme/web"]);
    type_keys(&mut app, "j");
    let url = "https://github.com/acme/web".to_owned();
    assert_eq!(press(&mut app, KeyCode::Char('b')), Some(Effect::Open(url)));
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
    assert!(screen(&mut app, 60, 12).contains("│ b        Open in browser  │"));
    type_keys(&mut app, "q");
    assert!(!screen(&mut app, 60, 12).contains("Open in browser"));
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
fn a_sync_error_shows_once_and_goes_away_with_new_data() {
    let mut app = app(&["acme/api"]);
    app.warnings = vec!["queue: offline".into()];
    app.sync_error = Some("queue: offline; repos: offline".into());
    assert_eq!(screen(&mut app, 60, 6).matches('⚠').count(), 1);

    app.warnings.clear();
    assert!(screen(&mut app, 60, 6).ends_with(" ⚠ queue: offline; repos: offline\n"));
    app.load(rows(&["acme/api"]), Some(NOW), vec![]);
    assert!(!screen(&mut app, 60, 6).contains('⚠'));
}
