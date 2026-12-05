//! Staging the changes of a release: files to write, setter commands to run and tags to move.

use super::commit::{CommitState, undo_on_error};
use super::paused;
use crate::config::{HookSet, ProjectId};
use crate::errors::{Context as _, Result};
use crate::git::{Repo, Written};
use crate::mark::{NamedData, Picker};
use crate::shell::bash;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use tracing::{trace, warn};

/// What a release changes, staged until it commits.
#[derive(Default)]
pub struct StateWrite {
  writes: Vec<FileWrite>,
  proj_writes: BTreeSet<ProjectId>,
  commands: Vec<SetCommand>,
  proj_commands: BTreeSet<ProjectId>,
  tag_head_or_last: Vec<(String, ProjectId)>,
  new_tags: BTreeMap<ProjectId, String>
}

impl StateWrite {
  pub fn write_file<C: ToString>(&mut self, file: PathBuf, content: C, proj_id: &ProjectId, changelog: bool) {
    self.writes.push(FileWrite::Write { path: file, val: content.to_string(), changelog });
    self.proj_writes.insert(proj_id.clone());
  }

  pub fn update_mark<C: ToString>(&mut self, pick: PickPath, content: C, proj_id: &ProjectId) {
    self.writes.push(FileWrite::Update { pick, val: content.to_string() });
    self.proj_writes.insert(proj_id.clone());
  }

  pub fn send_cmd(&mut self, cmd: String, val: String, root: Option<String>, proj_id: &ProjectId) {
    self.commands.push(SetCommand::new(cmd, val, root));
    self.proj_commands.insert(proj_id.clone());
  }

  pub fn tag_head_or_last<T: ToString>(&mut self, vers: &str, tag: T, proj: &ProjectId) {
    let tag = tag.to_string();
    trace!("head_or_last on {} tagged with {}.", proj, tag);
    self.tag_head_or_last.push((tag, proj.clone()));
    self.record_version(vers, proj)
  }

  /// Records the version of a project in the annotation of the previous release tag.
  pub fn record_version(&mut self, vers: &str, proj: &ProjectId) {
    self.new_tags.insert(proj.clone(), vers.to_string());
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
  ///
  /// A release that fails, from its first write on, leaves the repository as it found it, to run again from scratch.
  pub fn commit(self, repo: &Repo, data: CommitArgs) -> Result<bool> {
    let StateWrite { writes, proj_writes, commands, proj_commands, tag_head_or_last, new_tags } = self;
    let applied = (|| {
      for write in &writes {
        write.write()?;
      }
      for cmd in &commands {
        cmd.exec()?;
      }
      for proj_id in &proj_writes {
        if let Some((root, hooks)) = data.hooks.get(proj_id) {
          hooks.execute_post_write(*root)?;
        }
      }
      Ok(())
    })();
    undo_on_error(repo, Written::Discard, applied)?;

    // Setter commands change files too, even if versio doesn't know which ones.
    let did_write = !writes.is_empty() || !commands.is_empty();
    let written = writes.iter().map(|w| w.path().to_path_buf()).collect();

    let commit_state = CommitState {
      proj_writes,
      proj_commands,
      tag_head_or_last,
      new_tags,
      did_write,
      written,
      prev_tag: data.prev_tag.to_string(),
      last_commits: data.last_commits.clone(),
      old_tags: data.old_tags.clone(),
      advance_prev: data.advance_prev,
      commit_config: repo.commit_config().clone()
    };

    if data.pause {
      undo_on_error(repo, Written::Discard, paused::write(commit_state))?;
      Ok(false)
    } else {
      commit_state.resume(repo, Written::Discard)
    }
  }
}

pub struct CommitArgs<'a> {
  prev_tag: &'a str,
  last_commits: &'a BTreeMap<ProjectId, String>,
  old_tags: &'a BTreeMap<ProjectId, String>,
  advance_prev: bool,
  hooks: &'a BTreeMap<ProjectId, (Option<&'a str>, &'a HookSet)>,
  pause: bool
}

impl<'a> CommitArgs<'a> {
  pub fn new(
    prev_tag: &'a str, last_commits: &'a BTreeMap<ProjectId, String>, old_tags: &'a BTreeMap<ProjectId, String>,
    advance_prev: bool, hooks: &'a BTreeMap<ProjectId, (Option<&'a str>, &'a HookSet)>, pause: bool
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
  optional: bool,
  /// The value is written through a format: what it replaces is whatever the format wrote, not a bare version.
  formatted: bool
}

impl PickPath {
  pub fn new(file: PathBuf, picker: Picker, optional: bool, formatted: bool) -> PickPath {
    PickPath { file, picker, optional, formatted }
  }

  pub fn write_value(&self, val: &str) -> Result<()> {
    let mark = std::fs::read_to_string(&self.file)
      .with_context(|| format!("Can't read file {}.", self.file.to_string_lossy()))
      .and_then(|data| {
        let data = NamedData::new(self.file.clone(), data);
        // Either way, the value is only replaced where it is written as it reads (see `MarkedData::set_value`).
        if self.formatted { self.picker.scanner().scan(data) } else { self.picker.scan(data) }
      });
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
