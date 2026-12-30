use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;

use super::draw::{draw_search, draw_table, draw_title, widths};
use super::list::List;
use super::repo::{FIT_TITLES, cells, header};
use crate::store::PrRow;

pub fn to_review(queue: &List<PrRow>) -> usize {
    let is_mine = |row: &&PrRow| row.reason.as_deref() == Some("mine");
    queue.rows.len() - queue.rows.iter().filter(is_mine).count()
}

pub fn draw(
    frame: &mut Frame,
    area: Rect,
    queue: &mut List<PrRow>,
    mut title: Line<'static>,
    freshness: &str,
    now: i64,
) {
    if !queue.is_searching() {
        let to_review = to_review(queue);
        let mine = queue.rows.len() - to_review;
        title.push_span(format!("  {to_review} to review  {mine} mine").dim());
    }
    let title = draw_search(frame, area, title, &queue.search, queue.is_typing);
    let area = draw_title(frame, area, title, freshness);
    if let Some(text) = queue.empty_text("No PRs are waiting for you") {
        frame.render_widget(text, area);
        return;
    }

    let visible: Vec<_> = queue.visible().collect();
    let mut rows: Vec<_> = visible.iter().map(|row| cells(row, now)).collect();
    for (cells, row) in rows.iter_mut().zip(&visible) {
        cells[0] = Line::from(format!("{}#{}", row.name, row.number));
    }
    let others = &widths(&header(), &rows)[..FIT_TITLES.column];
    let used: u16 = others.iter().map(|width| width + 2).sum();
    if used + FIT_TITLES.room >= area.width {
        for (cells, row) in rows.iter_mut().zip(&visible) {
            let name = row.name.rsplit('/').next().unwrap_or_default();
            cells[0] = Line::from(format!("{name}#{}", row.number));
        }
    }

    let starts_group = |index: &usize| visible[*index].reason != visible[*index - 1].reason;
    let gaps: Vec<_> = (1..visible.len()).filter(starts_group).collect();
    for (index, cells) in rows.iter_mut().enumerate().skip(1) {
        if !gaps.contains(&index) {
            cells[1] = std::mem::take(&mut cells[1]).reset_style().dim();
        }
    }

    let mut header = header();
    header.swap(0, 1);
    for cells in &mut rows {
        cells.swap(0, 1);
    }
    draw_table(
        frame,
        area,
        &mut queue.table,
        header,
        rows,
        &FIT_TITLES,
        &gaps,
    );
}
