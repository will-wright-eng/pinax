use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, HighlightSpacing, Paragraph, Row, Table, TableState};
use tui_input::Input;

use super::app::{App, Place};
use super::{board, keys, pr, queue, repo};
use crate::list::{ci_mark, synced};
use crate::store::Scope;

pub fn draw(frame: &mut Frame, app: &mut App, now: i64) {
    let warnings = warnings(app);
    let [body, footer, hints] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(warnings.len() as u16),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    frame.render_widget(Paragraph::new(warnings), footer);
    frame.render_widget(keys::hints(app, hints.width), hints);

    let place = app.place();
    let mut tabs = tabs(app);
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
        repo::draw(frame, body, view, &freshness, is_syncing, now);
    } else if place == Place::Message {
        let text = match app.sync_error {
            None => " Syncing with GitHub for the first time…",
            Some(_) => " The first sync failed. Fix the problem below, then run `pinax sync`.",
        };
        frame.render_widget(text, body);
    } else if app.shows_queue {
        let freshness = freshness(app.synced_at);
        queue::draw(frame, body, &mut app.queue, tabs, &freshness, now);
    } else {
        let freshness = freshness(app.board_synced_at());
        if !app.board.is_searching() {
            let filter = format!("  active {}d", app.active_days);
            tabs.push_span(filter.dim());
        }
        let without_rows = match (app.repos_synced_at, is_syncing) {
            (Some(_), _) if app.scope == Scope::Personal => {
                "No personal repos or PRs to show. Press a for all repos.".to_owned()
            }
            (Some(_), _) => format!(
                "No repos were pushed to in the last {} days",
                app.active_days
            ),
            (None, true) => "Loading…".to_owned(),
            (None, false) => "Repos haven't synced yet".to_owned(),
        };
        board::draw(
            frame,
            body,
            &mut app.board,
            tabs,
            &without_rows,
            &freshness,
            now,
        );
    }
    if app.shows_help {
        draw_help(frame, app);
    }
}

/// Names both home views, with the current one in bold and how many PRs need your review.
fn tabs(app: &App) -> Line<'static> {
    let queue = match queue::to_review(&app.queue) {
        0 => "Queue".to_owned(),
        count => format!("Queue {count}"),
    };
    let (board, queue) = if app.shows_queue {
        ("Board".dim(), queue.bold())
    } else {
        ("Board".bold(), queue.dim())
    };
    let scope = match app.scope {
        Scope::Personal => "  Personal",
        Scope::All => "  All repos",
    };
    Line::from(vec![" ".into(), board, " │ ".dim(), queue, scope.cyan()])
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

/// Which column gives way in a narrow window, how much room it needs, and which other columns
/// disappear, in this order, to leave it that much.
pub struct Fit {
    pub column: usize,
    pub room: u16,
    pub drops: &'static [usize],
}

/// How wide each column has to be for what it holds.
pub fn widths<const N: usize>(header: &[Line; N], rows: &[[Line; N]]) -> [u16; N] {
    std::array::from_fn(|column| {
        let cells = rows.iter().map(|row| row[column].width());
        cells.max().unwrap_or(0).max(header[column].width()) as u16
    })
}

/// Draws rows under a header. Rows listed in `gaps` get a blank line above them.
pub fn draw_table<const N: usize>(
    frame: &mut Frame,
    area: Rect,
    state: &mut TableState,
    header: [Line<'static>; N],
    rows: Vec<[Line<'static>; N]>,
    fit: &Fit,
    gaps: &[usize],
) {
    let widths = widths(&header, &rows);
    let room = fit.room.min(widths[fit.column]);
    let mut columns: Vec<usize> = (0..N).collect();
    for dropped in fit.drops {
        let others = columns.iter().filter(|column| **column != fit.column);
        let used: u16 = others.map(|column| widths[*column] + 2).sum();
        if used + room < area.width {
            break;
        }
        columns.retain(|column| column != dropped);
    }

    let row = |cells: [Line<'static>; N]| {
        let cells = cells.into_iter().enumerate();
        let kept = cells.filter(|(column, _)| columns.contains(column));
        Row::new(kept.map(|(_, cell)| cell))
    };
    let widths = columns.iter().map(|column| match widths[*column] {
        width if *column == fit.column => Constraint::Max(width),
        width => Constraint::Length(width),
    });
    let rows = rows.into_iter().enumerate();
    let rows = rows.map(|(index, cells)| row(cells).top_margin(gaps.contains(&index).into()));
    let table = Table::new(rows, widths)
        .header(row(header).dim())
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

fn draw_help(frame: &mut Frame, app: &App) {
    let lines = keys::help(app);
    let width = lines.iter().map(Line::width).max().unwrap_or(0) as u16 + 2;
    let height = lines.len() as u16 + 2;
    let area = frame.area().centered(width.into(), height.into());
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(lines).block(Block::bordered().title(" Keys ")),
        area,
    );
}
