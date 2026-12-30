use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Stylize;
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Paragraph, Wrap};

use super::app::PrView;
use super::draw::{ci, draw_title};
use super::markdown::{has_details, render};
use super::repo::{decision, lines};
use crate::github::queries::{CheckNode, PrDetailFields, PrDetailNode};
use crate::list::{age, heading, teams};
use crate::store::PrRow;

pub fn draw(
    frame: &mut Frame,
    area: Rect,
    view: &mut PrView,
    freshness: &str,
    is_syncing: bool,
    now: i64,
) {
    let row = &view.row;
    let name = format!(" {}#{}  ", row.name, row.number);
    let title = Line::from(vec![name.bold(), row.title.clone().bold()]);
    let area = draw_title(frame, area, title, freshness);
    let detail = match &view.detail {
        Some(PrDetailNode::PullRequest(detail)) => Some(detail),
        _ => None,
    };
    let [facts_area, _, body] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(1),
    ])
    .areas(area);
    frame.render_widget(facts(row, detail, now), facts_area);

    let Some(detail) = detail else {
        let text = if is_syncing {
            " Loading…"
        } else {
            " No details yet"
        };
        frame.render_widget(text, body);
        return;
    };
    let page = Page::new(detail, view.is_expanded, body.width, now);
    view.height = body.height.into();
    view.scroll = page.draw(frame, body, view.scroll);
}

/// Whether any text on the page has collapsed parts for `Enter` to show.
pub fn has_parts(view: &PrView) -> bool {
    let Some(PrDetailNode::PullRequest(detail)) = &view.detail else {
        return false;
    };
    let reviews = detail.latest_reviews.iter();
    let mut reviews = reviews.flat_map(|reviews| reviews.nodes.iter().flatten().flatten());
    let threads = detail.review_threads.nodes.iter().flatten().flatten();
    let open = threads.filter(|thread| !thread.is_resolved);
    let mut comments = open.flat_map(|thread| thread.comments.nodes.iter().flatten().flatten());
    has_details(&detail.body)
        || reviews.any(|review| has_details(&review.body))
        || comments.any(|comment| has_details(&comment.body))
}

/// One line with what usually decides whether a PR is worth opening.
fn facts(row: &PrRow, detail: Option<&PrDetailFields>, now: i64) -> Line<'static> {
    let mut facts: Vec<Vec<Span>> = Vec::new();
    if let Some(state) = detail
        .map(|detail| &*detail.state)
        .filter(|state| *state != "OPEN")
    {
        facts.push(vec![state.to_owned().magenta().bold()]);
    }
    if row.is_draft {
        facts.push(vec!["draft".dim()]);
    }
    facts.push(vec![
        row.author.clone().unwrap_or_else(|| "ghost".into()).into(),
    ]);
    if let Some(reason) = &row.reason {
        facts.push(vec![heading(reason).yellow()]);
    }
    let teams = teams(row);
    if !teams.is_empty() {
        facts.push(vec![teams.yellow()]);
    }
    if row.ci_state.is_some() {
        let mut spans = vec!["CI ".into()];
        spans.extend(styled(ci(row.ci_state.as_deref())));
        facts.push(spans);
    }
    if row.review_decision.is_some() {
        let mut spans = vec!["review ".into()];
        spans.extend(styled(decision(row)));
        facts.push(spans);
    }
    facts.push(styled(lines(row)));
    facts.push(vec![
        format!("updated {} ago", age(now - row.updated_at)).into(),
    ]);

    let mut line = Line::default();
    for fact in facts {
        line.push_span(if line.spans.is_empty() { " " } else { "  " });
        line.extend(fact);
    }
    line
}

/// Moves a line's style onto its spans, so they keep it inside another line.
fn styled(line: Line<'static>) -> Vec<Span<'static>> {
    let style = line.style;
    let spans = line.spans.into_iter();
    spans.map(|span| span.patch_style(style)).collect()
}

/// The scrolling part of a PR: blocks of text that wrap within their own indent.
struct Page {
    blocks: Vec<(u16, Text<'static>)>,
    is_expanded: bool,
    width: u16,
}

impl Page {
    fn new(detail: &PrDetailFields, is_expanded: bool, width: u16, now: i64) -> Self {
        let mut page = Self {
            blocks: Vec::new(),
            is_expanded,
            width,
        };
        page.description(detail);
        page.reviews(detail, now);
        page.threads(detail, now);
        page.checks(detail);
        page.files(detail);
        page
    }

    fn description(&mut self, detail: &PrDetailFields) {
        let mut heading = vec![" Description".bold()];
        if has_details(&detail.body) {
            let hint = if self.is_expanded { "hides" } else { "shows" };
            heading.push(format!("  Enter {hint} the ▸ parts").dim());
        }
        self.push(0, Line::from(heading));
        if detail.body.trim().is_empty() {
            self.push(1, Line::from("none").dim());
        } else {
            self.markdown(1, &detail.body);
        }
    }

    fn reviews(&mut self, detail: &PrDetailFields, now: i64) {
        let Some(reviews) = &detail.latest_reviews else {
            return;
        };
        let nodes: Vec<_> = reviews.nodes.iter().flatten().flatten().collect();
        self.section("Reviews", nodes.len(), nodes.len(), reviews.total_count);
        for review in nodes {
            let author = review
                .author
                .as_ref()
                .map_or("ghost", |author| &author.login);
            let verdict = match &*review.state {
                "APPROVED" => "✓ approved".green(),
                "CHANGES_REQUESTED" => "✗ requested changes".red(),
                "COMMENTED" => "• commented".into(),
                "DISMISSED" => "- dismissed".dim(),
                _ => "• pending".into(),
            };
            let mut line = vec![verdict, format!("  {author}").into()];
            if let Some(at) = review.submitted_at {
                line.push(format!("  {} ago", age(now - at.as_second())).dim());
            }
            self.push(1, Line::from(line));
            self.markdown(3, &review.body);
        }
    }

    fn threads(&mut self, detail: &PrDetailFields, now: i64) {
        let threads = &detail.review_threads;
        let nodes: Vec<_> = threads.nodes.iter().flatten().flatten().collect();
        let open: Vec<_> = nodes.iter().filter(|thread| !thread.is_resolved).collect();
        self.section(
            "Unresolved threads",
            open.len(),
            nodes.len(),
            threads.total_count,
        );
        for (index, thread) in open.into_iter().enumerate() {
            if index > 0 {
                self.push(0, Line::default());
            }
            let line = thread.line.map_or(String::new(), |line| format!(":{line}"));
            let mut place = vec![format!("{}{line}", thread.path).cyan()];
            if thread.is_outdated {
                place.push("  outdated".dim());
            }
            self.push(1, Line::from(place));
            let comments: Vec<_> = thread.comments.nodes.iter().flatten().flatten().collect();
            for comment in &comments {
                let author = comment
                    .author
                    .as_ref()
                    .map_or("ghost", |author| &author.login);
                let ago = age(now - comment.created_at.as_second());
                let who = vec![author.to_owned().bold(), format!("  {ago} ago").dim()];
                self.push(3, Line::from(who));
                self.markdown(5, &comment.body);
            }
            let (shown, total) = (comments.len(), thread.comments.total_count);
            if (shown as i64) < total {
                self.push(3, Line::from(cut_off(shown, total)).yellow());
            }
        }
    }

    fn checks(&mut self, detail: &PrDetailFields) {
        let Some(rollup) = &detail.status_check_rollup else {
            return self.section("Checks", 0, 0, 0);
        };
        let nodes = rollup.contexts.nodes.iter().flatten().flatten();
        let mut checks: Vec<_> = nodes.filter_map(check).collect();
        checks.sort_by_key(|(rank, _)| *rank);
        self.section(
            "Checks",
            checks.len(),
            checks.len(),
            rollup.contexts.total_count,
        );
        let lines: Vec<_> = checks.into_iter().map(|(_, line)| line).collect();
        self.push(1, lines);
    }

    fn files(&mut self, detail: &PrDetailFields) {
        let Some(files) = &detail.files else {
            return;
        };
        let nodes: Vec<_> = files.nodes.iter().flatten().flatten().collect();
        self.section("Files", nodes.len(), nodes.len(), files.total_count);
        let lines: Vec<_> = nodes
            .iter()
            .map(|file| {
                let note = match &*file.change_type {
                    "MODIFIED" | "CHANGED" => String::new(),
                    change => format!("  {}", change.to_lowercase()),
                };
                Line::from(vec![
                    format!("{:>6}", format!("+{}", file.additions)).green(),
                    format!(" {:>6}  ", format!("−{}", file.deletions)).red(),
                    file.path.clone().into(),
                    note.dim(),
                ])
            })
            .collect();
        self.push(1, lines);
    }

    /// Starts a section, saying so when GitHub has more than was fetched.
    fn section(&mut self, title: &str, shown: usize, fetched: usize, total: i64) {
        let is_cut_off = (fetched as i64) < total;
        let count = match (is_cut_off, shown == fetched) {
            (false, _) => shown.to_string().dim(),
            (true, true) => cut_off(fetched, total).yellow(),
            (true, false) => format!("{shown} in the last {}", cut_off(fetched, total)).yellow(),
        };
        let heading = vec![format!(" {title}  ").bold(), count];
        self.push(0, vec![Line::default(), Line::from(heading)]);
    }

    fn markdown(&mut self, indent: u16, source: &str) {
        let width = self.width.saturating_sub(indent);
        self.push(indent, render(source.trim(), width, self.is_expanded));
    }

    fn push(&mut self, indent: u16, text: impl Into<Text<'static>>) {
        self.blocks.push((indent, text.into()));
    }

    /// Draws the lines from `scroll` on, and returns it limited to the last full page.
    fn draw(self, frame: &mut Frame, area: Rect, scroll: usize) -> usize {
        let blocks = self.blocks.into_iter().map(|(indent, text)| {
            let width = area.width.saturating_sub(indent);
            let text = Paragraph::new(text).wrap(Wrap { trim: false });
            (indent, text.line_count(width), text)
        });
        let blocks: Vec<_> = blocks.filter(|(_, height, _)| *height > 0).collect();
        let total: usize = blocks.iter().map(|(_, height, _)| height).sum();
        let screen = usize::from(area.height);
        let scroll = scroll.min(total.saturating_sub(screen));

        let mut top = 0;
        for (indent, height, text) in blocks {
            let bottom = top + height;
            let (first, last) = (top.max(scroll), bottom.min(scroll + screen));
            if first < last {
                let visible = Rect {
                    x: area.x + indent.min(area.width),
                    y: area.y + (first - scroll) as u16,
                    width: area.width.saturating_sub(indent),
                    height: (last - first) as u16,
                };
                frame.render_widget(text.scroll(((first - top) as u16, 0)), visible);
            }
            top = bottom;
        }
        scroll
    }
}

fn cut_off(shown: usize, total: i64) -> String {
    format!("{shown} of {total}, press `b` for the rest")
}

/// A line for one check, with a rank that puts failures first and skipped ones last.
fn check(node: &CheckNode) -> Option<(u8, Line<'static>)> {
    let (name, result) = match node {
        CheckNode::CheckRun(run) if run.status != "COMPLETED" => (&run.name, "PENDING"),
        CheckNode::CheckRun(run) => (&run.name, run.conclusion.as_deref().unwrap_or("PENDING")),
        CheckNode::StatusContext(status) => (&status.context, &*status.state),
        _ => return None,
    };
    let (rank, mark) = match result {
        "SUCCESS" => (2, "✓ ".green()),
        "SKIPPED" | "NEUTRAL" | "STALE" => (3, "- ".dim()),
        "PENDING" | "EXPECTED" => (1, "• ".yellow()),
        _ => (0, "✗ ".red()),
    };
    let note = match result {
        "SUCCESS" | "FAILURE" | "ERROR" => String::new(),
        result => format!("  {}", result.to_lowercase().replace('_', " ")),
    };
    Some((
        rank,
        Line::from(vec![mark, name.clone().into(), note.dim()]),
    ))
}
