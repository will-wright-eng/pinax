use std::fmt::Display;
use std::fs::{File, OpenOptions};
use std::io::{IsTerminal, Read, Write, stderr};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use anyhow::{Context, Result};
use jiff::{Timestamp, Unit};

const MAX_BYTES: usize = 1024 * 1024;

pub struct Log(File);

impl Log {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .mode(0o600)
            .open(path)
            .with_context(|| format!("can't open {}", path.display()))?;
        if file.metadata()?.len() > MAX_BYTES as u64 {
            keep_tail(&mut file)?;
        }
        Ok(Self(file))
    }

    pub fn show(&mut self, text: impl Display) {
        // The TUI reads a sync's stderr only once it exits, so a full pipe would hang both.
        if stderr().is_terminal() {
            eprintln!("{text}");
        }
        self.write(text);
    }

    pub fn write(&mut self, text: impl Display) {
        let now = Timestamp::now();
        let now = now.round(Unit::Second).unwrap_or(now);
        // A full disk shouldn't stop a sync that can still use the network.
        let _ = writeln!(self.0, "{now} {text}");
    }
}

fn keep_tail(file: &mut File) -> Result<()> {
    let mut old = Vec::new();
    file.read_to_end(&mut old)?;
    let tail = &old[old.len() - MAX_BYTES / 2..];
    let start = tail.iter().position(|byte| *byte == b'\n').unwrap_or(0);
    file.set_len(0)?;
    file.write_all(tail[start..].trim_ascii_start())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn keeps_only_recent_lines_at_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sync.log");
        let lines: String = (0..200_000).map(|n| format!("line {n}\n")).collect();
        assert!(lines.len() > MAX_BYTES);
        fs::write(&path, &lines).unwrap();

        Log::open(&path).unwrap().write("newest");

        let kept = fs::read_to_string(&path).unwrap();
        assert!(kept.len() < MAX_BYTES * 2 / 3);
        assert!(kept.starts_with("line ") && lines.contains(kept.lines().next().unwrap()));
        assert!(kept.contains("line 199999\n") && kept.ends_with("newest\n"));
    }
}
