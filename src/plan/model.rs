//! A plan: how much each project changes, and the changelog of the changes.

use crate::config::ProjectId;
use crate::git::{CommitInfoBuf, FullPr};
use crate::version::Size;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

/// Additional information about a plan that doesn't contribute to its execution, but may still interest the user.
#[derive(Default)]
pub struct PlanInfo {
  failed_commits: BTreeSet<CommitInfoBuf>
}

impl PlanInfo {
  pub fn failed_commits(&self) -> &BTreeSet<CommitInfoBuf> { &self.failed_commits }
  pub fn add_failed_commit(&mut self, failure: CommitInfoBuf) { self.failed_commits.insert(failure); }
}

pub struct Plan {
  pub(super) incrs: BTreeMap<ProjectId, (Size, Changelog)>, // proj ID, incr size, changelog
  pub(super) ineffective: Vec<LoggedPr>,                    // PRs that didn't apply to any project
  pub(super) chain_writes: Vec<(ProjectId, ProjectId)>,
  pub(super) info: PlanInfo
}

impl Plan {
  pub fn incrs(&self) -> &BTreeMap<ProjectId, (Size, Changelog)> { &self.incrs }
  pub fn ineffective(&self) -> &[LoggedPr] { &self.ineffective }
  pub fn chain_writes(&self) -> &[(ProjectId, ProjectId)] { &self.chain_writes }
  pub fn info(&self) -> &PlanInfo { &self.info }

  /// The short hashes of the commits that couldn't be sized, for the error messages.
  pub fn failed_hashes(&self) -> String {
    let mut commits =
      self.info().failed_commits().iter().rev().take(5).map(|c| c.id()[.. 7].to_string()).collect::<Vec<_>>().join(",");
    if self.info().failed_commits().len() > 5 {
      commits.push_str(",...");
    }
    if commits.is_empty() {
      // This shouldn't happen.
      commits.push_str("<unfound>");
    }

    commits
  }
}

pub struct Changelog {
  pub(super) entries: Vec<ChangelogEntry>
}

pub enum ChangelogEntry {
  Pr(LoggedPr, Size),
  Dep(ProjectId, String)
}

impl Changelog {
  pub fn empty() -> Changelog { Changelog { entries: Vec::new() } }
  pub fn entries(&self) -> &[ChangelogEntry] { &self.entries }
  pub fn add_entry(&mut self, pr: LoggedPr, size: Size) { self.entries.push(ChangelogEntry::Pr(pr, size)); }

  pub fn add_dep(&mut self, id: ProjectId, name: impl ToString) {
    self.entries.push(ChangelogEntry::Dep(id, name.to_string()));
  }

  pub fn is_empty(&self) -> bool { self.entries.is_empty() }
}

#[cfg(any(test, feature = "fuzzing"))]
impl Changelog {
  /// The changelog of one pull request, all of whose commits are included.
  pub fn of_pr(number: u32, title: String, url: Option<String>, commits: Vec<(CommitMeta, Size)>) -> Changelog {
    Changelog::empty().with_pr(number, title, url, commits)
  }

  /// This changelog, with one more pull request, all of whose commits are included.
  pub fn with_pr(
    mut self, number: u32, title: String, url: Option<String>, commits: Vec<(CommitMeta, Size)>
  ) -> Changelog {
    let commits = commits
      .into_iter()
      .map(|(meta, size)| LoggedCommit { meta: Rc::new(meta), size, applies: true, duplicate: false })
      .collect();
    let pr = LoggedPr { number, title, best_guess: false, discovery_order: 0, commits, url };
    self.entries.push(ChangelogEntry::Pr(pr, Size::Patch));
    self
  }
}

pub struct LoggedPr {
  number: u32,
  title: String,
  /// Whether the pull request's branch is gone: its commits are then placeholders, known by their ids only.
  best_guess: bool,
  discovery_order: usize,
  pub(super) commits: Vec<LoggedCommit>,
  url: Option<String>
}

impl LoggedPr {
  pub fn capture(pr: &FullPr, url: Option<String>) -> LoggedPr {
    LoggedPr {
      number: pr.number(),
      title: pr.title().to_string(),
      best_guess: pr.best_guess(),
      discovery_order: pr.discovery_order(),
      commits: Vec::new(),
      url
    }
  }

  /// The same pull request, with no commits yet.
  pub(super) fn without_commits(&self) -> LoggedPr {
    LoggedPr { commits: Vec::new(), title: self.title.clone(), url: self.url.clone(), ..*self }
  }

  pub fn number(&self) -> u32 { self.number }
  pub fn title(&self) -> &str { &self.title }
  pub fn best_guess(&self) -> bool { self.best_guess }
  pub fn discovery_order(&self) -> usize { self.discovery_order }
  pub fn commits(&self) -> &[LoggedCommit] { &self.commits }
  pub fn url(&self) -> &Option<String> { &self.url }
}

/// What describes a commit, the same in the changelog of every project: shared rather than copied for each one.
pub struct CommitMeta {
  oid: String,
  summary: String,
  message: String,
  url: Option<String>
}

impl CommitMeta {
  pub fn new(oid: String, summary: String, message: String, url: Option<String>) -> CommitMeta {
    CommitMeta { oid, summary, message, url }
  }
}

pub struct LoggedCommit {
  meta: Rc<CommitMeta>,
  pub(super) size: Size,
  pub(super) applies: bool,
  pub(super) duplicate: bool
}

impl LoggedCommit {
  pub fn new(meta: Rc<CommitMeta>, size: Size) -> LoggedCommit {
    LoggedCommit { meta, size, applies: false, duplicate: false }
  }

  /// A commit that applies to the project whose changelog it is in.
  pub(super) fn applying(meta: Rc<CommitMeta>, size: Size) -> LoggedCommit {
    LoggedCommit { meta, size, applies: true, duplicate: false }
  }

  /// Whether this is the commit that `meta` describes, for the same planning.
  pub(super) fn is(&self, meta: &Rc<CommitMeta>) -> bool { Rc::ptr_eq(&self.meta, meta) }

  pub fn applies(&self) -> bool { self.applies }
  pub fn duplicate(&self) -> bool { self.duplicate }
  pub fn included(&self) -> bool { self.applies && !self.duplicate }
  pub fn oid(&self) -> &str { &self.meta.oid }
  pub fn summary(&self) -> &str { &self.meta.summary }
  pub fn message(&self) -> &str { &self.meta.message }
  pub fn size(&self) -> Size { self.size }
  pub fn url(&self) -> &Option<String> { &self.meta.url }
}
