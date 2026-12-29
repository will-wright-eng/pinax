use ratatui::crossterm::event::{Event, KeyCode, KeyModifiers};

use super::list::List;
use crate::github::queries::PrDetailNode;
use crate::store::{BoardRow, PrRow};

pub struct App {
    pub active_days: u32,
    pub warnings: Vec<String>,
    pub sync_error: Option<String>,
    pub is_syncing: bool,
    pub is_outdated: bool,
    pub shows_help: bool,
    pub board: List<BoardRow>,
    pub synced_at: Option<i64>,
    pub repo: Option<RepoView>,
    pub pr: Option<PrView>,
}

pub struct RepoView {
    pub id: String,
    pub name: String,
    pub prs: List<PrRow>,
    pub synced_at: Option<i64>,
}

pub struct PrView {
    pub row: PrRow,
    pub detail: Option<PrDetailNode>,
    pub synced_at: Option<i64>,
    pub scroll: usize,
    pub height: usize,
    pub is_expanded: bool,
}

#[derive(Debug, PartialEq)]
pub enum Effect {
    Quit,
    Open(String),
    /// Another level is on screen now and needs its data.
    Load,
}

/// What a targeted sync should refresh, as arguments for `pinax sync`.
pub type Target = [String; 2];

impl App {
    pub fn new(active_days: u32) -> Self {
        Self {
            active_days,
            warnings: Vec::new(),
            sync_error: None,
            is_syncing: false,
            is_outdated: false,
            shows_help: false,
            board: List::new(),
            synced_at: None,
            repo: None,
            pr: None,
        }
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
        if !self.is_typing() {
            match key.code {
                KeyCode::Char('q') => return Some(Effect::Quit),
                KeyCode::Char('b') => return self.url().map(Effect::Open),
                KeyCode::Char('?') => {
                    self.shows_help = true;
                    return None;
                }
                _ => {}
            }
        }
        if self.pr.is_some() {
            self.update_pr(key.code)
        } else if self.repo.is_some() {
            self.update_repo(event, key.code)
        } else {
            self.update_board(event, key.code)
        }
    }

    fn update_board(&mut self, event: &Event, key: KeyCode) -> Option<Effect> {
        if self.board.handle(event, key) || key != KeyCode::Enter {
            return None;
        }
        let row = self.board.selected()?;
        self.repo = Some(RepoView {
            id: row.id.clone(),
            name: row.name.clone(),
            prs: List::new(),
            synced_at: None,
        });
        Some(Effect::Load)
    }

    fn update_repo(&mut self, event: &Event, key: KeyCode) -> Option<Effect> {
        let prs = &mut self.repo.as_mut()?.prs;
        if prs.handle(event, key) {
            return None;
        }
        match key {
            KeyCode::Esc => self.repo = None,
            KeyCode::Enter => {
                self.pr = Some(PrView {
                    row: prs.selected()?.clone(),
                    detail: None,
                    synced_at: None,
                    scroll: 0,
                    height: 0,
                    is_expanded: false,
                });
            }
            _ => return None,
        }
        Some(Effect::Load)
    }

    fn update_pr(&mut self, key: KeyCode) -> Option<Effect> {
        let view = self.pr.as_mut()?;
        match key {
            KeyCode::Down | KeyCode::Char('j') => view.scroll += 1,
            KeyCode::Up | KeyCode::Char('k') => view.scroll = view.scroll.saturating_sub(1),
            KeyCode::PageDown => view.scroll += view.height,
            KeyCode::PageUp => view.scroll = view.scroll.saturating_sub(view.height),
            KeyCode::Enter => view.is_expanded = !view.is_expanded,
            KeyCode::Esc => {
                self.pr = None;
                return Some(Effect::Load);
            }
            _ => {}
        }
        None
    }

    fn is_typing(&self) -> bool {
        match (&self.pr, &self.repo) {
            (Some(_), _) => false,
            (None, Some(repo)) => repo.prs.is_typing,
            (None, None) => self.board.is_typing,
        }
    }

    fn url(&self) -> Option<String> {
        match (&self.pr, &self.repo) {
            (Some(pr), _) => Some(pr.row.url.clone()),
            (None, Some(repo)) => Some(repo.prs.selected()?.url.clone()),
            (None, None) => Some(format!(
                "https://github.com/{}",
                self.board.selected()?.name
            )),
        }
    }

    /// The level on screen, if it has its own sync, and the age of its data.
    pub fn target(&self) -> Option<(Target, Option<i64>)> {
        match (&self.pr, &self.repo) {
            (Some(pr), _) => Some((["--pr".into(), pr.row.id.clone()], pr.synced_at)),
            (None, Some(repo)) => Some((["--repo".into(), repo.id.clone()], repo.synced_at)),
            (None, None) => None,
        }
    }
}
