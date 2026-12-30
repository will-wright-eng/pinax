use ratatui::crossterm::event::{Event, KeyCode};
use ratatui::widgets::TableState;
use tui_input::Input;
use tui_input::backend::crossterm::EventHandler;

use crate::store::{BoardRow, PrRow};

pub trait Item {
    fn id(&self) -> &str;
    fn search_text(&self) -> String;
}

impl Item for BoardRow {
    fn id(&self) -> &str {
        &self.id
    }

    fn search_text(&self) -> String {
        self.name.clone()
    }
}

impl Item for PrRow {
    fn id(&self) -> &str {
        &self.id
    }

    fn search_text(&self) -> String {
        let author = self.author.as_deref().unwrap_or_default();
        format!("{}#{} {} {author}", self.name, self.number, self.title)
    }
}

/// A searchable table whose cursor follows an item, not a row number.
pub struct List<T> {
    pub rows: Vec<T>,
    pub search: Input,
    pub is_typing: bool,
    pub table: TableState,
    selected: Option<String>,
}

impl<T: Item> List<T> {
    pub fn new() -> Self {
        Self {
            rows: Vec::new(),
            search: Input::default(),
            is_typing: false,
            table: TableState::new(),
            selected: None,
        }
    }

    pub fn load(&mut self, rows: Vec<T>) {
        self.rows = rows;
        self.keep_selection(self.table.selected().unwrap_or(0));
    }

    pub fn visible(&self) -> impl Iterator<Item = &T> {
        let search = self.search.value().to_lowercase();
        let matches = move |row: &&T| row.search_text().to_lowercase().contains(&search);
        self.rows.iter().filter(matches)
    }

    pub fn selected(&self) -> Option<&T> {
        self.visible().nth(self.table.selected()?)
    }

    pub fn search_for(&mut self, search: Input) {
        self.search = search;
        self.keep_selection(0);
    }

    /// Whether a search is being typed or still narrows the list.
    pub fn is_searching(&self) -> bool {
        self.is_typing || !self.search.value().is_empty()
    }

    /// What to say instead of drawing an empty table.
    pub fn empty_text(&self, without_rows: &str) -> Option<String> {
        if self.rows.is_empty() {
            return Some(format!(" {without_rows}"));
        }
        let search = self.search.value();
        let is_empty = self.visible().next().is_none();
        is_empty.then(|| format!(" No matches for \"{search}\", Esc to clear"))
    }

    /// Handles keys for moving and searching, and says whether it used this one.
    pub fn handle(&mut self, event: &Event, key: KeyCode) -> bool {
        match key {
            KeyCode::Down => self.step(1),
            KeyCode::Up => self.step(-1),
            KeyCode::Esc if self.is_searching() => {
                self.is_typing = false;
                self.search.reset();
                self.keep_selection(0);
            }
            KeyCode::Enter if self.is_typing => self.is_typing = false,
            _ if self.is_typing => {
                self.search.handle_event(event);
                self.keep_selection(0);
            }
            KeyCode::Char('j') => self.step(1),
            KeyCode::Char('k') => self.step(-1),
            KeyCode::Char('/') => self.is_typing = true,
            _ => return false,
        }
        true
    }

    fn step(&mut self, by: isize) {
        let at = self.table.selected().unwrap_or(0);
        self.select(at.saturating_add_signed(by));
    }

    /// Follows the selected item to its new row, or falls back to a row number if it's gone.
    fn keep_selection(&mut self, fallback: usize) {
        let id = self.selected.as_deref();
        let at = self.visible().position(|row| Some(row.id()) == id);
        self.select(at.unwrap_or(fallback));
    }

    fn select(&mut self, at: usize) {
        let last = self.visible().count().checked_sub(1);
        self.table.select(last.map(|last| at.min(last)));
        if let Some(row) = self.selected() {
            self.selected = Some(row.id().to_owned());
        }
    }
}
