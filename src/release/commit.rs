//! Committing, tagging and publishing a staged release.

use super::staging::StateWrite;
use crate::config::ProjectId;
use crate::errors::Result;
use crate::git::{CommitConfig, Repo};
use crate::snapshot::tags::PrevTagMessage;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tracing::{trace, warn};

fn fill_from_old(old: &BTreeMap<ProjectId, String>, new_tags: &mut BTreeMap<ProjectId, String>) {
  for (proj_id, tag) in old {
    if !new_tags.contains_key(proj_id) {
      new_tags.insert(proj_id.clone(), tag.clone());
    }
  }
}

/// A command to commit, tag, and push everything
pub struct CommitState {
  pub(super) write: StateWrite,
  pub(super) did_write: bool,
  /// Files versio wrote, which must be committed even if they're new (like a first changelog).
  pub(super) written: Vec<PathBuf>,
  pub(super) prev_tag: String,
  pub(super) last_commits: BTreeMap<ProjectId, String>,
  pub(super) old_tags: BTreeMap<ProjectId, String>,
  pub(super) advance_prev: bool,
  pub(super) commit_config: CommitConfig
}

impl CommitState {
  #[allow(clippy::too_many_arguments)]
  pub fn new(
    write: StateWrite, did_write: bool, written: Vec<PathBuf>, prev_tag: String,
    last_commits: BTreeMap<ProjectId, String>, old_tags: BTreeMap<ProjectId, String>, advance_prev: bool,
    commit_config: CommitConfig
  ) -> CommitState {
    CommitState { write, did_write, written, prev_tag, last_commits, old_tags, advance_prev, commit_config }
  }

  pub fn commit_config(&self) -> &CommitConfig { &self.commit_config }

  /// Commits, tags and publishes; returns whether a commit was made.
  pub fn resume(&mut self, repo: &Repo) -> Result<bool> {
    let committed = if self.did_write {
      trace!("Wrote files, so committing.");
      let written: Vec<&Path> = self.written.iter().map(|p| p.as_path()).collect();
      repo.commit(&written)?
    } else {
      trace!("No files written, so not committing.");
      false
    };

    for tag in &self.write.tag_head {
      repo.update_tag_head(tag)?;
    }
    self.write.tag_head.clear();

    for (tag, proj_id) in &self.write.tag_head_or_last {
      if self.write.proj_writes.contains(proj_id) || self.write.proj_commands.contains(proj_id) {
        repo.update_tag_head(tag)?;
      } else if let Some(oid) = self.last_commits.get(proj_id) {
        repo.update_tag(tag, oid)?;
      } else {
        warn!("Latest commit for project {} unknown: tagging head.", proj_id);
        repo.update_tag_head(tag)?;
      }
    }
    self.write.tag_head_or_last.clear();
    self.write.proj_writes.clear();
    self.write.proj_commands.clear();

    for (tag, oid) in &self.write.tag_commit {
      repo.update_tag(tag, oid)?;
    }
    self.write.tag_commit.clear();

    if self.advance_prev {
      fill_from_old(&self.old_tags, &mut self.write.new_tags);
      let msg = serde_json::to_string(&PrevTagMessage::new(std::mem::take(&mut self.write.new_tags)))?;
      repo.update_tag_head_anno(&self.prev_tag, &msg)?;
    }

    repo.publish()?;

    Ok(committed)
  }
}

#[cfg(test)]
mod test {
  use super::CommitState;
  use crate::config::ProjectId;
  use crate::git::{CommitConfig, Repo};
  use crate::release::staging::StateWrite;
  use crate::vcs::{VcsLevel, VcsState};

  /// Resuming does all that the state holds: nothing of it is left behind.
  #[test]
  fn resume_empties_the_state() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(dir.path().join(".versio.yaml"), "projects: []\n").unwrap();
    let repo = Repo::open(dir.path(), VcsState::new(VcsLevel::None, false), CommitConfig::default()).unwrap();

    let id = ProjectId::from_id(1);
    let mut write = StateWrite::new();
    write.send_cmd("true".into(), "1.0.1".into(), None, &id).unwrap();
    write.tag_head_or_last("1.0.1", "v1.0.1", &id).unwrap();
    // As `StateWrite::commit` does, once it ran them.
    write.commands.clear();
    let mut state = CommitState::new(
      write,
      true,
      Vec::new(),
      "versio-prev".into(),
      Default::default(),
      Default::default(),
      true,
      CommitConfig::default()
    );

    state.resume(&repo).unwrap();
    let write = &state.write;
    assert!(write.proj_writes.is_empty(), "proj_writes");
    assert!(write.proj_commands.is_empty(), "proj_commands");
    assert!(write.tag_head_or_last.is_empty(), "tag_head_or_last");
    assert!(write.new_tags.is_empty(), "new_tags");
  }
}
