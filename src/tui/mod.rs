mod app;
mod board;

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

pub fn run(paths: &Paths, config: &Config) -> Result<()> {
    if !stdout().is_terminal() {
        bail!("the board needs a terminal, use `pinax list` instead");
    }
    let mut session = Session {
        paths,
        config,
        store: None,
        seen: None,
        sync: None,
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
    sync: Option<Child>,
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
            self.sync = Some(start_sync()?);
        }

        let mut next_tick = Instant::now() + TICK;
        loop {
            terminal.draw(|frame| board::draw(frame, &mut self.app, now()))?;
            if event::poll(next_tick.saturating_duration_since(Instant::now()))? {
                match self.app.update(&event::read()?) {
                    Some(Effect::Quit) => return Ok(()),
                    Some(Effect::Open(url)) => open_in_browser(&url)?,
                    None => {}
                }
            }
            if Instant::now() >= next_tick {
                self.refresh()?;
                self.check_sync()?;
                next_tick = Instant::now() + TICK;
            }
        }
    }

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
        self.app.is_outdated = !store.is_current()?;
        if !self.app.is_outdated {
            let rows = store.board(self.config.pushed_since(now()))?;
            let synced_at = store.tier(Tier::Queue)?.last_success_at;
            self.app.load(rows, synced_at, warnings(store)?);
        }
        Ok(())
    }

    fn check_sync(&mut self) -> Result<()> {
        let Some(sync) = &mut self.sync else {
            return Ok(());
        };
        let Some(status) = sync.try_wait()? else {
            return Ok(());
        };
        let mut stderr = Vec::new();
        if let Some(pipe) = &mut sync.stderr {
            pipe.read_to_end(&mut stderr)?;
        }
        self.sync = None;
        if !status.success() {
            let stderr = String::from_utf8_lossy(&stderr);
            let last = stderr.lines().last().unwrap_or("sync failed");
            let error = last.strip_prefix("pinax: ").unwrap_or(last);
            self.app.sync_error = Some(one_line(error));
        }
        Ok(())
    }
}

fn start_sync() -> Result<Child> {
    Ok(Command::new(env::current_exe()?)
        .arg("sync")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?)
}

fn open_in_browser(url: &str) -> Result<()> {
    Command::new("/usr/bin/open")
        .arg(url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    Ok(())
}

#[cfg(test)]
mod tests;
