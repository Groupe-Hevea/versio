//! The git operations gitoxide can't do yet, delegated to the `git` command: committing (so that the user's
//! signing configuration applies), tagging, fast-forwarding the working tree and pushing.

use crate::errors::{Context as _, Result};
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::{Command, Output};
use tracing::trace;

/// Answers git's credential requests from `GITHUB_USER` / `GITHUB_TOKEN` when fetches would use them too; the values
/// stay in the environment, so the token never shows up in a command line.
const ENV_CREDENTIAL_HELPER: &str =
  "!f() { test \"$1\" = get || exit 0; echo \"username=$GITHUB_USER\"; echo \"password=$GITHUB_TOKEN\"; }; f";

/// An identity to commit and tag with.
pub struct Identity<'a> {
  pub name: &'a str,
  pub email: &'a str
}

pub struct Git<'a> {
  workdir: &'a Path
}

impl<'a> Git<'a> {
  pub fn new(workdir: &'a Path) -> Git<'a> { Git { workdir } }

  fn command(&self) -> Command {
    let mut cmd = Command::new("git");
    // Never wait on a terminal prompt: versio mostly runs unattended.
    cmd.current_dir(self.workdir).env("GIT_TERMINAL_PROMPT", "0");
    cmd
  }

  fn run<I, S>(&self, mut cmd: Command, args: I) -> Result<Output>
  where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>
  {
    cmd.args(args);
    trace!("Running {:?}", cmd);
    let out = cmd.output().context("Unable to run `git`: is it installed and in the PATH?")?;
    Ok(out)
  }

  fn check<I, S>(&self, cmd: Command, args: I) -> Result<String>
  where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>
  {
    let out = self.run(cmd, args)?;
    if !out.status.success() {
      bail!("git failed ({}): {}", out.status, String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
  }

  fn with_identity(mut cmd: Command, who: &Identity) -> Command {
    cmd
      .env("GIT_AUTHOR_NAME", who.name)
      .env("GIT_AUTHOR_EMAIL", who.email)
      .env("GIT_COMMITTER_NAME", who.name)
      .env("GIT_COMMITTER_EMAIL", who.email);
    cmd
  }

  /// Stages changes to tracked files (but the `excluded` ones) plus `extra` paths, and commits them if there's
  /// anything staged.
  ///
  /// Untracked files are left alone unless listed in `extra`: a release only commits what it changed. Client-side
  /// hooks are skipped, as a release commit only touches versions and changelogs.
  pub fn commit(&self, message: &str, who: &Identity, extra: &[&Path], excluded: &[&Path]) -> Result<bool> {
    let mut update: Vec<OsString> = ["add", "--update", "--", "."].map(OsString::from).into();
    for path in excluded {
      let mut pathspec = OsString::from(":(exclude)");
      pathspec.push(path);
      update.push(pathspec);
    }
    self.check(self.command(), update)?;
    let extra: Vec<&&Path> = extra.iter().filter(|p| self.workdir.join(p).exists()).collect();
    if !extra.is_empty() {
      let mut args: Vec<&OsStr> = vec!["add".as_ref(), "--".as_ref()];
      args.extend(extra.iter().map(|p| p.as_os_str()));
      self.check(self.command(), args)?;
    }

    let staged = self.run(self.command(), ["diff", "--cached", "--quiet"])?;
    match staged.status.code() {
      Some(0) => return Ok(false),
      Some(1) => (),
      _ => bail!("Can't tell staged changes: {}", String::from_utf8_lossy(&staged.stderr).trim())
    }

    let cmd = Self::with_identity(self.command(), who);
    self.check(cmd, ["commit", "--quiet", "--no-verify", "--message", message])?;
    Ok(true)
  }

  /// Points `tag` at `target`, as a lightweight tag (never signed) or an annotated one (signed per git config).
  pub fn tag(&self, tag: &str, target: &str, annotation: Option<&str>, who: &Identity) -> Result<()> {
    match annotation {
      None => self.check(self.command(), ["-c", "tag.gpgSign=false", "tag", "--force", tag, target])?,
      Some(msg) => {
        let cmd = Self::with_identity(self.command(), who);
        self.check(cmd, ["tag", "--force", "--annotate", "--message", msg, tag, target])?
      }
    };
    Ok(())
  }

  /// Points the current branch and the index back at `target`: the working tree keeps its changes.
  pub fn reset(&self, target: &str) -> Result<()> {
    self.check(self.command(), ["reset", "--quiet", target])?;
    Ok(())
  }

  /// Points the current branch, the index and the working tree back at `target`: changes to tracked files are lost.
  pub fn reset_hard(&self, target: &str) -> Result<()> {
    self.check(self.command(), ["reset", "--quiet", "--hard", target])?;
    Ok(())
  }

  /// Points `refname` at `target`, or deletes it when there's none.
  pub fn set_ref(&self, refname: &str, target: Option<&str>) -> Result<()> {
    match target {
      Some(target) => self.check(self.command(), ["update-ref", refname, target])?,
      None => self.check(self.command(), ["update-ref", "-d", refname])?
    };
    Ok(())
  }

  /// Fast-forwards the current branch and working tree to `target`; fails if that's not a fast-forward.
  pub fn merge_ff_only(&self, target: &str) -> Result<()> {
    self
      .check(self.command(), ["merge", "--ff-only", "--quiet", target])
      .context("Can't pull: would not be a fast-forward")?;
    Ok(())
  }

  /// Pushes all `refspecs` in one atomic transaction: either the remote takes every update, or none.
  ///
  /// Each `(ref, expected)` lease lets that ref move only if the remote still has it at `expected`, so a concurrent
  /// release is rejected rather than overwritten.
  pub fn push_atomic(&self, remote: &str, refspecs: &[String], leases: &[(String, String)]) -> Result<()> {
    let mut cmd = self.command();
    if super::fetch::env_credentials().is_some() {
      cmd.args(["-c", &format!("credential.helper={}", ENV_CREDENTIAL_HELPER)]);
    }

    let mut args = vec!["push".to_string(), "--atomic".into(), "--porcelain".into()];
    args.extend(leases.iter().map(|(name, expected)| format!("--force-with-lease={}:{}", name, expected)));
    args.push(remote.to_string());
    args.extend(refspecs.iter().cloned());

    self.check(cmd, &args).with_context(|| format!("Push to {} rejected; nothing was published", remote))?;
    Ok(())
  }
}
