use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, HighlightSpacing, Paragraph, Row, Table, TableState};
use tui_input::Input;

use super::app::App;
use super::{board, pr, repo};
use crate::list::{ci_mark, synced};

const KEYS: [(&str, &str); 8] = [
    ("j k ↓ ↑", "Move"),
    ("Enter", "Drill in, or show a PR's ▸ parts"),
    ("Esc", "Go back, or clear the search"),
    ("PgUp PgDn", "Scroll a PR by a page"),
    ("/", "Search by name"),
    ("b", "Open in browser"),
    ("?", "Help"),
    ("q", "Quit"),
];

pub fn draw(frame: &mut Frame, app: &mut App, now: i64) {
    let warnings = warnings(app);
    let footer = Constraint::Length(warnings.len() as u16);
    let [body, footer] = Layout::vertical([Constraint::Fill(1), footer]).areas(frame.area());
    frame.render_widget(Paragraph::new(warnings), footer);

    let is_syncing = app.is_syncing;
    let freshness = |synced_at: Option<i64>| match (synced_at, is_syncing) {
        (None, true) => "syncing…".to_owned(),
        (Some(_), true) => format!("{}, syncing…", synced(synced_at, now)),
        (_, false) => synced(synced_at, now),
    };
    if app.is_outdated {
        let text = " pinax was updated while it was open. Press q, then start it again.";
        frame.render_widget(text, body);
    } else if let Some(view) = &mut app.pr {
        let freshness = freshness(view.synced_at);
        pr::draw(frame, body, view, &freshness, is_syncing, now);
    } else if let Some(view) = &mut app.repo {
        let freshness = freshness(view.synced_at);
        repo::draw(frame, body, view, &freshness, now);
    } else if app.board.rows.is_empty() && app.synced_at.is_none() {
        let text = match app.sync_error {
            None => " Syncing with GitHub for the first time…",
            Some(_) => " The first sync failed. Fix the problem below, then run `pinax sync`.",
        };
        frame.render_widget(text, body);
    } else {
        let freshness = freshness(app.synced_at);
        board::draw(
            frame,
            body,
            &mut app.board,
            app.active_days,
            &freshness,
            now,
        );
    }
    if app.shows_help {
        draw_help(frame);
    }
}

fn warnings(app: &App) -> Vec<Line<'static>> {
    let is_known = |error: &&String| app.warnings.iter().any(|known| error.contains(known));
    let sync_error = app.sync_error.iter().filter(|error| !is_known(error));
    let warnings = app.warnings.iter().chain(sync_error);
    warnings
        .map(|warning| Line::from(format!(" ⚠ {warning}")).yellow())
        .collect()
}

/// Draws a title with the data's age on the right, and returns the space below it.
pub fn draw_title(frame: &mut Frame, area: Rect, title: Line, freshness: &str) -> Rect {
    let age = Line::from(format!(" {freshness} ")).dim();
    let [top, rest] = Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
    let [left, right] =
        Layout::horizontal([Constraint::Fill(1), Constraint::Length(age.width() as u16)])
            .areas(top);
    frame.render_widget(title, left);
    frame.render_widget(age, right);
    rest
}

/// Adds the search to a list's title, with the cursor in it while typing.
pub fn draw_search(
    frame: &mut Frame,
    area: Rect,
    mut title: Line<'static>,
    search: &Input,
    is_typing: bool,
) -> Line<'static> {
    if is_typing {
        let cursor = title.width() + "  /".len() + search.visual_cursor();
        frame.set_cursor_position((area.x + cursor as u16, area.y));
    }
    if is_typing || !search.value().is_empty() {
        title.push_span(format!("  /{}", search.value()).bold());
    }
    title
}

/// Draws rows under a header, in columns just wide enough for what they hold.
pub fn draw_table<const N: usize>(
    frame: &mut Frame,
    area: Rect,
    state: &mut TableState,
    header: [Line<'static>; N],
    rows: Vec<[Line<'static>; N]>,
    shrinks: usize,
) {
    let widths = std::array::from_fn::<_, N, _>(|column| {
        let cells = rows.iter().map(|row| row[column].width());
        let width = cells.max().unwrap_or(0).max(header[column].width()) as u16;
        if column == shrinks {
            Constraint::Max(width)
        } else {
            Constraint::Length(width)
        }
    });
    let table = Table::new(rows.into_iter().map(Row::new), widths)
        .header(Row::new(header).dim())
        .column_spacing(2)
        .highlight_symbol("▸")
        .highlight_spacing(HighlightSpacing::Always)
        .row_highlight_style(Style::new().bold());
    frame.render_stateful_widget(table, area, state);
}

pub fn ci(state: Option<&str>) -> Line<'static> {
    let mark = ci_mark(state);
    let line = Line::from(mark.to_string());
    match mark {
        '✓' => line.green(),
        '✗' => line.red(),
        _ => line.yellow(),
    }
}

fn draw_help(frame: &mut Frame) {
    let lines: Vec<_> = KEYS
        .iter()
        .map(|(key, action)| Line::from(format!(" {key:<11}{action} ")))
        .collect();
    let width = lines.iter().map(Line::width).max().unwrap_or(0) as u16 + 2;
    let height = lines.len() as u16 + 2;
    let area = frame.area().centered(width.into(), height.into());
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(lines).block(Block::bordered().title(" Keys ")),
        area,
    );
}
