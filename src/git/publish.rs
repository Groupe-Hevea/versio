//! Publishing a release: the commit and tags it makes locally, then pushed in one go, or undone.

use super::cli::{Git, Identity};
use super::fetch::env_credentials;
use super::tags::tag_refname;
use super::{GitVcsLevel, ObjectId, Repo, peel_to_commit_id};
use crate::errors::Result;
use gix::remote::Direction;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use tracing::info;

/// What `Repo::undo` does with the files that a release wrote.
#[derive(Clone, Copy)]
pub enum Written {
  /// They stay in the working tree, as a paused release left them.
  Keep,
  /// They go: the working tree is back to before the release, without the files the release made (but those that git
  /// ignores).
  Discard
}

#[derive(Default, Clone)]
pub(super) struct Pending {
  /// Whether to push the branch: the release committed on it, or it was ahead of the remote.
  pub(super) branch: bool,
  /// Where HEAD was before the release commit, if it made one.
  head: Option<ObjectId>,
  /// Tags we created or moved, with where they pointed before (if they existed).
  tags: Vec<(String, Option<ObjectId>)>
}

impl Pending {
  /// Each tag once, with where it pointed before the release: a tag may be set several times in one release.
  fn tags_before(&self) -> Vec<(String, Option<ObjectId>)> {
    let mut seen = HashSet::new();
    self.tags.iter().filter(|(tag, _)| seen.insert(tag)).cloned().collect()
  }
}

impl Repo {
  /// Commit the release: all changes but the `excluded` ones and the files that git ignores (see `Git::commit`).
  ///
  /// Returns whether anything was committed.
  pub fn commit(&self, excluded: &[&Path]) -> Result<bool> {
    let Some((repo, root)) = self.repo_and_root() else { return Ok(false) };
    let head = peel_to_commit_id(repo, "HEAD").ok();
    let committed = Git::new(root).commit(self.commit_config.message(), &self.identity(), excluded)?;
    if committed {
      let mut pending = self.pending.borrow_mut();
      pending.branch = true;
      pending.head = pending.head.or(head);
    }
    Ok(committed)
  }

  /// Undoes what the release did to the local repository, as for one that failed: its tags go back where they were,
  /// and the branch and index to before its commit. The files it wrote stay in the working tree, or go as `written`
  /// says.
  pub fn undo(&self, written: Written) -> Result<()> {
    let Some((_, root)) = self.repo_and_root() else { return Ok(()) };
    let pending = std::mem::take(&mut *self.pending.borrow_mut());
    let git = Git::new(root);
    for (tag, previous) in pending.tags_before() {
      info!("Restoring tag {} to {:?}.", tag, previous);
      git.set_ref(&tag_refname(&tag), previous.map(|p| p.to_string()).as_deref())?;
    }
    self.tags.borrow_mut().take();
    match (written, pending.head) {
      (Written::Keep, Some(head)) => {
        info!("Resetting to {}.", head);
        git.reset(&head.to_string())?;
      }
      (Written::Keep, None) => (),
      // The working tree was clean before the release: whatever changed in it since is the release's.
      (Written::Discard, head) => {
        let head = head.map_or_else(|| "HEAD".to_string(), |head| head.to_string());
        info!("Resetting to {}, discarding the written files.", head);
        git.reset_hard(&head)?;
        git.remove_untracked()?;
      }
    }
    Ok(())
  }

  pub fn update_tag_head_anno(&self, tag: &str, msg: &str) -> Result<()> {
    let Some((repo, root)) = self.repo_and_root() else { return Ok(()) };
    // Where the remote has the tag, before it moves here: a resumed release hasn't read the tags yet.
    self.fetch_tags()?;
    let previous = repo.try_find_reference(tag_refname(tag).as_str())?.map(|r| r.id().detach());
    Git::new(root).tag_annotated(tag, "HEAD", msg, &self.identity())?;
    self.tags.borrow_mut().take();
    self.pending.borrow_mut().tags.push((tag.to_string(), previous));
    Ok(())
  }

  /// Points each tag at the commit of its revision, as lightweight tags (never signed), in one transaction. A tag
  /// listed several times ends where it is listed last.
  pub fn update_tags(&self, tags: &[(&str, &str)]) -> Result<()> {
    let Some((repo, root)) = self.repo_and_root() else { return Ok(()) };
    self.fetch_tags()?;
    let mut updates: Vec<(String, String)> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut pending = Vec::new();
    for (tag, spec) in tags {
      let refname = tag_refname(tag);
      let previous = repo.try_find_reference(refname.as_str())?.map(|r| r.id().detach());
      let target = peel_to_commit_id(repo, spec)?.to_string();
      match at.get(&refname) {
        Some(&index) => updates[index].1 = target,
        None => {
          at.insert(refname.clone(), updates.len());
          updates.push((refname, target));
        }
      }
      pending.push((tag.to_string(), previous));
    }
    if updates.is_empty() {
      return Ok(());
    }
    Git::new(root).update_refs(&updates)?;
    self.tags.borrow_mut().take();
    self.pending.borrow_mut().tags.extend(pending);
    Ok(())
  }

  /// Publish what the release changed: the branch and all tags, in a single atomic push.
  ///
  /// The branch only moves forward. What counts for a tag is where the remote had it when the release fetched the
  /// tags, not where it was here: a tag made here only (by a release at the local level) is pushed even if it doesn't
  /// move. A tag the remote lacks is never forced over one it got since; one it has elsewhere (like the `prev_tag`)
  /// is leased: it only moves if the remote still has it where the release saw it.
  pub fn publish(&self) -> Result<()> {
    let GitVcsLevel::Remote { repo, root, branch_name, remote_name, .. } = &self.vcs else { return Ok(()) };
    // Kept until the push succeeds, for `undo`.
    let pending = self.pending.borrow().clone();

    let mut refspecs = Vec::new();
    let mut leases = Vec::new();
    if pending.branch {
      let branch = branch_name.as_ref().ok_or_else(|| bad!("No branch name for push."))?;
      refspecs.push(format!("refs/heads/{0}:refs/heads/{0}", branch));
    }

    let published = self.published_tags.borrow();
    for (tag, _) in pending.tags_before() {
      let refname = tag_refname(&tag);
      let current = repo.find_reference(refname.as_str())?.id().detach();
      match published.get(&tag) {
        Some(remote) if *remote == current => continue,
        Some(remote) => leases.push((refname.clone(), remote.to_string())),
        None => ()
      }
      refspecs.push(format!("{0}:{0}", refname));
    }

    if refspecs.is_empty() {
      return Ok(());
    }
    // The credentials of the environment go where a fetch takes them: to GitHub, over https.
    let push_url = repo.find_remote(remote_name.as_str())?.url(Direction::Push).cloned();
    let creds = env_credentials().filter(|creds| push_url.as_ref().is_some_and(|url| creds.serve_url(url)));
    info!("Pushing {:?} to {}.", refspecs, remote_name);
    Git::new(root).push_atomic(remote_name, &refspecs, &leases, creds.as_ref())?;
    *self.pending.borrow_mut() = Pending::default();
    Ok(())
  }

  fn identity(&self) -> Identity<'_> {
    Identity { name: self.commit_config.author(), email: self.commit_config.email() }
  }
}
