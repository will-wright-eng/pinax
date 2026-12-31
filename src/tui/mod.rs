mod app;
mod board;
mod draw;
mod keys;
mod list;
mod markdown;
mod pr;
mod queue;
mod repo;

use std::env;
use std::io::{IsTerminal, Read, stdout};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use ratatui::DefaultTerminal;
use ratatui::crossterm::event;

use crate::config::{Config, Paths};
use crate::domain::{Tier, one_line};
use crate::list::warnings;
use crate::now;
use crate::store::Store;
use crate::sync::is_due;
use app::{App, Effect};

const TICK: Duration = Duration::from_secs(1);
const TICK_WHILE_SYNCING: Duration = Duration::from_millis(200);
const FRESH_FOR: i64 = 60;

pub fn run(paths: &Paths, config: &Config) -> Result<()> {
    if !stdout().is_terminal() {
        bail!("the board needs a terminal, use `pinax list` instead");
    }
    let mut session = Session {
        paths,
        config,
        store: None,
        seen: None,
        syncs: Vec::new(),
        app: App::new(config.active_days),
    };
    let mut terminal = ratatui::try_init()?;
    let result = session.run(&mut terminal);
    ratatui::restore();
    result
}

struct Session<'a> {
    paths: &'a Paths,
    config: &'a Config,
    store: Option<Store>,
    seen: Option<i64>,
    syncs: Vec<(Vec<String>, Child)>,
    app: App,
}

impl Session<'_> {
    fn run(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        self.refresh()?;
        let is_overdue = match &self.store {
            Some(store) => is_due(store.tier(Tier::Queue)?.next_due_at, now()),
            None => true,
        };
        if is_overdue {
            self.start_sync(vec![])?;
        }

        let mut ticked = Instant::now();
        loop {
            self.app.is_syncing = !self.syncs.is_empty();
            terminal.draw(|frame| draw::draw(frame, &mut self.app, now()))?;
            let tick = if self.app.is_syncing {
                TICK_WHILE_SYNCING
            } else {
                TICK
            };
            if event::poll(tick.saturating_sub(ticked.elapsed()))? {
                match self.app.update(&event::read()?) {
                    Some(Effect::Quit) => return Ok(()),
                    Some(Effect::Open(url)) => open_in_browser(&url)?,
                    Some(Effect::Load) => self.show_level()?,
                    None => {}
                }
            }
            if ticked.elapsed() >= tick {
                self.refresh()?;
                if self.collect_syncs()? {
                    self.refresh()?;
                }
                ticked = Instant::now();
            }
        }
    }

    fn show_level(&mut self) -> Result<()> {
        self.app.sync_error = None;
        self.load()?;
        if let Some((target, synced_at)) = self.app.target()
            && synced_at.is_none_or(|at| now() - at > FRESH_FOR)
        {
            self.start_sync(target.into())?;
        }
        Ok(())
    }

    /// Reloads what's on screen if another process has changed the database.
    fn refresh(&mut self) -> Result<()> {
        if self.store.is_none() {
            self.store = Store::open_read_only(&self.paths.database()).ok();
        }
        let Some(store) = &self.store else {
            return Ok(());
        };
        let version = Some(store.data_version()?);
        if self.seen == version {
            return Ok(());
        }
        self.seen = version;
        self.load()
    }

    fn load(&mut self) -> Result<()> {
        let Some(store) = &self.store else {
            return Ok(());
        };
        let app = &mut self.app;
        app.is_outdated = !store.is_current()?;
        if app.is_outdated {
            return Ok(());
        }
        let synced_at = store.tier(Tier::Queue)?.last_success_at;
        if app.synced_at != synced_at {
            app.sync_error = None;
        }
        app.synced_at = synced_at;
        app.repos_synced_at = store.tier(Tier::Repos)?.last_success_at;
        app.warnings = warnings(store)?;
        app.board
            .load(store.board(self.config.pushed_since(now()), app.scope)?);
        app.queue.load(store.queue(app.scope)?);
        if let Some(view) = &mut app.repo {
            view.prs.load(store.repo_prs(&view.id, app.scope)?);
            view.synced_at = store.prs_fetched_at(&view.id)?;
        }
        if let Some(view) = &mut app.pr {
            if let Some(row) = store.pr(&view.row.id)? {
                view.row = row;
            }
            if let Some((json, fetched_at)) = store.pr_detail(&view.row.id)? {
                view.detail = serde_json::from_str(&json).ok();
                view.synced_at = view.detail.is_some().then_some(fetched_at);
            }
        }
        Ok(())
    }

    fn start_sync(&mut self, target: Vec<String>) -> Result<()> {
        if self.syncs.iter().any(|(running, _)| *running == target) {
            return Ok(());
        }
        let child = Command::new(env::current_exe()?)
            .arg("sync")
            .args(&target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        self.syncs.push((target, child));
        Ok(())
    }

    /// Notes the errors of syncs that have ended, and says whether any have.
    fn collect_syncs(&mut self) -> Result<bool> {
        let before = self.syncs.len();
        for (target, mut child) in std::mem::take(&mut self.syncs) {
            let Some(status) = child.try_wait()? else {
                self.syncs.push((target, child));
                continue;
            };
            let mut stderr = Vec::new();
            if let Some(pipe) = &mut child.stderr {
                pipe.read_to_end(&mut stderr)?;
            }
            if !status.success() {
                let stderr = String::from_utf8_lossy(&stderr);
                let last = stderr.lines().last().unwrap_or("sync failed");
                let error = last.strip_prefix("pinax: ").unwrap_or(last);
                self.app.sync_error = Some(one_line(error));
            }
        }
        Ok(self.syncs.len() < before)
    }
}

fn open_in_browser(url: &str) -> Result<()> {
    if url.starts_with("https://github.com/") {
        Command::new("/usr/bin/open")
            .arg(url)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
