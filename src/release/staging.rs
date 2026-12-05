//! Staging the changes of a release: files to write, setter commands to run and tags to move.

use super::commit::CommitState;
use super::paused;
use crate::config::{HookSet, ProjectId};
use crate::errors::{Context as _, Result};
use crate::git::Repo;
use crate::mark::{NamedData, Picker};
use crate::shell::bash;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::mem::take;
use std::path::{Path, PathBuf};
use tracing::{trace, warn};

/// What a release changes, staged until it commits.
pub struct StateWrite {
  pub(super) writes: Vec<FileWrite>,
  pub(super) proj_writes: BTreeSet<ProjectId>,
  pub(super) commands: Vec<SetCommand>,
  pub(super) proj_commands: BTreeSet<ProjectId>,
  pub(super) tag_head: Vec<String>,
  pub(super) tag_commit: HashMap<String, String>,
  pub(super) tag_head_or_last: Vec<(String, ProjectId)>,
  pub(super) new_tags: BTreeMap<ProjectId, String>
}

impl Default for StateWrite {
  fn default() -> StateWrite { StateWrite::new() }
}

impl StateWrite {
  pub fn new() -> StateWrite {
    StateWrite {
      writes: Vec::new(),
      proj_writes: BTreeSet::new(),
      commands: Vec::new(),
      proj_commands: BTreeSet::new(),
      tag_head: Vec::new(),
      tag_commit: HashMap::new(),
      tag_head_or_last: Vec::new(),
      new_tags: BTreeMap::new()
    }
  }

  pub fn write_file<C: ToString>(
    &mut self, file: PathBuf, content: C, proj_id: &ProjectId, changelog: bool
  ) -> Result<()> {
    self.writes.push(FileWrite::Write { path: file, val: content.to_string(), changelog });
    self.proj_writes.insert(proj_id.clone());
    Ok(())
  }

  pub fn update_mark<C: ToString>(&mut self, pick: PickPath, content: C, proj_id: &ProjectId) -> Result<()> {
    self.writes.push(FileWrite::Update { pick, val: content.to_string() });
    self.proj_writes.insert(proj_id.clone());
    Ok(())
  }

  pub fn send_cmd(&mut self, cmd: String, val: String, root: Option<String>, proj_id: &ProjectId) -> Result<()> {
    self.commands.push(SetCommand::new(cmd, val, root));
    self.proj_commands.insert(proj_id.clone());
    Ok(())
  }

  pub fn tag_head_or_last<T: ToString>(&mut self, vers: &str, tag: T, proj: &ProjectId) -> Result<()> {
    let tag = tag.to_string();
    trace!("head_or_last on {} tagged with {}.", proj, tag);
    self.tag_head_or_last.push((tag, proj.clone()));
    self.record_version(vers, proj)
  }

  /// Records the version of a project in the annotation of the previous release tag.
  pub fn record_version(&mut self, vers: &str, proj: &ProjectId) -> Result<()> {
    self.new_tags.insert(proj.clone(), vers.to_string());
    Ok(())
  }

  pub fn write_changelogs(&mut self) -> Result<()> {
    // TODO(later): we're probably not going to do anything else after this, but should we remove the changelogs
    // from `self.writes`, just in case?
    for write in self.writes.iter().filter(|w| w.is_changelog()) {
      write.write()?;
    }
    Ok(())
  }

  /// Writes, then commits and publishes unless `data.pause`; returns whether a commit was made.
  pub fn commit(&mut self, repo: &Repo, data: CommitArgs) -> Result<bool> {
    for write in &self.writes {
      write.write()?;
    }
    // Setter commands change files too, even if versio doesn't know which ones.
    let did_write = !self.writes.is_empty() || !self.commands.is_empty();
    let written = self.writes.iter().map(|w| w.path().to_path_buf()).collect();
    self.writes.clear();

    for cmd in &self.commands {
      cmd.exec()?;
    }
    self.commands.clear();

    for proj_id in &self.proj_writes {
      if let Some((root, hooks)) = data.hooks.get(proj_id) {
        hooks.execute_post_write(root)?;
      }
    }

    let me = take(self);
    let prev_tag = data.prev_tag.to_string();
    let last_commits = data.last_commits.clone();
    let old_tags = data.old_tags.clone();
    let mut commit_state = CommitState::new(
      me,
      did_write,
      written,
      prev_tag,
      last_commits,
      old_tags,
      data.advance_prev,
      repo.commit_config().clone()
    );

    if data.pause {
      paused::write(commit_state)?;
      Ok(false)
    } else {
      commit_state.resume(repo)
    }
  }
}

pub struct CommitArgs<'a> {
  prev_tag: &'a str,
  last_commits: &'a BTreeMap<ProjectId, String>,
  old_tags: &'a BTreeMap<ProjectId, String>,
  advance_prev: bool,
  hooks: &'a BTreeMap<ProjectId, (Option<&'a String>, &'a HookSet)>,
  pause: bool
}

impl<'a> CommitArgs<'a> {
  pub fn new(
    prev_tag: &'a str, last_commits: &'a BTreeMap<ProjectId, String>, old_tags: &'a BTreeMap<ProjectId, String>,
    advance_prev: bool, hooks: &'a BTreeMap<ProjectId, (Option<&'a String>, &'a HookSet)>, pause: bool
  ) -> CommitArgs<'a> {
    CommitArgs { prev_tag, last_commits, old_tags, advance_prev, hooks, pause }
  }
}

pub(super) enum FileWrite {
  Write { path: PathBuf, val: String, changelog: bool },
  Update { pick: PickPath, val: String }
}

impl FileWrite {
  fn path(&self) -> &Path {
    match self {
      FileWrite::Write { path, .. } => path,
      FileWrite::Update { pick, .. } => &pick.file
    }
  }

  pub fn is_changelog(&self) -> bool {
    match self {
      FileWrite::Write { changelog, .. } => *changelog,
      FileWrite::Update { .. } => false
    }
  }

  pub fn write(&self) -> Result<()> {
    match self {
      FileWrite::Write { path, val, .. } => {
        Ok(std::fs::write(path, val).with_context(|| format!("Can't write to {}", path.to_string_lossy()))?)
      }
      FileWrite::Update { pick, val } => pick.write_value(val)
    }
  }
}

pub(super) struct SetCommand {
  root: Option<String>,
  cmd: String,
  val: String
}

impl SetCommand {
  pub fn new(cmd: String, val: String, root: Option<String>) -> SetCommand { SetCommand { cmd, val, root } }

  pub fn exec(&self) -> Result<()> {
    // The value goes in as `$1`, so the shell never parses it.
    let full_command = format!("{} \"$1\"", self.cmd);
    let status = bash(&full_command, self.root.as_deref(), &["versio-set", &self.val]).status()?;
    if !status.success() {
      bail!("Unable to run setter {}.", self.cmd);
    } else {
      Ok(())
    }
  }
}

pub struct PickPath {
  file: PathBuf,
  picker: Picker,
  /// A missing file or value is skipped with a warning.
  optional: bool
}

impl PickPath {
  pub fn new(file: PathBuf, picker: Picker, optional: bool) -> PickPath { PickPath { file, picker, optional } }

  pub fn write_value(&self, val: &str) -> Result<()> {
    let mark = std::fs::read_to_string(&self.file)
      .with_context(|| format!("Can't read file {}.", self.file.to_string_lossy()))
      .and_then(|data| self.picker.scan(NamedData::new(self.file.clone(), data)));
    match mark {
      Ok(mut mark) => mark.write_new_value(val),
      Err(e) if self.optional => {
        warn!("Skipping optional {}: {:#}", self.file.to_string_lossy(), e);
        Ok(())
      }
      Err(e) => Err(e)
    }
  }
}
