use std::io;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::Value;

/// `gh` can lose the stored login if it's killed while refreshing a token. Its own process
/// group keeps Ctrl-C and launchd from doing that, and `run` never kills it either.
fn command(gh: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(gh);
    command
        .args(args)
        .args(["--hostname", "github.com"])
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    command
}

fn run(gh: &Path, args: &[&str], deadline: Instant) -> Result<Output> {
    let mut child = command(gh, args)
        .spawn()
        .map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => anyhow::anyhow!("{} isn't installed", gh.display()),
            _ => error.into(),
        })?;
    while child.try_wait()?.is_none() {
        if Instant::now() >= deadline {
            bail!("`gh {}` didn't answer in time", args.join(" "));
        }
        sleep(Duration::from_millis(10));
    }
    Ok(child.wait_with_output()?)
}

pub fn token(gh: &Path, deadline: Instant) -> Result<String> {
    let output = run(gh, &["auth", "token"], deadline)?;
    let token = String::from_utf8(output.stdout)?.trim().to_owned();
    if !output.status.success() || token.is_empty() {
        let reason = String::from_utf8_lossy(&output.stderr);
        bail!("`gh` has no token ({}), run `gh auth login`", reason.trim());
    }
    Ok(token)
}

pub fn login(gh: &Path, deadline: Instant) -> Result<Value> {
    let output = run(
        gh,
        &["auth", "status", "--active", "--json", "hosts"],
        deadline,
    )?;
    let status: Value = serde_json::from_slice(&output.stdout).with_context(|| {
        let reason = String::from_utf8_lossy(&output.stderr);
        format!("can't read `gh auth status`: {}", reason.trim())
    })?;
    Ok(status["hosts"]["github.com"][0].clone())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use super::*;

    fn fake_gh(dir: &Path, script: &str) -> PathBuf {
        let path = dir.join("gh");
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(10)
    }

    #[test]
    fn returns_the_token() {
        let dir = tempfile::tempdir().unwrap();
        let gh = fake_gh(
            dir.path(),
            r#"[ "$*" = "auth token --hostname github.com" ] && echo gho_test"#,
        );
        assert_eq!(token(&gh, soon()).unwrap(), "gho_test");
    }

    #[test]
    fn explains_a_missing_login() {
        let dir = tempfile::tempdir().unwrap();
        let gh = fake_gh(dir.path(), "echo 'no oauth token found' >&2; exit 1");
        let error = token(&gh, soon()).unwrap_err().to_string();
        assert!(error.contains("no oauth token found") && error.contains("gh auth login"));
    }

    #[test]
    fn ignores_tokens_from_the_environment() {
        let removed: Vec<_> = command(Path::new("gh"), &[])
            .get_envs()
            .filter(|(_, value)| value.is_none())
            .map(|(name, _)| name.to_owned())
            .collect();
        assert_eq!(removed, ["GH_TOKEN", "GITHUB_TOKEN"]);
    }

    #[test]
    fn gives_up_on_a_slow_gh_without_killing_it() {
        let dir = tempfile::tempdir().unwrap();
        let done = dir.path().join("done");
        let gh = fake_gh(
            dir.path(),
            &format!("sleep 0.5; touch '{}'", done.display()),
        );

        let error = token(&gh, Instant::now() + Duration::from_millis(50)).unwrap_err();
        assert!(error.to_string().contains("in time"));
        assert!(!done.exists());

        sleep(Duration::from_secs(2));
        assert!(done.exists());
    }
}
