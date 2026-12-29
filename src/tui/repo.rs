use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;

use super::app::RepoView;
use super::draw::{ci, draw_search, draw_table, draw_title};
use crate::list::{age, heading};
use crate::store::PrRow;

pub fn draw(frame: &mut Frame, area: Rect, view: &mut RepoView, freshness: &str, now: i64) {
    let prs = &mut view.prs;
    let count = format!("  {} open PRs", prs.rows.len());
    let title = Line::from(vec![format!(" {}", view.name).bold(), count.dim()]);
    let title = draw_search(frame, area, title, &prs.search, prs.is_typing);
    let area = draw_title(frame, area, title, freshness);

    let header = [
        Line::from("PR"),
        Line::from("REASON"),
        Line::from("CI"),
        Line::from("REVIEW"),
        Line::from("LINES").right_aligned(),
        Line::from("UPDATED"),
        Line::from("AUTHOR"),
        Line::from("TITLE"),
    ];
    let rows = prs.visible().map(|row| cells(row, now)).collect();
    draw_table(frame, area, &mut prs.table, header, rows, 7);
}

fn cells(row: &PrRow, now: i64) -> [Line<'static>; 8] {
    let title = if row.is_draft {
        Line::from(vec!["draft ".dim(), row.title.clone().into()])
    } else {
        Line::from(row.title.clone())
    };
    [
        Line::from(format!("#{}", row.number)),
        Line::from(row.reason.as_deref().map_or("", heading)).yellow(),
        ci(row.ci_state.as_deref()),
        decision(row),
        lines(row).right_aligned(),
        Line::from(age(now - row.updated_at)),
        Line::from(row.author.clone().unwrap_or_else(|| "ghost".into())),
        title,
    ]
}

pub fn decision(row: &PrRow) -> Line<'static> {
    match row.review_decision.as_deref() {
        Some("APPROVED") => Line::from("approved").green(),
        Some("CHANGES_REQUESTED") => Line::from("changes").red(),
        Some("REVIEW_REQUIRED") => Line::from("required"),
        _ => Line::from(""),
    }
}

pub fn lines(row: &PrRow) -> Line<'static> {
    let added = format!("+{}", row.additions).green();
    Line::from(vec![added, " ".into(), format!("−{}", row.deletions).red()])
}
