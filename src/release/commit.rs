//! Committing, tagging and publishing a staged release.

use super::paused::PAUSED_FILE;
use crate::config::ProjectId;
use crate::errors::Result;
use crate::git::{CommitConfig, Repo, Written};
use crate::snapshot::tags::PrevTagMessage;
use std::collections::{BTreeMap, BTreeSet};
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
  /// The projects whose files versio wrote, and those it ran setter commands for: their tags go on HEAD.
  pub(super) proj_writes: BTreeSet<ProjectId>,
  pub(super) proj_commands: BTreeSet<ProjectId>,
  /// Tags to put on HEAD if their project changed, or else on its latest commit.
  pub(super) tag_head_or_last: Vec<(String, ProjectId)>,
  /// The new versions, recorded in the annotation of the previous release tag.
  pub(super) new_tags: BTreeMap<ProjectId, String>,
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
  pub fn commit_config(&self) -> &CommitConfig { &self.commit_config }

  /// Commits, tags and publishes; returns whether a commit was made. If any of it fails, what it did to the local
  /// repository is undone, and the files it wrote go as `written` says (see `Repo::undo`), so that it can be tried
  /// again.
  pub fn resume(self, repo: &Repo, written: Written) -> Result<bool> {
    self.apply(repo).or_else(|e| match repo.undo(written) {
      Ok(()) => Err(e),
      Err(undo) => bail!("{:#}\nUndoing the local changes failed too: {:#}", e, undo)
    })
  }

  fn apply(self, repo: &Repo) -> Result<bool> {
    let committed = if self.did_write {
      trace!("Wrote files, so committing.");
      let written: Vec<&Path> = self.written.iter().map(|p| p.as_path()).collect();
      // The paused file of a resumed release stays until the release succeeds: it's not part of it.
      repo.commit(&written, &[Path::new(PAUSED_FILE)])?
    } else {
      trace!("No files written, so not committing.");
      false
    };

    let mut tags = Vec::new();
    for (tag, proj_id) in &self.tag_head_or_last {
      if self.proj_writes.contains(proj_id) || self.proj_commands.contains(proj_id) {
        tags.push((tag.as_str(), "HEAD"));
      } else if let Some(oid) = self.last_commits.get(proj_id) {
        tags.push((tag.as_str(), oid.as_str()));
      } else {
        warn!("Latest commit for project {} unknown: tagging head.", proj_id);
        tags.push((tag.as_str(), "HEAD"));
      }
    }
    repo.update_tags(&tags)?;

    if self.advance_prev {
      let mut new_tags = self.new_tags;
      fill_from_old(&self.old_tags, &mut new_tags);
      let msg = serde_json::to_string(&PrevTagMessage::new(new_tags))?;
      repo.update_tag_head_anno(&self.prev_tag, &msg)?;
    }

    repo.publish()?;

    Ok(committed)
  }
}
