use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;

use super::app::RepoView;
use super::draw::{Fit, ci, draw_search, draw_table, draw_title};
use crate::list::{age, heading, teams};
use crate::store::PrRow;

pub fn draw(
    frame: &mut Frame,
    area: Rect,
    view: &mut RepoView,
    freshness: &str,
    is_syncing: bool,
    now: i64,
) {
    let prs = &mut view.prs;
    let mut title = Line::from(format!(" {}", view.name).bold());
    if view.synced_at.is_some() || !prs.rows.is_empty() {
        title.push_span(format!("  {} open PRs", prs.rows.len()).dim());
    }
    let title = draw_search(frame, area, title, &prs.search, prs.is_typing);
    let area = draw_title(frame, area, title, freshness);
    let without_rows = match (view.synced_at, is_syncing) {
        (Some(_), _) => "No open PRs",
        (None, true) => "Loading…",
        (None, false) => "Couldn't load the PRs",
    };
    if let Some(text) = prs.empty_text(without_rows) {
        frame.render_widget(text, area);
        return;
    }

    let rows = prs.visible().map(|row| cells(row, now)).collect();
    draw_table(
        frame,
        area,
        &mut prs.table,
        header(),
        rows,
        &FIT_TITLES,
        &[],
    );
}

/// Drops REVIEW, then LINES, then AUTHOR. A PR's own page shows all three.
pub const FIT_TITLES: Fit = Fit {
    column: 7,
    room: 36,
    drops: &[3, 4, 6],
};

pub fn header() -> [Line<'static>; 8] {
    [
        Line::from("PR"),
        Line::from("REASON"),
        Line::from("CI"),
        Line::from("REVIEW"),
        Line::from("LINES").right_aligned(),
        Line::from("UPDATED"),
        Line::from("AUTHOR"),
        Line::from("TITLE"),
    ]
}

pub fn cells(row: &PrRow, now: i64) -> [Line<'static>; 8] {
    let mut title = Line::default();
    if row.is_draft {
        title.push_span("draft ".dim());
    }
    let owner = row.name.split('/').next().unwrap_or_default();
    let teams = teams(row).replace(&format!("{owner}/"), "");
    if !teams.is_empty() {
        title.push_span(format!("({teams}) ").yellow());
    }
    title.push_span(row.title.clone());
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
