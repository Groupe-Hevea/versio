//! Shared harness for end-to-end tests: builds throwaway git repositories and runs the versio binary in them.

#![allow(dead_code)]

pub mod github_api;
pub mod monorepo;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use tempfile::TempDir;

/// A fixed date keeps the commits created by the fixtures reproducible.
const FIXED_DATE: &str = "2026-01-01T00:00:00Z";

/// Drops the options and the host, then runs the remote command locally, from `{root}`.
const FAKE_SSH: &str = r#"#!/bin/sh
cd "{root}" || exit 1
while [ $# -gt 0 ]; do
  case "$1" in
    -o|-p|-i|-l) shift 2 ;;
    -*) shift ;;
    *) break ;;
  esac
done
shift
exec sh -c "$*"
"#;

pub struct Sandbox {
  _tmp: TempDir,
  pub home: PathBuf,
  pub work: PathBuf,
  pub remote: Option<PathBuf>,
  /// Directory put first in the PATH, for fake programs such as `ssh`.
  bin: Option<PathBuf>
}

impl Sandbox {
  /// A repository with no remote.
  pub fn local() -> Sandbox {
    let tmp = TempDir::new().expect("tempdir");
    let home = tmp.path().join("home");
    let work = tmp.path().join("work");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&work).unwrap();
    let sb = Sandbox { _tmp: tmp, home, work, remote: None, bin: None };
    sb.git(&["init", "-q", "-b", "main"]);
    sb
  }

  /// A directory out of any repository.
  pub fn plain() -> Sandbox {
    let tmp = TempDir::new().expect("tempdir");
    let home = tmp.path().join("home");
    let work = tmp.path().join("work");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&work).unwrap();
    Sandbox { _tmp: tmp, home, work, remote: None, bin: None }
  }

  /// A repository cloned from a bare "origin" living next to it.
  pub fn with_remote() -> Sandbox {
    let tmp = TempDir::new().expect("tempdir");
    let home = tmp.path().join("home");
    let work = tmp.path().join("work");
    let remote = tmp.path().join("origin.git");
    fs::create_dir_all(&home).unwrap();
    let sb = Sandbox { _tmp: tmp, home, work: work.clone(), remote: Some(remote.clone()), bin: None };
    sb.git_in(&sb.home, &["init", "-q", "--bare", "-b", "main", remote.to_str().unwrap()]);
    sb.git_in(&sb.home, &["clone", "-q", remote.to_str().unwrap(), work.to_str().unwrap()]);
    sb
  }

  /// Like `with_remote`, but origin is reached over ssh with an scp-like URL, as in a GitHub Actions checkout made
  /// with an ssh key. A fake `ssh` runs the remote command locally.
  pub fn with_ssh_remote() -> Sandbox {
    use std::os::unix::fs::PermissionsExt;

    let mut sb = Sandbox::with_remote();
    let bin = sb.home.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let ssh = bin.join("ssh");
    fs::write(&ssh, FAKE_SSH.replace("{root}", "/")).unwrap();
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o755)).unwrap();
    sb.bin = Some(bin);
    let url = format!("git@github.com:{}", sb.remote.as_ref().unwrap().display());
    sb.git(&["remote", "set-url", "origin", &url]);
    sb
  }

  /// Like `with_ssh_remote`, but origin looks like a GitHub repository: `git@github.com:acme/ci.git`.
  pub fn with_github_remote() -> Sandbox {
    let sb = Sandbox::with_ssh_remote();
    let root = sb.home.join("github");
    let remote = root.join("acme/ci.git");
    fs::create_dir_all(remote.parent().unwrap()).unwrap();
    fs::rename(sb.remote.as_ref().unwrap(), &remote).unwrap();
    let ssh = sb.bin.as_ref().unwrap().join("ssh");
    fs::write(&ssh, FAKE_SSH.replace("{root}", root.to_str().unwrap())).unwrap();
    sb.git(&["remote", "set-url", "origin", "git@github.com:acme/ci.git"]);
    Sandbox { remote: Some(remote), ..sb }
  }

  fn base_cmd(&self, program: &str, dir: &Path) -> Command {
    let mut cmd = Command::new(program);
    cmd
      .current_dir(dir)
      .env_clear()
      .env("PATH", self.path())
      .env("HOME", &self.home)
      .env("GIT_CONFIG_NOSYSTEM", "1")
      .env("GIT_CONFIG_GLOBAL", self.home.join(".gitconfig"))
      .env("GIT_AUTHOR_NAME", "Fixture")
      .env("GIT_AUTHOR_EMAIL", "fixture@example.com")
      .env("GIT_COMMITTER_NAME", "Fixture")
      .env("GIT_COMMITTER_EMAIL", "fixture@example.com")
      .env("GIT_AUTHOR_DATE", FIXED_DATE)
      .env("GIT_COMMITTER_DATE", FIXED_DATE);
    // Under `cargo llvm-cov`, the versio binary writes its coverage where this says, not into the sandbox.
    if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
      cmd.env("LLVM_PROFILE_FILE", profile);
    }
    cmd
  }

  fn path(&self) -> std::ffi::OsString {
    let system = std::env::var_os("PATH").unwrap_or_default();
    let dirs = self.bin.iter().cloned().chain(std::env::split_paths(&system));
    std::env::join_paths(dirs).unwrap()
  }

  fn git_in(&self, dir: &Path, args: &[&str]) -> String {
    let out = self.base_cmd("git", dir).args(args).output().expect("git");
    assert!(out.status.success(), "git {:?} failed: {}", args, String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
  }

  pub fn git(&self, args: &[&str]) -> String { self.git_in(&self.work, args) }

  pub fn remote_git(&self, args: &[&str]) -> String { self.git_in(self.remote.as_ref().expect("no remote"), args) }

  /// Commits `files` with `message` in another clone of origin, and pushes it: the remote moves on without this clone.
  pub fn push_from_elsewhere(&self, message: &str, files: &[(&str, &str)]) {
    let remote = self.remote.as_ref().expect("no remote");
    let other = self.work.with_file_name("other");
    if !other.exists() {
      self.git_in(&self.home, &["clone", "-q", remote.to_str().unwrap(), other.to_str().unwrap()]);
    }
    self.git_in(&other, &["pull", "-q", "--ff-only"]);
    for (path, content) in files {
      fs::write(other.join(path), content).unwrap();
    }
    self.git_in(&other, &["commit", "-qam", message]);
    self.git_in(&other, &["push", "-q", "origin", "main"]);
  }

  /// Commits `count` times on the current branch, at once through `git fast-import`: each commit `n` writes
  /// `n\n` to the file `file(n)`, with the message `message(n)`.
  pub fn commit_many(&self, count: usize, file: impl Fn(usize) -> String, message: impl Fn(usize) -> String) {
    use std::io::Write as _;

    let head = self.git(&["rev-parse", "HEAD"]);
    let mut stream = String::new();
    for n in 0 .. count {
      let (message, content) = (message(n), format!("{}\n", n));
      stream += "commit refs/heads/main\ncommitter Fixture <fixture@example.com> 1767225600 +0000\n";
      stream += &format!("data {}\n{}\n", message.len(), message);
      if n == 0 {
        stream += &format!("from {}", head);
      }
      stream += &format!("M 100644 inline {}\ndata {}\n{}\n", file(n), content.len(), content);
    }
    let mut child =
      self.base_cmd("git", &self.work).args(["fast-import", "--quiet"]).stdin(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(stream.as_bytes()).unwrap();
    assert!(child.wait().unwrap().success(), "git fast-import failed");
    self.git(&["reset", "-q", "--hard"]);
  }

  pub fn write(&self, path: &str, content: &str) {
    let full = self.work.join(path);
    fs::create_dir_all(full.parent().unwrap()).unwrap();
    fs::write(full, content).unwrap();
  }

  pub fn read(&self, path: &str) -> String { fs::read_to_string(self.work.join(path)).unwrap() }

  /// Writes the given files and commits them all with `message`.
  pub fn commit(&self, message: &str, files: &[(&str, &str)]) {
    for (path, content) in files {
      self.write(path, content);
    }
    self.git(&["add", "-A"]);
    self.git(&["commit", "-q", "-m", message]);
  }

  pub fn run(&self, args: &[&str]) -> Output { self.run_with(args, &[]) }

  pub fn run_with(&self, args: &[&str], env: &[(&str, &str)]) -> Output { self.run_in(".", args, env) }

  /// Runs versio from `dir`, relative to the working tree.
  pub fn run_in(&self, dir: &str, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut cmd = self.base_cmd(env!("CARGO_BIN_EXE_versio"), &self.work.join(dir));
    cmd.env("RUST_LOG", "off").envs(env.iter().copied()).args(args).output().expect("versio")
  }

  /// Runs versio with its standard output closed before it writes, as `versio plan | head` leaves it once `head` has
  /// its lines.
  pub fn run_closed_stdout(&self, args: &[&str]) -> Output {
    let mut cmd = self.base_cmd(env!("CARGO_BIN_EXE_versio"), &self.work);
    cmd.env("RUST_LOG", "off").args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("versio");
    drop(child.stdout.take());
    child.wait_with_output().expect("versio")
  }

  /// Runs versio, asserts success and returns its stdout.
  pub fn versio(&self, args: &[&str]) -> String { self.versio_with(args, &[]) }

  /// Like `versio`, with extra environment variables.
  pub fn versio_with(&self, args: &[&str], env: &[(&str, &str)]) -> String {
    let out = self.run_with(args, env);
    assert!(
      out.status.success(),
      "versio {:?} failed\nstdout: {}\nstderr: {}",
      args,
      String::from_utf8_lossy(&out.stdout),
      String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
  }

  /// Tags of a repository, each with the subject of the commit it points at: stable across runs, unlike hashes.
  fn tags_in(&self, dir: &Path) -> String {
    self.git_in(
      dir,
      &["for-each-ref", "--sort=refname", "--format=%(refname:short) -> %(*subject)%(subject)", "refs/tags"]
    )
  }

  pub fn tags(&self) -> String { self.tags_in(&self.work) }

  pub fn remote_tags(&self) -> String { self.tags_in(self.remote.as_ref().expect("no remote")) }

  /// Makes the remote refuse any update of `refname`, as when a concurrent release moved it; `None` lifts the refusal.
  pub fn refuse_on_remote(&self, refname: Option<&str>) {
    let hook = self.remote.as_ref().expect("no remote").join("hooks/update");
    match refname {
      None => fs::remove_file(&hook).unwrap(),
      Some(refname) => {
        fs::write(&hook, format!("#!/bin/sh\n[ \"$1\" = {} ] && exit 1\nexit 0\n", refname)).unwrap();
        #[cfg(unix)]
        {
          use std::os::unix::fs::PermissionsExt;
          fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        }
      }
    }
  }

  pub fn log(&self) -> String { self.git(&["log", "--format=%s%n%b", "--name-status"]) }
}
