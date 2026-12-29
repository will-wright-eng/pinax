mod agent;
mod config;
mod doctor;
mod domain;
mod gh;
mod github;
mod list;
mod store;
mod sync;
mod tui;

use std::fs::{File, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use anyhow::Result;
use clap::{Parser, Subcommand};

use config::{Config, Paths};
use github::Https;
use store::Store;
use sync::{Log, Syncer};

const DEADLINE: Duration = Duration::from_secs(90);

/// Without a command, opens the board
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Refresh whatever is due, then exit
    Sync {
        /// Refresh one repo's open PRs
        #[arg(long, value_name = "ID", conflicts_with = "pr")]
        repo: Option<String>,
        /// Refresh one PR's detail
        #[arg(long, value_name = "ID")]
        pr: Option<String>,
        /// Where to find gh
        #[arg(long, value_name = "PATH", default_value = "gh")]
        gh_path: PathBuf,
    },
    /// Print the board, or the review queue, from cached data
    List {
        /// Print the review queue instead of the board
        #[arg(long)]
        queue: bool,
        /// Print JSON instead of a table
        #[arg(long)]
        json: bool,
    },
    /// Check gh, scopes, org access, launchd and data age
    Doctor,
    /// Manage the launchd job that keeps the data fresh
    #[command(subcommand)]
    Agent(Agent),
}

#[derive(Subcommand)]
enum Agent {
    /// Sync every 2 minutes, starting now
    Install,
    /// Stop syncing and remove the job
    Uninstall,
    /// Check that the job is loaded
    Status,
}

fn main() -> ExitCode {
    match run(Cli::parse().command) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("pinax: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(command: Option<Command>) -> Result<bool> {
    let deadline = Instant::now() + DEADLINE;
    let paths = Paths::new()?;
    let Some(command) = command else {
        tui::run(&paths, &Config::load(&paths.config())?)?;
        return Ok(true);
    };
    match command {
        Command::Sync { repo, pr, gh_path } => {
            paths.create_dir()?;
            let mut log = Log::open(&paths.dir.join("sync.log"))?;
            let result = sync(&paths, &mut log, repo, pr, &gh_path, deadline);
            if let Err(error) = &result {
                log.write(format!("{error:#}"));
            }
            result.map(|()| true)
        }
        Command::List { queue, json } => {
            let config = Config::load(&paths.config())?;
            let store = Store::open_read_only(&paths.database())?;
            let text = if queue {
                list::queue(&store, json, now())?
            } else {
                list::board(&store, &config, json, now())?
            };
            std::io::stdout().write_all(text.as_bytes())?;
            eprint!("{}", list::footer(&store, now())?);
            Ok(true)
        }
        Command::Doctor => {
            let config = Config::load(&paths.config())?;
            let report = doctor::run(&paths, &config, now(), deadline)?;
            std::io::stdout().write_all(report.text.as_bytes())?;
            Ok(report.problems == 0)
        }
        Command::Agent(action) => {
            match action {
                Agent::Install => agent::install(&paths)?,
                Agent::Uninstall => {
                    agent::uninstall(&paths)?;
                    println!("removed");
                    return Ok(true);
                }
                Agent::Status => {}
            }
            println!("{}", agent::status(&paths)?);
            Ok(true)
        }
    }
}

fn sync(
    paths: &Paths,
    log: &mut Log,
    repo: Option<String>,
    pr: Option<String>,
    gh_path: &Path,
    deadline: Instant,
) -> Result<()> {
    let lock = File::create(paths.dir.join("sync.lock"))?;
    if repo.is_none() && pr.is_none() {
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                eprintln!("another sync is already running");
                return Ok(());
            }
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
    }
    let store = Store::open(&paths.database())?;
    let github = Https::new();
    let gh_token = || gh::token(gh_path, deadline);
    let mut syncer = Syncer::new(store, &github, &gh_token, &now, deadline, log);
    match (repo, pr) {
        (Some(id), _) => syncer.sync_repo(&id),
        (_, Some(id)) => syncer.sync_pr(&id),
        _ => syncer.sync_due(),
    }
}

fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}
