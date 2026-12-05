//! Walking the history: the commits between two revisions, what each one changed, and those of a pull request.

use super::types::{epoch, extract_kind, git_time};
use super::{CommitInfoBuf, FromTag, FromTagBuf, FullPr, GitVcsLevel, ObjectId, Repo};
use crate::errors::{Context as _, Result};
use gix::bstr::ByteSlice as _;
use jiff::Timestamp;
use std::rc::Rc;
use tracing::{trace, warn};

impl Repo {
  /// Return all commits as in `git rev-list from..to_oid`, along with the earliest time in that range.
  ///
  /// `from` may be any legal target of `rev-parse`.
  fn commits_between_buf(&self, from: FromTag, to_oid: ObjectId) -> Result<Option<(Vec<CommitInfoBuf>, Timestamp)>> {
    let mut earliest: Option<Timestamp> = None;
    let mut datas = Vec::new();
    for commit in self.commits_between(from, to_oid, false)? {
      let commit = commit?;
      earliest = Some(earliest.map_or(commit.time(), |e| e.min(commit.time())));
      datas.push(commit.buffer()?);
    }
    Ok(earliest.map(|e| (datas, e)))
  }

  /// Return all commits as in `git rev-list from..to_oid` (or `from^..to_oid` if `incl_from`), children first.
  ///
  /// `from` may be any legal target of `rev-parse`.
  pub fn commits_between(
    &self, from: FromTag, to_oid: ObjectId, incl_from: bool
  ) -> Result<impl Iterator<Item = Result<CommitInfo<'_>>> + '_ + use<'_>> {
    Ok(self.commit_ids_between(from, to_oid, incl_from)?.map(move |id| CommitInfo::new(self, id?)))
  }

  /// The ids of the commits of `commits_between`, without reading the commits. A walk that went to its end is kept:
  /// the next walk of the same commits reads it again rather than the history.
  fn commit_ids_between(
    &self, from: FromTag, to_oid: ObjectId, incl_from: bool
  ) -> Result<impl Iterator<Item = Result<ObjectId>> + '_ + use<'_>> {
    let repo = self.repo()?;
    let hidden = self.hidden_from(&from, incl_from)?;
    let key = (to_oid, hidden);
    if let Some(walked) = self.walks.borrow().get(&key) {
      return Ok(Walk::Walked(walked.clone(), 0));
    }
    let sorting = gix::revision::walk::Sorting::TopoOrder;
    let walk = repo.rev_walk([to_oid]).sorting(sorting).with_hidden(key.1.iter().copied()).all()?;
    Ok(Walk::Walking { repo: self, walk, ids: Vec::new(), key: Some(key) })
  }

  /// The files that the commit `id` changed compared to its parent: none for root and merge commits. Computed once.
  pub fn files_of(&self, id: ObjectId) -> Result<Rc<[String]>> { Ok(self.changes_of(id)?.1) }

  /// The parent of the commit `id` if it has only one, and the files it changed compared to it (none for root and
  /// merge commits). Computed once.
  pub fn changes_of(&self, id: ObjectId) -> Result<CommitChanges> {
    if let Some(changes) = self.changed.borrow().get(&id) {
      return Ok(changes.clone());
    }
    let repo = self.repo()?;
    let commit = repo.find_commit(id)?;
    let parents: Vec<_> = commit.parent_ids().map(|p| p.detach()).collect();
    let (parent, changes) = match parents.as_slice() {
      [parent] => {
        let old = repo.find_commit(*parent)?.tree()?;
        let new = commit.tree()?;
        let options = gix::diff::Options::default().with_rewrites(None);
        (Some(*parent), repo.diff_tree_to_tree(&old, &new, options)?)
      }
      _ => (None, Vec::new())
    };
    let mut files: Vec<String> =
      changes.iter().filter(|c| !c.entry_mode().is_tree()).map(|c| c.location().to_str_lossy().into_owned()).collect();
    files.dedup();
    let changes = (parent, files.into());
    self.changed.borrow_mut().insert(id, changes.clone());
    Ok(changes)
  }

  /// The ids of the commits as in `git rev-list from..HEAD`, without reading the commits.
  pub fn commit_ids_to_head(
    &self, from: FromTag, incl_from: bool
  ) -> Result<impl Iterator<Item = Result<ObjectId>> + '_ + use<'_>> {
    let ids = match self.vcs {
      GitVcsLevel::None => None,
      _ => Some(self.commit_ids_between(from, self.get_oid_head()?, incl_from)?)
    };
    Ok(ids.into_iter().flatten())
  }

  /// The commits to hide from a walk starting at `from`: `from` itself, or its parents if it's included.
  fn hidden_from(&self, from: &FromTag, incl_from: bool) -> Result<Vec<ObjectId>> {
    match self.commit_id(from.tag()) {
      Ok(oid) if incl_from => Ok(self.repo()?.find_commit(oid)?.parent_ids().map(|p| p.detach()).collect()),
      Ok(oid) => Ok(vec![oid]),
      Err(_) if from.else_none() => Ok(Vec::new()),
      Err(e) => Err(e).with_context(|| format!("Can't find commits start {}", from.tag()))
    }
  }
}

/// A walk of the history, from where it starts to the commits it hides: going on, recording the commits it meets so
/// that it is kept once it ends, or read again.
enum Walk<'r> {
  Walking { repo: &'r Repo, walk: gix::revision::Walk<'r>, ids: Vec<ObjectId>, key: Option<WalkKey> },
  Walked(Rc<[ObjectId]>, usize)
}

/// The single parent of a commit, if it has one, and the files the commit changed.
pub(super) type CommitChanges = (Option<ObjectId>, Rc<[String]>);

/// Where a walk starts, and the commits it hides.
pub(super) type WalkKey = (ObjectId, Vec<ObjectId>);

impl Iterator for Walk<'_> {
  type Item = Result<ObjectId>;

  fn next(&mut self) -> Option<Result<ObjectId>> {
    match self {
      Walk::Walking { repo, walk, ids, key } => match walk.next() {
        Some(Ok(info)) => {
          ids.push(info.id);
          Some(Ok(info.id))
        }
        Some(Err(e)) => {
          // A walk that failed isn't kept.
          key.take();
          Some(Err(e.into()))
        }
        None => {
          if let Some(key) = key.take() {
            repo.walks.borrow_mut().insert(key, std::mem::take(ids).into());
          }
          None
        }
      },
      Walk::Walked(ids, next) => {
        let id = ids.get(*next)?;
        *next += 1;
        Some(Ok(*id))
      }
    }
  }
}

/// A commit found while walking the history; its changed files are only computed on demand.
pub struct CommitInfo<'a> {
  repo: &'a Repo,
  id: ObjectId,
  summary: String,
  message: String,
  time: Timestamp
}

impl<'a> CommitInfo<'a> {
  fn new(repo: &'a Repo, id: ObjectId) -> Result<CommitInfo<'a>> {
    let commit = repo.repo()?.find_commit(id)?;
    let message_ref = commit.message()?;
    let summary = message_ref.summary().to_str_lossy().into_owned();
    let message = commit.message_raw()?.to_str_lossy().into_owned();
    let time = git_time(commit.time()?)?;
    Ok(CommitInfo { repo, id, summary, message, time })
  }

  pub fn id(&self) -> String { self.id.to_string() }
  fn message(&self) -> &str { &self.message }
  pub fn kind(&self) -> String { extract_kind(self.message()) }
  fn time(&self) -> Timestamp { self.time }

  /// The files this commit changed compared to its parent: none for root and merge commits.
  pub fn files(&self) -> Result<Rc<[String]>> { self.repo.files_of(self.id) }

  fn buffer(self) -> Result<CommitInfoBuf> {
    let files = self.files()?;
    Ok(CommitInfoBuf::new(self.id(), self.kind(), self.summary, self.message, files, self.time))
  }
}

impl FullPr {
  /// Gather the commits of a pull request from `base` to its head ref; if the ref can't be found, fall back to a
  /// best guess with no commits.
  pub fn lookup(
    repo: &Repo, base: FromTagBuf, headref: String, number: u32, title: String, discovery_order: usize
  ) -> Result<FullPr> {
    let head = match repo.get_oid(&headref) {
      Ok(head) => head,
      Err(e) => {
        warn!("Couldn't fetch {}: using best-guess instead: {:#}", headref, e);
        return Ok(FullPr::new(number, title, headref, None, base, None, epoch(), Vec::new(), discovery_order));
      }
    };

    // The span of the pull request starts from a commit, even when `base` names a tag.
    let base_commit = repo.commit_id(base.tag()).ok();
    let base_time = repo.slice(base.clone()).date()?;
    let (commits, base_time) = match repo.commits_between_buf(base.as_from_tag(), head)? {
      Some((commits, earliest)) => (commits, base_time.map_or(earliest, |b| b.min(earliest))),
      None => (Vec::new(), base_time.unwrap_or_else(epoch))
    };
    trace!("lookup from {} to {}: {:?}", base, head, commits.iter().map(|c| c.id()).collect::<Vec<_>>());
    Ok(FullPr::new(number, title, headref, Some(head), base, base_commit, base_time, commits, discovery_order))
  }
}
