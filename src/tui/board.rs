use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;

use super::draw::{Fit, ci, draw_search, draw_table, draw_title};
use super::list::List;
use crate::list::age;
use crate::store::BoardRow;

pub fn draw(
    frame: &mut Frame,
    area: Rect,
    board: &mut List<BoardRow>,
    mut title: Line<'static>,
    active_days: u32,
    freshness: &str,
    now: i64,
) {
    if !board.is_searching() {
        title.push_span(format!("  non-archived  no forks  active {active_days}d").dim());
    }
    let title = draw_search(frame, area, title, &board.search, board.is_typing);
    let area = draw_title(frame, area, title, freshness);
    let without_rows = format!("No repos were pushed to in the last {active_days} days");
    if let Some(text) = board.empty_text(&without_rows) {
        frame.render_widget(text, area);
        return;
    }

    let header = [
        Line::from("REPO"),
        Line::from("REVIEW").right_aligned(),
        Line::from("MINE").right_aligned(),
        Line::from("OPEN").right_aligned(),
        Line::from("CI"),
        Line::from("PUSHED"),
    ];
    let rows = board.visible().map(|row| cells(row, now)).collect();
    let fit = Fit {
        column: 0,
        room: 0,
        drops: &[],
    };
    draw_table(frame, area, &mut board.table, header, rows, &fit, &[]);
}

fn cells(row: &BoardRow, now: i64) -> [Line<'static>; 6] {
    let count = |count: i64| {
        let line = Line::from(count.to_string()).right_aligned();
        if count == 0 { line.dim() } else { line }
    };
    let unknown = Line::from("-").right_aligned().dim();
    [
        Line::from(row.name.clone()),
        count(row.review).yellow(),
        count(row.mine),
        row.open_prs.map_or(unknown, count),
        ci(row.ci_state.as_deref()),
        Line::from(row.pushed_at.map_or("-".into(), |at| age(now - at))),
    ]
}
