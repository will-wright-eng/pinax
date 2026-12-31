use ratatui::crossterm::event::{Event, KeyCode, KeyModifiers};

use super::list::List;
use crate::github::queries::PrDetailNode;
use crate::store::{BoardRow, PrRow, Scope};

pub struct App {
    pub active_days: u32,
    pub warnings: Vec<String>,
    pub sync_error: Option<String>,
    pub is_syncing: bool,
    pub is_outdated: bool,
    pub shows_help: bool,
    pub board: List<BoardRow>,
    pub queue: List<PrRow>,
    pub scope: Scope,
    pub shows_queue: bool,
    pub synced_at: Option<i64>,
    pub repos_synced_at: Option<i64>,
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

/// What's on screen. `Message` stands in for the board when there's nothing to show yet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Message,
    Board,
    Queue,
    Repo,
    Pr,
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

impl PrView {
    fn new(row: &PrRow) -> Self {
        Self {
            row: row.clone(),
            detail: None,
            synced_at: None,
            scroll: 0,
            height: 0,
            is_expanded: false,
        }
    }
}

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
            queue: List::new(),
            scope: Scope::Personal,
            shows_queue: false,
            synced_at: None,
            repos_synced_at: None,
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
        if key.code == KeyCode::Tab && self.pr.is_none() && self.repo.is_none() {
            self.switch_home();
            return None;
        }
        if !self.is_typing() {
            match key.code {
                KeyCode::Char('a') if matches!(self.place(), Place::Board | Place::Queue) => {
                    self.scope = match self.scope {
                        Scope::Personal => Scope::All,
                        Scope::All => Scope::Personal,
                    };
                    return Some(Effect::Load);
                }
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
        } else if self.shows_queue {
            self.update_queue(event, key.code)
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

    fn update_queue(&mut self, event: &Event, key: KeyCode) -> Option<Effect> {
        if self.queue.handle(event, key) || key != KeyCode::Enter {
            return None;
        }
        self.pr = Some(PrView::new(self.queue.selected()?));
        Some(Effect::Load)
    }

    /// Swaps the board and the queue, which share one search.
    fn switch_home(&mut self) {
        if self.shows_queue {
            self.board.search_for(self.queue.search.clone());
        } else {
            self.queue.search_for(self.board.search.clone());
        }
        self.shows_queue = !self.shows_queue;
        self.board.is_typing = false;
        self.queue.is_typing = false;
    }

    fn update_repo(&mut self, event: &Event, key: KeyCode) -> Option<Effect> {
        let prs = &mut self.repo.as_mut()?.prs;
        if prs.handle(event, key) {
            return None;
        }
        match key {
            KeyCode::Esc => self.repo = None,
            KeyCode::Enter => self.pr = Some(PrView::new(prs.selected()?)),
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

    pub fn place(&self) -> Place {
        if self.is_outdated {
            Place::Message
        } else if self.pr.is_some() {
            Place::Pr
        } else if self.repo.is_some() {
            Place::Repo
        } else if self.board.rows.is_empty()
            && self.synced_at.is_none()
            && self.repos_synced_at.is_none()
        {
            Place::Message
        } else if self.shows_queue {
            Place::Queue
        } else {
            Place::Board
        }
    }

    /// The board mixes data from the queue and repos syncs, so it's only as fresh as the older one.
    pub fn board_synced_at(&self) -> Option<i64> {
        self.synced_at.min(self.repos_synced_at)
    }

    pub fn is_searching(&self) -> bool {
        match (&self.pr, &self.repo) {
            (Some(_), _) => false,
            (None, Some(repo)) => repo.prs.is_searching(),
            (None, None) if self.shows_queue => self.queue.is_searching(),
            (None, None) => self.board.is_searching(),
        }
    }

    pub fn is_typing(&self) -> bool {
        match (&self.pr, &self.repo) {
            (Some(_), _) => false,
            (None, Some(repo)) => repo.prs.is_typing,
            (None, None) => self.board.is_typing || self.queue.is_typing,
        }
    }

    pub fn url(&self) -> Option<String> {
        match (&self.pr, &self.repo) {
            (Some(pr), _) => Some(pr.row.url.clone()),
            (None, Some(repo)) => Some(repo.prs.selected()?.url.clone()),
            (None, None) if self.shows_queue => Some(self.queue.selected()?.url.clone()),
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
