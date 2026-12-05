//! The git operations gitoxide can't do yet, delegated to the `git` command: committing (so that the user's
//! signing configuration applies), tagging, fast-forwarding the working tree and pushing.

use super::fetch::EnvCredentials;
use crate::errors::{Context as _, Result};
use std::ffi::{OsStr, OsString};
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use tracing::trace;

/// Answers git's credential requests from `GITHUB_USER` / `GITHUB_TOKEN` when fetches would use them too, for the
/// host `VERSIO_GITHUB_HOST` over https only; the values stay in the environment, so the token never shows up in a
/// command line.
const ENV_CREDENTIAL_HELPER: &str = "!f() { test \"$1\" = get || exit 0; while IFS== read -r k v; do case \"$k\" in \
                                     protocol) p=\"$v\" ;; host) h=\"$v\" ;; esac; done; test \"$p\" = https && test \
                                     \"$h\" = \"$VERSIO_GITHUB_HOST\" || exit 0; echo \"username=$GITHUB_USER\"; echo \
                                     \"password=$GITHUB_TOKEN\"; }; f";

/// Why `git` couldn't run: only when it isn't found is it worth asking whether it is installed.
fn unable_to_run(e: std::io::Error) -> anyhow::Error {
  match e.kind() {
    std::io::ErrorKind::NotFound => bad!("Unable to run `git`: is it installed and in the PATH?"),
    _ => anyhow::Error::new(e).context("Unable to run `git`")
  }
}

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
    cmd.output().map_err(unable_to_run)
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

  /// As `check`, with `input` on the standard input of the command.
  fn check_input<I, S>(&self, mut cmd: Command, args: I, input: &[u8]) -> Result<String>
  where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>
  {
    cmd.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    trace!("Running {:?}", cmd);
    let mut child = cmd.spawn().map_err(unable_to_run)?;
    let mut stdin = child.stdin.take().expect("piped stdin");
    // Written apart from reading the output, so that neither waits on the other with a full pipe.
    let (written, out) = std::thread::scope(|scope| {
      let writer = scope.spawn(move || stdin.write_all(input));
      let out = child.wait_with_output();
      (writer.join().expect("the writer doesn't panic"), out)
    });
    // A git that fails may stop reading its input: its own error says more than the broken pipe.
    let out = out?;
    if !out.status.success() {
      bail!("git failed ({}): {}", out.status, String::from_utf8_lossy(&out.stderr).trim());
    }
    written?;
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

  /// Stages all changes but those to the `excluded` paths, new files included but those that git ignores, and commits
  /// them if there's anything staged.
  ///
  /// The working tree was clean before the release: what changed since is the release's, files that the hooks made
  /// or that were made while the release was paused included. Client-side hooks are skipped, as a release commit only
  /// touches versions and changelogs.
  pub fn commit(&self, message: &str, who: &Identity, excluded: &[&Path]) -> Result<bool> {
    let mut add: Vec<OsString> = ["add", "--all", "--", "."].map(OsString::from).into();
    for path in excluded {
      let mut pathspec = OsString::from(":(exclude)");
      pathspec.push(path);
      add.push(pathspec);
    }
    self.check(self.command(), add)?;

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

  /// Points `tag` at `target`, as an annotated tag (signed per git config). Lightweight tags are only refs: see
  /// `update_refs`. The message goes through the standard input: it can be longer than a command line.
  pub fn tag_annotated(&self, tag: &str, target: &str, message: &str, who: &Identity) -> Result<()> {
    let cmd = Self::with_identity(self.command(), who);
    self.check_input(cmd, ["tag", "--force", "--annotate", "--file=-", tag, target], message.as_bytes())?;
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

  /// Removes the untracked files of the working tree, but those that git ignores.
  pub fn remove_untracked(&self) -> Result<()> {
    self.check(self.command(), ["clean", "--quiet", "--force", "-d"])?;
    Ok(())
  }

  /// Points each ref at the object it goes with, in one transaction: all of them move, or none.
  pub fn update_refs(&self, updates: &[(String, String)]) -> Result<()> {
    let input: String = updates.iter().map(|(refname, target)| format!("update {} {}\n", refname, target)).collect();
    self.check_input(self.command(), ["update-ref", "--stdin"], input.as_bytes())?;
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
  ///
  /// The credentials `creds`, if any, answer before git's configuration.
  pub fn push_atomic(
    &self, remote: &str, refspecs: &[String], leases: &[(String, String)], creds: Option<&EnvCredentials>
  ) -> Result<()> {
    let mut cmd = self.command();
    if let Some(creds) = creds {
      with_env_credentials(&mut cmd, creds);
    }

    let mut args = vec!["push".to_string(), "--atomic".into(), "--porcelain".into()];
    args.extend(leases.iter().map(|(name, expected)| format!("--force-with-lease={}:{}", name, expected)));
    args.push(remote.to_string());
    args.extend(refspecs.iter().cloned());

    let out = self.run(cmd, &args)?;
    if !out.status.success() {
      // The porcelain output tells why, ref by ref: git's own error may only give a status code.
      let stdout = String::from_utf8_lossy(&out.stdout);
      let mut why = String::from_utf8_lossy(&out.stderr).trim().to_string();
      for rejected in stdout.lines().filter(|line| line.starts_with('!')) {
        why = format!("{}\n{}", why, rejected);
      }
      let failed = bad!("git failed ({}): {}", out.status, why);
      return Err(failed.context(format!("Push to {} rejected; nothing was published", remote)));
    }
    Ok(())
  }
}

/// Makes `cmd` (a `git` command) take the credentials `creds`, as fetches do: before git's configured helpers, which
/// only answer the requests they leave, so that both get the same credentials.
fn with_env_credentials(cmd: &mut Command, creds: &EnvCredentials) {
  cmd
    .env("GITHUB_USER", &creds.user)
    .env("GITHUB_TOKEN", &creds.token)
    .env("VERSIO_GITHUB_HOST", &creds.host)
    // An empty helper clears the list of the configured ones.
    .args(["-c", "credential.helper="])
    .args(["-c", &format!("credential.helper={}", ENV_CREDENTIAL_HELPER)]);
}

#[cfg(test)]
mod test {
  use super::{EnvCredentials, Git, Identity, unable_to_run, with_env_credentials};
  use std::path::Path;
  use std::process::Command;

  fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").current_dir(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {:?}: {}", args, String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
  }

  /// A repository with one commit, whose own config leaves the user's signing setup out.
  fn repo() -> tempfile::TempDir {
    let dir = tempfile::TempDir::new().unwrap();
    git(dir.path(), &["init", "-q"]);
    for (key, value) in [("tag.gpgSign", "false"), ("tag.forceSignAnnotated", "false"), ("commit.gpgSign", "false")] {
      git(dir.path(), &["config", key, value]);
    }
    let who = ["-c", "user.name=Test", "-c", "user.email=test@example.com"];
    git(dir.path(), &[&who[..], &["commit", "-q", "--no-verify", "--allow-empty", "-m", "init"]].concat());
    dir
  }

  /// The annotation of the previous release tag holds the version of every project: with thousands of them, it is
  /// longer than a command line can be (128 KiB on Linux).
  #[test]
  fn long_annotations_make_a_tag() {
    let dir = repo();
    let versions: Vec<String> = (0 .. 10_000).map(|id| format!("\"{}\":\"1.2.3\"", id)).collect();
    let message = format!("{{\"versions\":{{{}}}}}", versions.join(","));
    assert!(message.len() > 128 * 1024);
    let who = Identity { name: "Versio", email: "versio@example.com" };
    Git::new(dir.path()).tag_annotated("prev", "HEAD", &message, &who).unwrap();
    assert_eq!(git(dir.path(), &["tag", "-l", "--format=%(contents)", "prev"]).trim_end(), message);
  }

  /// The credentials of the environment answer before the helpers of git's configuration, as in a fetch, and only for
  /// GitHub over https.
  #[test]
  fn env_credentials_answer_first_and_only_for_github() {
    let dir = repo();
    git(dir.path(), &["config", "credential.helper", "!f() { echo username=stored; echo password=stored; }; f"]);
    let creds = EnvCredentials { user: "u".into(), token: "t".into(), host: "github.com".into() };
    let fill = |request: &str| {
      let mut cmd = Git::new(dir.path()).command();
      cmd.env_remove("GIT_ASKPASS").env_remove("SSH_ASKPASS");
      with_env_credentials(&mut cmd, &creds);
      let input = format!("{}\n", request);
      Git::new(dir.path()).check_input(cmd, ["credential", "fill"], input.as_bytes()).unwrap_or_default()
    };
    assert!(fill("protocol=https\nhost=github.com\n").contains("username=u\npassword=t\n"));
    for other in ["protocol=http\nhost=github.com\n", "protocol=https\nhost=evil.example\n"] {
      assert!(!fill(other).contains("password=t"), "{:?} gets the token", other);
    }
  }

  #[test]
  fn only_a_missing_git_is_said_not_installed() {
    let message = |e| format!("{:#}", unable_to_run(e));
    assert!(message(std::io::ErrorKind::NotFound.into()).contains("is it installed"));
    // E2BIG, as for a command line too long.
    let too_long = message(std::io::Error::from_raw_os_error(7));
    assert!(too_long.starts_with("Unable to run `git`: ") && !too_long.contains("installed"), "{}", too_long);
  }
}
