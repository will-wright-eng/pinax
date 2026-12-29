use ratatui::crossterm::event::{Event, KeyCode, KeyModifiers};
use ratatui::widgets::TableState;
use tui_input::Input;
use tui_input::backend::crossterm::EventHandler;

use crate::store::BoardRow;

#[derive(Default)]
pub struct App {
    pub active_days: u32,
    pub rows: Vec<BoardRow>,
    pub synced_at: Option<i64>,
    pub warnings: Vec<String>,
    pub sync_error: Option<String>,
    pub is_outdated: bool,
    pub search: Input,
    pub is_typing: bool,
    pub shows_help: bool,
    pub table: TableState,
    selected: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum Effect {
    Quit,
    Open(String),
}

impl App {
    pub fn new(active_days: u32) -> Self {
        Self {
            active_days,
            ..Default::default()
        }
    }

    pub fn load(&mut self, rows: Vec<BoardRow>, synced_at: Option<i64>, warnings: Vec<String>) {
        self.rows = rows;
        self.synced_at = synced_at;
        self.warnings = warnings;
        self.sync_error = None;
        self.keep_selection(self.table.selected().unwrap_or(0));
    }

    pub fn update(&mut self, event: &Event) -> Option<Effect> {
        let key = event.as_key_press_event()?;
        if key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL {
            return Some(Effect::Quit);
        }
        if self.shows_help {
            self.shows_help = false;
            return None;
        }
        match key.code {
            KeyCode::Down => self.step(1),
            KeyCode::Up => self.step(-1),
            KeyCode::Esc => {
                self.is_typing = false;
                self.search.reset();
                self.keep_selection(0);
            }
            KeyCode::Enter => self.is_typing = false,
            _ if self.is_typing => {
                self.search.handle_event(event);
                self.keep_selection(0);
            }
            KeyCode::Char('j') => self.step(1),
            KeyCode::Char('k') => self.step(-1),
            KeyCode::Char('/') => self.is_typing = true,
            KeyCode::Char('?') => self.shows_help = true,
            KeyCode::Char('q') => return Some(Effect::Quit),
            KeyCode::Char('b') => {
                let url = format!("https://github.com/{}", self.selected_row()?.name);
                return Some(Effect::Open(url));
            }
            _ => {}
        }
        None
    }

    pub fn visible(&self) -> impl Iterator<Item = &BoardRow> {
        let search = self.search.value().to_lowercase();
        let matches = move |row: &&BoardRow| row.name.to_lowercase().contains(&search);
        self.rows.iter().filter(matches)
    }

    fn step(&mut self, by: isize) {
        let at = self.table.selected().unwrap_or(0);
        self.select(at.saturating_add_signed(by));
    }

    /// Follows the selected repo to its new row, or falls back to a row number if it's gone.
    fn keep_selection(&mut self, fallback: usize) {
        let id = self.selected.as_ref();
        let at = self.visible().position(|row| Some(&row.id) == id);
        self.select(at.unwrap_or(fallback));
    }

    fn select(&mut self, at: usize) {
        let last = self.visible().count().checked_sub(1);
        self.table.select(last.map(|last| at.min(last)));
        if let Some(row) = self.selected_row() {
            self.selected = Some(row.id.clone());
        }
    }

    fn selected_row(&self) -> Option<&BoardRow> {
        self.visible().nth(self.table.selected()?)
    }
}
