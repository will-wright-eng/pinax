use std::mem::take;
use std::ops::Range;

use ratatui::text::{Line, Text};
use tui_markdown::pulldown_cmark::{Event, Options as Syntax, Parser, Tag, TagEnd};

/// Tags that don't break a line of text. `!--` is a comment.
const INLINE: [&str; 22] = [
    "!--", "a", "b", "code", "del", "em", "font", "i", "img", "ins", "kbd", "picture", "s",
    "small", "source", "span", "strike", "strong", "sub", "sup", "tt", "u",
];

/// Renders a GitHub comment roughly the way github.com shows it: line breaks count, HTML tags
/// are applied or dropped, and `<details>` blocks start out collapsed.
pub fn render(source: &str, width: u16, is_expanded: bool) -> Text<'static> {
    let mut source = source.replace('\r', "").replace('\t', "    ");
    if !is_expanded {
        source = collapse_details(&source);
    }
    let mut html = String::new();
    let events = parse(&source).flat_map(|event| match event {
        Event::Start(Tag::HtmlBlock) => vec![],
        Event::Html(part) => {
            html += &part;
            vec![]
        }
        Event::End(TagEnd::HtmlBlock) => paragraph(&plain(&take(&mut html))),
        Event::InlineHtml(tag) if tag.to_lowercase().starts_with("<br") => vec![Event::HardBreak],
        Event::InlineHtml(_) => vec![],
        Event::SoftBreak => vec![Event::HardBreak],
        event => vec![event.into_static()],
    });
    let mut text = tui_markdown::Options::default()
        .table_width(width)
        .render_events(events);
    // Dropped comments leave their blank lines behind.
    let is_blank = |line: &Line| line.iter().all(|span| span.content.trim().is_empty());
    text.lines
        .dedup_by(|line, previous| is_blank(line) && is_blank(previous));
    text
}

pub fn has_details(source: &str) -> bool {
    source.to_lowercase().contains("<details")
}

fn parse(source: &str) -> Parser<'_> {
    let syntax = Syntax::ENABLE_GFM
        | Syntax::ENABLE_TABLES
        | Syntax::ENABLE_TASKLISTS
        | Syntax::ENABLE_STRIKETHROUGH
        | Syntax::ENABLE_FOOTNOTES;
    Parser::new_ext(source, syntax)
}

fn paragraph(text: &str) -> Vec<Event<'static>> {
    let lines = text.lines().map(|line| Event::Text(line.to_owned().into()));
    let mut events: Vec<_> = lines.flat_map(|line| [Event::HardBreak, line]).collect();
    if !events.is_empty() {
        events[0] = Event::Start(Tag::Paragraph);
        events.push(Event::End(TagEnd::Paragraph));
    }
    events
}

fn collapse_details(source: &str) -> String {
    let html = parse(source).into_offset_iter().filter_map(|(event, at)| {
        let is_html = matches!(event, Event::Start(Tag::HtmlBlock) | Event::InlineHtml(_));
        is_html.then_some(at)
    });
    let mut out = String::new();
    let (mut copied, mut start, mut depth) = (0, 0, 0);
    for block in html {
        for (tag, name) in tags(&source[block.clone()]) {
            match &*name {
                "details" => {
                    if depth == 0 {
                        start = block.start + tag.start;
                    }
                    depth += 1;
                }
                "/details" if depth > 0 => {
                    depth -= 1;
                    if depth == 0 {
                        let end = block.start + tag.end;
                        let summary = summary(&source[start..end]);
                        out += &source[copied..start];
                        out += &format!("\n\n**▸ {summary}**\n\n");
                        copied = end;
                    }
                }
                _ => {}
            }
        }
    }
    out + &source[copied..]
}

fn summary(details: &str) -> String {
    let tags = tags(details);
    let find = |wanted| tags.iter().find(|(_, name)| name == wanted);
    match (find("summary"), find("/summary")) {
        (Some((open, _)), Some((close, _))) if open.end <= close.start => {
            plain(&details[open.end..close.start]).replace('\n', " ")
        }
        _ => "Details".into(),
    }
}

/// The text of some HTML, with one line for each block element.
fn plain(html: &str) -> String {
    let mut text = String::new();
    let mut from = 0;
    for (tag, name) in tags(html) {
        text += &html[from..tag.start].replace('\n', " ");
        from = tag.end;
        if !INLINE.contains(&name.trim_start_matches('/')) {
            text.push('\n');
        }
        if name == "li" {
            text += "• ";
        }
    }
    text += &html[from..].replace('\n', " ");

    let text = text
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    let lines = text.lines().map(|line| {
        let words: Vec<_> = line.split_whitespace().collect();
        words.join(" ")
    });
    let lines: Vec<_> = lines.filter(|line| !matches!(&**line, "" | "•")).collect();
    lines.join("\n")
}

/// Finds each tag or comment, with its lowercase name.
fn tags(html: &str) -> Vec<(Range<usize>, String)> {
    let mut tags = Vec::new();
    let mut from = 0;
    while let Some(at) = html[from..].find('<') {
        let start = from + at;
        let rest = &html[start..];
        let is_tag = rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || "/!".contains(c));
        if !is_tag {
            from = start + 1;
            continue;
        }
        let close = if rest.starts_with("<!--") { "-->" } else { ">" };
        let end = rest
            .find(close)
            .map_or(html.len(), |at| start + at + close.len());
        let name = if close == "-->" {
            "!--".into()
        } else {
            let name = html[start + 1..end].trim_end_matches(['>', '/']);
            let name = name.split_whitespace().next().unwrap_or_default();
            name.to_lowercase()
        };
        tags.push((start..end, name));
        from = end;
    }
    tags
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(source: &str) -> String {
        render(source, 80, false).to_string()
    }

    #[test]
    fn hides_comments_and_tags_but_not_code() {
        assert_eq!(
            shown(
                "Fixes #12 <!-- template -->\n\n<!--\n<details>\nmultiline\n-->\n\nA <kbd>x</kbd> `Vec<String>`"
            ),
            "Fixes #12 \n\nA x Vec<String>"
        );
        let code = shown("```html\n<details>\n\t<b>kept</b>\n</details>\n```");
        assert!(
            code.contains("<details>\n    <b>kept</b>\n</details>"),
            "{code}"
        );
    }

    #[test]
    fn leaves_no_gap_where_a_comment_was() {
        let source = "One\n\n<!-- a -->\n\n<!-- b -->\n\n<br/>\n\nTwo";
        assert_eq!(shown(source), "One\n\nTwo");
    }

    #[test]
    fn keeps_line_breaks_like_github_comments() {
        assert_eq!(shown("one\r\ntwo<br>three"), "one\ntwo\nthree");
    }

    #[test]
    fn collapses_details_until_expanded() {
        let source = "Bumps x.\n\n<details>\n<summary>Release <em>notes</em></summary>\n\n- one\n\n<details><summary>Inner</summary>deep</details>\n</details>\n<details>\n<summary>Commits</summary>\n<ul>\n<li>fix &amp;\ntidy</li>\n<li>a &lt; b</li>\n</ul>\n</details>\n\nBye";
        assert!(has_details(source));
        assert_eq!(
            shown(source),
            "Bumps x.\n\n▸ Release notes\n\n▸ Commits\n\nBye"
        );

        let expanded = render(source, 80, true).to_string();
        for part in [
            "Release notes",
            "- one",
            "Inner\ndeep",
            "• fix & tidy\n• a < b",
        ] {
            assert!(expanded.contains(part), "missing {part:?} in\n{expanded}");
        }
        assert!(!expanded.contains("<li>"));
    }

    #[test]
    fn survives_broken_html() {
        for source in [
            "<details>\n<summary>open",
            "</details>",
            "a < b",
            "<",
            "<!-- open",
            "<a",
            "é<b>é",
        ] {
            render(source, 80, false);
            render(source, 0, true);
        }
        assert!(shown("<details>\n<summary>never closed</summary>\n\ntext").contains("text"));
    }
}
