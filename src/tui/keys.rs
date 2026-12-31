use ratatui::style::Stylize;
use ratatui::text::Line;

use super::app::{App, Place};
use super::pr;
use crate::store::Scope;

struct Key {
    keys: &'static str,
    action: &'static str,
    /// A shorter key and action for the hint bar, unless the key is only worth a line in the help.
    hint: Option<(&'static str, &'static str)>,
    works: fn(&App) -> bool,
}

/// Every key, in the order the hint bar shows them.
const KEYS: [Key; 17] = [
    Key {
        keys: "letters",
        action: "Narrow the list while searching",
        hint: Some(("type", "to filter")),
        works: App::is_typing,
    },
    Key {
        keys: "Enter",
        action: "Keep the search and use the list",
        hint: Some(("Enter", "keep")),
        works: App::is_typing,
    },
    Key {
        keys: "j k ↓ ↑",
        action: "Scroll a PR",
        hint: Some(("j/k", "scroll")),
        works: |app| app.place() == Place::Pr,
    },
    Key {
        keys: "PgUp PgDn",
        action: "Scroll a PR by a page",
        hint: Some(("PgDn", "page")),
        works: |app| app.place() == Place::Pr,
    },
    Key {
        keys: "Enter",
        action: "Show or hide a PR's ▸ parts",
        hint: Some(("Enter", "toggle ▸")),
        works: |app| app.place() == Place::Pr && app.pr.as_ref().is_some_and(pr::has_parts),
    },
    Key {
        keys: "Enter",
        action: "Open what's selected",
        hint: Some(("Enter", "open")),
        works: |app| is_on_list(app) && app.url().is_some(),
    },
    Key {
        keys: "/",
        action: "Search the list",
        hint: Some(("/", "search")),
        works: is_on_list,
    },
    Key {
        keys: "Esc",
        action: "Clear the search",
        hint: Some(("Esc", "clear")),
        works: |app| app.place() != Place::Message && app.is_searching(),
    },
    Key {
        keys: "Esc",
        action: "Go back",
        hint: Some(("Esc", "back")),
        works: |app| matches!(app.place(), Place::Repo | Place::Pr) && !app.is_searching(),
    },
    Key {
        keys: "Tab",
        action: "Switch to the review queue",
        hint: Some(("Tab", "queue")),
        works: |app| is_on_list(app) && app.place() == Place::Board,
    },
    Key {
        keys: "Tab",
        action: "Switch to the board",
        hint: Some(("Tab", "board")),
        works: |app| is_on_list(app) && app.place() == Place::Queue,
    },
    Key {
        keys: "a",
        action: "Show all repos",
        hint: Some(("a", "all repos")),
        works: |app| on_home(app) && app.scope == Scope::Personal,
    },
    Key {
        keys: "a",
        action: "Return to Personal",
        hint: Some(("a", "personal")),
        works: |app| on_home(app) && app.scope == Scope::All,
    },
    Key {
        keys: "b",
        action: "Open in browser",
        hint: Some(("b", "browser")),
        works: |app| app.place() != Place::Message && !app.is_typing() && app.url().is_some(),
    },
    Key {
        keys: "j k ↓ ↑",
        action: "Move",
        hint: None,
        works: is_on_list,
    },
    Key {
        keys: "?",
        action: "Help",
        hint: Some(("?", "help")),
        works: |app| !app.is_typing(),
    },
    Key {
        keys: "q",
        action: "Quit",
        hint: Some(("q", "quit")),
        works: |app| !app.is_typing(),
    },
];

fn on_home(app: &App) -> bool {
    matches!(app.place(), Place::Board | Place::Queue) && !app.is_typing()
}

fn is_on_list(app: &App) -> bool {
    matches!(app.place(), Place::Board | Place::Queue | Place::Repo) && !app.is_typing()
}

/// The keys that work right now. If they don't all fit, the ones before `?` go first.
pub fn hints(app: &App, width: u16) -> Line<'static> {
    let working = KEYS.iter().filter(|key| (key.works)(app));
    let mut hints: Vec<_> = working.filter_map(|key| key.hint).collect();
    loop {
        let mut line = Line::default();
        for (key, action) in &hints {
            line.push_span(if line.spans.is_empty() { " " } else { "  " });
            line.push_span(*key);
            line.push_span(format!(" {action}").dim());
        }
        if line.width() <= width.into() || hints.len() <= 1 {
            return line;
        }
        let help = hints.iter().position(|(key, _)| *key == "?");
        let dropped = help.filter(|at| *at > 0).unwrap_or(hints.len()) - 1;
        hints.remove(dropped);
    }
}

/// Every key, with those that work right now on top.
pub fn help(app: &App) -> Vec<Line<'static>> {
    let line = |key: &Key| Line::from(format!(" {:<11}{} ", key.keys, key.action));
    let (working, others): (Vec<_>, Vec<_>) = KEYS.iter().partition(|key| (key.works)(app));
    let mut lines: Vec<_> = working.into_iter().map(line).collect();
    lines.push(Line::from(" Elsewhere").bold());
    lines.extend(others.into_iter().map(|key| line(key).dim()));
    lines
}
