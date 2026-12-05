//! Interactions with git.
//!
//! Reading the repository (history, trees, tags, configuration, status) and fetching go through gitoxide. What it
//! can't do yet goes through the `git` command: committing and tagging (so the user's signing setup applies),
//! fast-forwarding the working tree (only for a command that writes), and pushing, which happens once, atomically,
//! at the end of a release.

mod cli;
mod fetch;
mod github_url;
mod publish;
mod types;

pub use gix::ObjectId;
pub use publish::Written;
pub use types::{Auth, CommitConfig, CommitInfoBuf, FromTag, FromTagBuf, FullPr, GithubInfo, Span};

use crate::errors::{Context as _, Result};
use crate::vcs::{VcsLevel, VcsState};
use fetch::fetch;
use gix::bstr::ByteSlice as _;
use gix::remote::Direction;
use jiff::Timestamp;
use publish::Pending;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use tracing::{trace, warn};
use types::{epoch, extract_kind, git_time};

pub struct Repo {
  vcs: GitVcsLevel,
  ignore_current: bool,
  /// Whether the command commits and tags. Only then do fetches update the local tags, and the current branch.
  writes: bool,
  commit_config: CommitConfig,
  /// Whether the working tree was clean: computed once, as it's costly on big repositories.
  clean: RefCell<Option<std::result::Result<(), String>>>,
  /// All tags, with the commit they point at.
  tags: RefCell<Option<Vec<(String, ObjectId)>>>,
  /// At the remote levels: whether all tags were fetched yet.
  fetched_tags: RefCell<bool>,
  /// At the remote levels, for a command that only reads: the tags of the remote, fetched apart from the local ones
  /// (see `remote_tags_prefix`), which they stand in for.
  remote_tags: RefCell<BTreeSet<String>>,
  /// At the remote levels: remote refs already fetched, with where they pointed.
  fetches: RefCell<HashMap<String, ObjectId>>,
  /// What a release changed locally, to push in one go.
  pending: RefCell<Pending>
}

enum GitVcsLevel {
  None,
  Local { repo: gix::Repository, root: PathBuf, branch_name: Option<String> },
  Remote { repo: gix::Repository, root: PathBuf, branch_name: Option<String>, remote_name: String, smart: bool }
}

impl Repo {
  // The methods of `Repo` do the best they can at the current VCS level. For example, `commits_to_head` returns
  // nothing at None, and the commits from the given spec to HEAD at Local. At Remote and Smart, it first fetches the
  // current branch, then returns the commits from the spec to its remote head; a command that writes also
  // fast-forwards the branch and working tree to it, or works up to the local HEAD if the branch is ahead (see
  // `catch_up`).
  //
  // Methods that take or return git OIDs fail at None: OIDs only make sense in a repository. Methods that only deal
  // with names, such as `commits_to_head` or `tags_matching`, work at any VCS level.

  pub fn commit_config(&self) -> &CommitConfig { &self.commit_config }

  /// Return the vcs level that this repository can support.
  pub fn detect<P: AsRef<Path>>(path: P) -> Result<VcsLevel> {
    let Ok(repo) = open_repo(path.as_ref()) else { return Ok(VcsLevel::None) };
    let Ok(branch_name) = find_branch_name(&repo) else { return Ok(VcsLevel::None) };
    trace!("Detected branch name: {:?}.", branch_name);

    match find_remote_name(&repo, &branch_name) {
      Ok(remote_name) => {
        trace!("Detected remote name: \"{}\".", remote_name);
        if find_github_info(&repo, &remote_name, &None).is_ok() { Ok(VcsLevel::Smart) } else { Ok(VcsLevel::Remote) }
      }
      Err(e) => {
        trace!("No remote name: {:?}.", e);
        Ok(VcsLevel::Local)
      }
    }
  }

  /// The working tree of the repository that holds `path`.
  pub fn working_dir(path: &Path) -> Result<PathBuf> { workdir_of(&open_repo(path)?) }

  pub fn open<P: AsRef<Path>>(path: P, vcs: VcsState, commit_config: CommitConfig) -> Result<Repo> {
    let level = match vcs.level() {
      VcsLevel::None => GitVcsLevel::None,
      level => {
        let repo = open_repo(path.as_ref())?;
        let root = workdir_of(&repo)?;
        let branch_name = find_branch_name(&repo)?;
        if level.is_local() {
          GitVcsLevel::Local { repo, root, branch_name }
        } else {
          let remote_name = find_remote_name(&repo, &branch_name)?;
          let smart = *level == VcsLevel::Smart;
          GitVcsLevel::Remote { repo, root, branch_name, remote_name, smart }
        }
      }
    };

    Ok(Repo {
      vcs: level,
      ignore_current: vcs.ignore_current(),
      writes: vcs.writes(),
      commit_config,
      clean: RefCell::new(None),
      tags: RefCell::new(None),
      fetched_tags: RefCell::new(false),
      remote_tags: RefCell::new(BTreeSet::new()),
      fetches: RefCell::new(HashMap::new()),
      pending: RefCell::new(Pending::default())
    })
  }

  pub fn slice(&self, refspec: FromTagBuf) -> Slice<'_> { Slice { repo: self, refspec } }

  /// The tags matching the fnmatch-style `pattern` (where `*` also matches `/`), sorted, each with the commit it
  /// points at.
  pub fn tags_matching(&self, pattern: Option<&str>) -> Result<Vec<(String, ObjectId)>> {
    let (GitVcsLevel::Local { repo, .. } | GitVcsLevel::Remote { repo, .. }) = &self.vcs else { return Ok(Vec::new()) };
    self.fetch_tags()?;

    let pattern = pattern.map(glob::Pattern::new).transpose()?;
    let mut cache = self.tags.borrow_mut();
    let all = match cache.as_ref() {
      Some(all) => all,
      None => cache.insert(self.list_tags(repo)?)
    };
    Ok(all.iter().filter(|(name, _)| pattern.as_ref().is_none_or(|p| p.matches(name))).cloned().collect())
  }

  /// At the remote levels, fetches all tags, once. A command that writes fetches them over the local tags: it builds
  /// on them, and pushes its own tags with leases taken from them. A command that only reads leaves the local tags
  /// alone: it fetches the remote's apart, and reads them in place of the local ones of the same names.
  fn fetch_tags(&self) -> Result<()> {
    let GitVcsLevel::Remote { repo, remote_name, .. } = &self.vcs else { return Ok(()) };
    if *self.fetched_tags.borrow() {
      return Ok(());
    }
    if self.writes {
      fetch(repo, remote_name, &["+refs/tags/*:refs/tags/*"]).context("Can't fetch all tags")?;
    } else {
      let prefix = remote_tags_prefix(remote_name);
      let outcome =
        fetch(repo, remote_name, &[&format!("+refs/tags/*:{}*", prefix)]).context("Can't fetch all tags")?;
      // Only the tags that the remote has now: the refs left from an earlier fetch may be stale.
      let names =
        outcome.ref_map.mappings.iter().filter_map(|m| m.local.as_ref()?.to_str().ok()?.strip_prefix(&prefix));
      *self.remote_tags.borrow_mut() = names.map(str::to_string).collect();
    }
    *self.fetched_tags.borrow_mut() = true;
    self.tags.borrow_mut().take();
    Ok(())
  }

  /// All tags, sorted, with the commit each points at: those of the remote in place of the local ones, if fetched apart.
  fn list_tags(&self, repo: &gix::Repository) -> Result<Vec<(String, ObjectId)>> {
    let remote_tags = self.remote_tags.borrow();
    let mut tags = list_refs(repo, "refs/tags/")?;
    if let GitVcsLevel::Remote { remote_name, .. } = &self.vcs
      && !remote_tags.is_empty()
    {
      tags.retain(|(name, _)| !remote_tags.contains(name));
      let remote = list_refs(repo, &remote_tags_prefix(remote_name))?;
      tags.extend(remote.into_iter().filter(|(name, _)| remote_tags.contains(name)));
      tags.sort();
    }
    Ok(tags)
  }

  /// The ref of the tag `tag`: the one fetched apart from the remote, if any, or else the local one.
  fn tag_ref(&self, tag: &str) -> String {
    match &self.vcs {
      GitVcsLevel::Remote { remote_name, .. } if self.remote_tags.borrow().contains(tag) => {
        format!("{}{}", remote_tags_prefix(remote_name), tag)
      }
      _ => format!("refs/tags/{}", tag)
    }
  }

  /// The commit that `spec` (any revision) points at; a tag is read as `tag_ref` says.
  fn commit_id(&self, spec: &str) -> Result<ObjectId> {
    let repo = self.repo()?;
    self.fetch_tags()?;
    if self.remote_tags.borrow().contains(spec) {
      return peel_to_commit_id(repo, &self.tag_ref(spec));
    }
    peel_to_commit_id(repo, spec)
  }

  pub fn github_info(&self, auth: &Option<Auth>) -> Result<GithubInfo> {
    match &self.vcs {
      GitVcsLevel::Remote { repo, remote_name, smart: true, .. } => find_github_info(repo, remote_name, auth),
      _ => bail!("No github info at current level")
    }
  }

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

  pub fn annotation_of(&self, tag: &str) -> Option<String> {
    let repo = self.repo().ok()?;
    self.fetch_tags().ok()?;
    let reference = repo.try_find_reference(self.tag_ref(tag).as_str()).ok()??;
    let tag = reference.id().object().ok()?.try_into_tag().ok()?;
    let message = tag.decode().ok()?.message.to_str_lossy().into_owned();
    Some(message)
  }

  pub fn branch_name(&self) -> Result<&Option<String>> {
    match &self.vcs {
      GitVcsLevel::None => err!("No branch name at `none` level."),
      GitVcsLevel::Local { branch_name, .. } | GitVcsLevel::Remote { branch_name, .. } => Ok(branch_name)
    }
  }

  fn repo(&self) -> Result<&gix::Repository> {
    match &self.vcs {
      GitVcsLevel::None => err!("No repo at `none` level."),
      GitVcsLevel::Local { repo, .. } | GitVcsLevel::Remote { repo, .. } => Ok(repo)
    }
  }

  /// Fails if an operation (merge, rebase...) is in progress, or if the working tree has any change, untracked
  /// files included.
  fn verify_current(&self) -> Result<()> {
    let mut clean = self.clean.borrow_mut();
    let clean = match clean.as_ref() {
      Some(clean) => clean,
      None => clean.insert(check_clean(self.repo()?).map_err(|e| format!("{:#}", e)))
    };
    clean.clone().map_err(|e| bad!("{}", e))
  }

  /// Before a fetch: a command that writes fast-forwards the current branch, which needs a clean working tree; one
  /// that reads needs it as at the local level, unless told to ignore it.
  fn verify_fetch(&self) -> Result<()> {
    if self.writes || !self.ignore_current { self.verify_current() } else { Ok(()) }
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

/// A view of the repository at a given commit.
#[derive(Clone)]
pub struct Slice<'r> {
  repo: &'r Repo,
  refspec: FromTagBuf
}

impl<'r> Slice<'r> {
  pub fn has_blob(&self, path: &str) -> Result<bool> { Ok(self.blob_id(path)?.is_some()) }

  /// The id of the file at `path`, if there is one.
  pub fn blob_id(&self, path: &str) -> Result<Option<ObjectId>> {
    Ok(self.entry(path)?.filter(|e| e.mode().is_blob()).map(|e| e.object_id()))
  }

  /// The content of the file at `path`.
  pub fn blob(&self, path: &str) -> Result<Vec<u8>> {
    let entry = self.entry(path)?.ok_or_else(|| bad!("No file {} at {}.", path, self.refspec.tag()))?;
    if !entry.mode().is_blob() {
      bail!("Not a file: {} at {}.", path, self.refspec.tag());
    }
    Ok(entry.object()?.detach().data)
  }

  /// Names of the entries of the directory at `path` (the root if `None`) matching `regex`.
  pub fn subdirs(&self, path: Option<&str>, regex: &str) -> Result<Vec<String>> {
    trace!("Finding git subdirs at {:?}", path);
    let regex = regex::Regex::new(regex)?;
    let tree = self.tree()?;
    let tree = match path.filter(|p| !p.is_empty()) {
      None => tree,
      Some(path) => {
        let entry = tree.lookup_entry_by_path(normalize(path))?.ok_or_else(|| bad!("No directory {}.", path))?;
        entry.object()?.try_into_tree().map_err(|_| bad!("Not a directory: {}", path))?
      }
    };
    let decoded = tree.decode()?;
    Ok(decoded.entries.iter().map(|e| e.filename.to_str_lossy().into_owned()).filter(|n| regex.is_match(n)).collect())
  }

  pub fn date(&self) -> Result<Option<Timestamp>> {
    let repo = self.repo.repo()?;
    match self.repo.commit_id(self.refspec.tag()) {
      Ok(oid) => Ok(Some(git_time(repo.find_commit(oid)?.time()?)?)),
      Err(_) if self.refspec.as_from_tag().else_none() => Ok(None),
      Err(e) => Err(e)
    }
  }

  fn tree(&self) -> Result<gix::Tree<'r>> {
    let repo = self.repo.repo()?;
    let oid = self.repo.commit_id(self.refspec.tag())?;
    Ok(repo.find_commit(oid)?.tree()?)
  }

  fn entry(&self, path: &str) -> Result<Option<gix::object::tree::Entry<'r>>> {
    match self.tree() {
      Ok(tree) => Ok(tree.lookup_entry_by_path(normalize(path))?),
      Err(e) if self.refspec.as_from_tag().else_none() => {
        trace!("No tree at {}: {:#}", self.refspec, e);
        Ok(None)
      }
      Err(e) => Err(e)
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

fn open_repo(path: &Path) -> Result<gix::Repository> {
  // Canonical, so the working directory we report is absolute, like the paths versio derives from it.
  let path = path.canonicalize().with_context(|| format!("Can't find {}", path.display()))?;
  Ok(gix::discover(path)?)
}

fn workdir_of(repo: &gix::Repository) -> Result<PathBuf> {
  Ok(repo.workdir().ok_or_else(|| bad!("Repo has no working dir"))?.to_path_buf())
}

fn find_branch_name(repo: &gix::Repository) -> Result<Option<String>> {
  match repo.head_name()? {
    None => Ok(None),
    Some(name) => match name.as_bstr().to_str_lossy().strip_prefix("refs/heads/") {
      Some(branch) => Ok(Some(branch.to_string())),
      None => err!("Current {} is not a branch.", name.as_bstr())
    }
  }
}

fn find_remote_name(repo: &gix::Repository, branch_name: &Option<String>) -> Result<String> {
  let configured = branch_name
    .as_deref()
    .and_then(|branch| repo.branch_remote_name(branch, Direction::Fetch))
    .and_then(|name| name.as_symbol().map(|s| s.to_string()));
  if let Some(name) = configured {
    return Ok(name);
  }

  let remotes = repo.remote_names();
  match remotes.len() {
    0 => err!("No remotes in this repo."),
    1 => Ok(remotes.iter().next().expect("one remote").to_str_lossy().into_owned()),
    _ => err!("Too many remotes in this repo, and no remote configured for branch {:?}.", branch_name)
  }
}

fn find_github_info(repo: &gix::Repository, remote_name: &str, auth: &Option<Auth>) -> Result<GithubInfo> {
  let remote = repo.find_remote(remote_name)?;
  let url = remote.url(Direction::Fetch).ok_or_else(|| bad!("Remote {} has no url.", remote_name))?;
  let path = url.path.to_str_lossy();
  let (owner, name) = github_url::owner_repo(url.host(), &path)
    .ok_or_else(|| bad!("Can't find github in remote url {}", url.to_bstring()))?;
  let token = auth.as_ref().and_then(|auth| auth.github_token().clone());
  Ok(GithubInfo::new(owner, name, token))
}

fn peel_to_commit_id(repo: &gix::Repository, spec: &str) -> Result<ObjectId> {
  let id = repo.rev_parse_single(spec).with_context(|| format!("Can't find {}", spec))?;
  Ok(id.object()?.peel_to_commit().with_context(|| format!("{} isn't a commit", spec))?.id)
}

/// Where a command that only reads fetches the tags of `remote`, apart from the local tags.
fn remote_tags_prefix(remote: &str) -> String { format!("refs/versio/tags/{}/", remote) }

/// The tags under `prefix`, sorted by their names without it, with the commit each points at.
fn list_refs(repo: &gix::Repository, prefix: &str) -> Result<Vec<(String, ObjectId)>> {
  let platform = repo.references()?;
  let mut tags = Vec::new();
  for reference in platform.prefixed(prefix)? {
    let mut reference = reference.map_err(|e| bad!("Can't read tag: {}", e))?;
    let full = reference.name().as_bstr().to_str_lossy().into_owned();
    let name = full.strip_prefix(prefix).unwrap_or(&full).to_string();
    match reference.peel_to_commit() {
      Ok(commit) => tags.push((name, commit.id)),
      Err(e) => trace!("Ignoring tag {}, which isn't on a commit: {:#}", name, e)
    }
  }
  tags.sort();
  Ok(tags)
}

fn check_clean(repo: &gix::Repository) -> Result<()> {
  if let Some(state) = repo.state() {
    bail!("Repository is in the middle of an operation: {:?}.", state);
  }
  let status = repo.status(gix::progress::Discard)?.untracked_files(gix::status::UntrackedFiles::Files);
  if let Some(item) = status.into_iter(None)?.next() {
    bail!("Repository is not current: {} has changed.", item?.location());
  }
  Ok(())
}

/// Paths in git trees always use `/`.
fn normalize(path: &str) -> String { path.replace('\\', "/") }
