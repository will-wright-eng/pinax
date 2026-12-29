use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, HighlightSpacing, Paragraph, Row, Table};

use super::app::App;
use crate::list::{age, ci_mark, synced};
use crate::store::BoardRow;

const KEYS: [(&str, &str); 6] = [
    ("j k ↓ ↑", "Move"),
    ("/", "Search by name"),
    ("Esc", "Clear the search"),
    ("b", "Open in browser"),
    ("?", "Help"),
    ("q", "Quit"),
];

pub fn draw(frame: &mut Frame, app: &mut App, now: i64) {
    let warnings = warnings(app);
    let footer = Constraint::Length(warnings.len() as u16);
    let [top, body, footer] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(0), footer]).areas(frame.area());
    frame.render_widget(Paragraph::new(warnings), footer);

    if app.is_outdated {
        let text = " pinax was updated while it was open. Press q, then start it again.";
        frame.render_widget(text, top);
    } else if app.rows.is_empty() && app.synced_at.is_none() {
        let text = match app.sync_error {
            None => " Syncing with GitHub for the first time…",
            Some(_) => " The first sync failed. Fix the problem below, then run `pinax sync`.",
        };
        frame.render_widget(text, top);
    } else {
        draw_top(frame, app, top, now);
        draw_table(frame, app, body, now);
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

fn draw_top(frame: &mut Frame, app: &App, area: Rect, now: i64) {
    let filters = format!(" non-archived  no forks  active {}d", app.active_days);
    let search = app.search.value();
    if app.is_typing {
        let cursor = filters.len() + "  /".len() + app.search.visual_cursor();
        frame.set_cursor_position((area.x + cursor as u16, area.y));
    }
    let left = if app.is_typing || !search.is_empty() {
        Line::from(vec![filters.dim(), format!("  /{search}").bold()])
    } else {
        Line::from(filters).dim()
    };
    let right = Line::from(format!("{} ", synced(app.synced_at, now))).dim();
    let [left_area, right_area] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(right.width() as u16),
    ])
    .areas(area);
    frame.render_widget(left, left_area);
    frame.render_widget(right, right_area);
}

fn draw_table(frame: &mut Frame, app: &mut App, area: Rect, now: i64) {
    let longest = app.visible().map(|row| row.name.len()).max().unwrap_or(0);
    let widths = [
        Constraint::Max(longest.max("REPO".len()) as u16),
        Constraint::Length(6),
        Constraint::Length(4),
        Constraint::Length(4),
        Constraint::Length(2),
        Constraint::Length(6),
    ];
    let header = Row::new([
        Line::from("REPO"),
        Line::from("REVIEW").right_aligned(),
        Line::from("MINE").right_aligned(),
        Line::from("OPEN").right_aligned(),
        Line::from("CI"),
        Line::from("PUSHED"),
    ]);
    let rows: Vec<_> = app.visible().map(|row| table_row(row, now)).collect();
    let table = Table::new(rows, widths)
        .header(header.dim())
        .column_spacing(2)
        .highlight_symbol("▸")
        .highlight_spacing(HighlightSpacing::Always)
        .row_highlight_style(Style::new().bold());
    frame.render_stateful_widget(table, area, &mut app.table);
}

fn table_row(row: &BoardRow, now: i64) -> Row<'static> {
    let count = |count: i64| {
        let line = Line::from(count.to_string()).right_aligned();
        if count == 0 { line.dim() } else { line }
    };
    let mark = ci_mark(row.ci_state.as_deref());
    let ci = Line::from(mark.to_string());
    Row::new([
        Line::from(row.name.clone()),
        count(row.review).yellow(),
        count(row.mine),
        row.open_prs
            .map_or(Line::from("-").right_aligned().dim(), count),
        match mark {
            '✓' => ci.green(),
            '✗' => ci.red(),
            _ => ci.yellow(),
        },
        Line::from(row.pushed_at.map_or("-".into(), |at| age(now - at))),
    ])
}

fn draw_help(frame: &mut Frame) {
    let lines: Vec<_> = KEYS
        .iter()
        .map(|(key, action)| Line::from(format!(" {key:<9}{action} ")))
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
