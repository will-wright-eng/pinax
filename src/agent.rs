use std::os::unix::fs::MetadataExt;
use std::path::{Path, absolute};
use std::process::Command;
use std::{env, fs};

use anyhow::{Context, Result, bail};
use serde_json::Value;

use crate::config::Paths;
use crate::domain::Tier;

const LABEL: &str = "dev.pinax.sync";

pub fn install(paths: &Paths) -> Result<()> {
    let pinax = absolute(env::current_exe()?)?;
    let gh = env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .map(|dir| dir.join("gh"))
        .find(|gh| gh.is_file())
        .context("gh isn't on your PATH")?;

    let plist = paths.agent();
    fs::create_dir_all(plist.parent().unwrap_or(&paths.home))?;
    fs::write(&plist, render(&pinax, &absolute(gh)?)?)
        .with_context(|| format!("can't write {}", plist.display()))?;

    unload(paths)?;
    launchctl(&["bootstrap", &domain(paths)?, utf8(&plist)?])
}

pub fn uninstall(paths: &Paths) -> Result<()> {
    let was_loaded = unload(paths)?;
    let plist = paths.agent();
    if plist.exists() {
        fs::remove_file(&plist).with_context(|| format!("can't remove {}", plist.display()))?;
    } else if !was_loaded {
        bail!("not installed");
    }
    Ok(())
}

/// Describes a working job, or fails with what's wrong and how to fix it.
pub fn status(paths: &Paths) -> Result<String> {
    let plist = paths.agent();
    if !plist.exists() {
        bail!("not installed, run `pinax agent install`");
    }
    let json = Command::new("/usr/bin/plutil")
        .args(["-convert", "json", "-o", "-"])
        .arg(&plist)
        .output()?
        .stdout;
    let job: Value =
        serde_json::from_slice(&json).with_context(|| format!("can't read {}", plist.display()))?;
    let command = job["ProgramArguments"].as_array().into_iter().flatten();
    let command: Vec<_> = command.filter_map(Value::as_str).collect();

    let is_gone = |arg: &&&str| arg.starts_with('/') && !Path::new(arg).exists();
    if let Some(gone) = command.iter().find(is_gone) {
        bail!("{gone} is gone, run `pinax agent install` again");
    }
    if !is_loaded(paths)? {
        bail!("installed but not loaded, run `pinax agent install` again");
    }
    Ok(format!("loaded, runs `{}`", command.join(" ")))
}

fn is_loaded(paths: &Paths) -> Result<bool> {
    Ok(launchctl(&["print", &format!("{}/{LABEL}", domain(paths)?)]).is_ok())
}

fn unload(paths: &Paths) -> Result<bool> {
    let loaded = is_loaded(paths)?;
    if loaded {
        launchctl(&["bootout", &format!("{}/{LABEL}", domain(paths)?)])?;
    }
    Ok(loaded)
}

fn domain(paths: &Paths) -> Result<String> {
    Ok(format!("gui/{}", fs::metadata(&paths.home)?.uid()))
}

fn launchctl(args: &[&str]) -> Result<()> {
    let output = Command::new("/bin/launchctl").args(args).output()?;
    if !output.status.success() {
        let reason = String::from_utf8_lossy(&output.stderr);
        bail!("launchctl {}: {}", args[0], reason.trim());
    }
    Ok(())
}

fn utf8(path: &Path) -> Result<&str> {
    path.to_str()
        .with_context(|| format!("{} isn't valid UTF-8", path.display()))
}

fn render(pinax: &Path, gh: &Path) -> Result<String> {
    let escape = |path| -> Result<String> {
        let path = utf8(path)?.replace('&', "&amp;");
        Ok(path.replace('<', "&lt;").replace('>', "&gt;"))
    };
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN"
  "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>             <string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{}</string>
    <string>sync</string>
    <string>--gh-path</string>
    <string>{}</string>
  </array>
  <key>StartInterval</key>     <integer>{}</integer>
  <key>RunAtLoad</key>         <true/>
  <key>ProcessType</key>       <string>Background</string>
</dict>
</plist>
"#,
        escape(pinax)?,
        escape(gh)?,
        Tier::Queue.interval()
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn writes_a_plist_that_launchd_can_read() {
        let dir = tempfile::tempdir().unwrap();
        let plist = dir.path().join("job.plist");
        let text = render(Path::new("/a <b> & c/pinax"), Path::new("/bin/gh")).unwrap();
        fs::write(&plist, text).unwrap();

        let output = Command::new("/usr/bin/plutil")
            .args(["-convert", "json", "-o", "-"])
            .arg(&plist)
            .output()
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&output.stdout).unwrap(),
            json!({
                "Label": "dev.pinax.sync",
                "ProgramArguments": ["/a <b> & c/pinax", "sync", "--gh-path", "/bin/gh"],
                "StartInterval": 120,
                "RunAtLoad": true,
                "ProcessType": "Background",
            })
        );
    }

    #[test]
    fn status_explains_a_missing_job_or_binary() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::under(dir.path().to_owned());
        let problem = || status(&paths).unwrap_err().to_string();
        assert!(problem().starts_with("not installed"));

        fs::create_dir_all(paths.agent().parent().unwrap()).unwrap();
        let text = render(Path::new("/bin/sh"), Path::new("/moved/gh")).unwrap();
        fs::write(paths.agent(), text).unwrap();
        assert!(problem().starts_with("/moved/gh is gone"));
    }
}
