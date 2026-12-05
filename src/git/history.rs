//! Walking the history: the commits between two revisions, what each one changed, and those of a pull request.

use super::types::{epoch, extract_kind, git_time};
use super::{CommitInfoBuf, FromTag, FromTagBuf, FullPr, GitVcsLevel, ObjectId, Repo};
use crate::errors::{Context as _, Result};
use gix::bstr::ByteSlice as _;
use jiff::Timestamp;
use tracing::{trace, warn};

impl Repo {
  /// Return all commits as in `git rev-list from..to_oid`, along with the earliest time in that range.
  ///
  /// `from` may be any legal target of `rev-parse`.
  pub fn commits_between_buf(
    &self, from: FromTag, to_oid: ObjectId
  ) -> Result<Option<(Vec<CommitInfoBuf>, Timestamp)>> {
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
    let repo = self.repo()?;
    Ok(self.commit_ids_between(from, to_oid, incl_from)?.map(move |id| CommitInfo::new(repo, id?)))
  }

  /// The ids of the commits of `commits_between`, without reading the commits.
  fn commit_ids_between(
    &self, from: FromTag, to_oid: ObjectId, incl_from: bool
  ) -> Result<impl Iterator<Item = Result<ObjectId>> + '_ + use<'_>> {
    let repo = self.repo()?;
    let hidden = self.hidden_from(&from, incl_from)?;
    let walk = repo.rev_walk([to_oid]).sorting(gix::revision::walk::Sorting::TopoOrder).with_hidden(hidden).all()?;
    Ok(walk.map(|info| Ok(info?.id)))
  }

  /// Return all commits as in `git rev-list from..HEAD`.
  pub fn commits_to_head(
    &self, from: FromTag, incl_from: bool
  ) -> Result<impl Iterator<Item = Result<CommitInfo<'_>>> + '_ + use<'_>> {
    let commits = match self.vcs {
      GitVcsLevel::None => None,
      _ => Some(self.commits_between(from, self.get_oid_head()?, incl_from)?)
    };
    Ok(commits.into_iter().flatten())
  }

  /// The ids of the commits of `commits_to_head`, without reading the commits.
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

/// A commit found while walking the history; its changed files are only computed on demand.
pub struct CommitInfo<'a> {
  repo: &'a gix::Repository,
  id: ObjectId,
  summary: String,
  message: String,
  time: Timestamp
}

impl<'a> CommitInfo<'a> {
  fn new(repo: &'a gix::Repository, id: impl Into<ObjectId>) -> Result<CommitInfo<'a>> {
    let id = id.into();
    let commit = repo.find_commit(id)?;
    let message_ref = commit.message()?;
    let summary = message_ref.summary().to_str_lossy().into_owned();
    let message = commit.message_raw()?.to_str_lossy().into_owned();
    let time = git_time(commit.time()?)?;
    Ok(CommitInfo { repo, id, summary, message, time })
  }

  pub fn id(&self) -> String { self.id.to_string() }
  pub fn message(&self) -> &str { &self.message }
  pub fn kind(&self) -> String { extract_kind(self.message()) }
  pub fn time(&self) -> Timestamp { self.time }

  /// The files this commit changed compared to its parent: none for root and merge commits.
  pub fn files(&self) -> Result<impl Iterator<Item = String> + 'a + use<'a>> {
    let commit = self.repo.find_commit(self.id)?;
    let parents: Vec<_> = commit.parent_ids().collect();
    let changes = match parents.as_slice() {
      [parent] => {
        let old = self.repo.find_commit(*parent)?.tree()?;
        let new = commit.tree()?;
        let options = gix::diff::Options::default().with_rewrites(None);
        self.repo.diff_tree_to_tree(&old, &new, options)?
      }
      _ => Vec::new()
    };
    let mut files: Vec<String> =
      changes.iter().filter(|c| !c.entry_mode().is_tree()).map(|c| c.location().to_str_lossy().into_owned()).collect();
    files.dedup();
    Ok(files.into_iter())
  }

  pub fn buffer(self) -> Result<CommitInfoBuf> {
    let files = self.files()?.collect();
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
