//! Interactions with git.
//!
//! Reading the repository (history, trees, tags, configuration, status) and fetching go through gitoxide. What it
//! can't do yet goes through the `git` command: committing and tagging (so the user's signing setup applies),
//! fast-forwarding the working tree (only for a command that writes), and pushing, which happens once, atomically,
//! at the end of a release.

mod cli;
mod fetch;
mod github_url;
mod history;
mod publish;
mod slice;
mod tags;
mod types;

pub use fetch::pull_ref;
pub use gix::ObjectId;
pub use publish::Written;
pub use slice::Slice;
pub use types::{Auth, CommitConfig, CommitInfoBuf, FromTag, FromTagBuf, FullPr, GithubInfo, Span};
#[cfg(feature = "fuzzing")]
pub(crate) use {github_url::github_remote, types::extract_kind};

use crate::errors::{Context as _, Result};
use crate::vcs::{VcsLevel, VcsState};
use gix::bstr::ByteSlice as _;
use gix::remote::Direction;
use history::{CommitChanges, WalkKey};
use publish::Pending;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use tracing::trace;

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
  /// At the remote levels, for a command that writes: the tags of the remote when they were fetched, with the object
  /// each pointed at, to publish what the release tagged against them.
  published_tags: RefCell<HashMap<String, ObjectId>>,
  /// At the remote levels, when the current branch is ahead of the remote: the head of the branch on the remote.
  remote_head_behind: RefCell<Option<ObjectId>>,
  /// At the remote levels: branches asked for that the remote doesn't have.
  missing: RefCell<BTreeSet<String>>,
  /// At the remote levels: remote refs already fetched, with where they pointed.
  fetches: RefCell<HashMap<String, ObjectId>>,
  /// What a release changed locally, to push in one go.
  pending: RefCell<Pending>,
  /// The walks of the history that went to their end, by where they start and the commits they hide.
  walks: RefCell<HashMap<WalkKey, Rc<[ObjectId]>>>,
  /// The single parent of each commit met so far, if it has one, and the files the commit changed.
  changed: RefCell<HashMap<ObjectId, CommitChanges>>
}

enum GitVcsLevel {
  None,
  Local { repo: gix::Repository, root: PathBuf, branch_name: Option<String> },
  Remote { repo: gix::Repository, root: PathBuf, branch_name: Option<String>, remote_name: String, smart: bool }
}

impl Repo {
  // The methods of `Repo` do the best they can at the current VCS level. For example, `commit_ids_to_head` returns
  // nothing at None, and the commits from the given spec to HEAD at Local. At Remote and Smart, it first fetches the
  // current branch, then returns the commits from the spec to its remote head; a command that writes also
  // fast-forwards the branch and working tree to it, or works up to the local HEAD if the branch is ahead (see
  // `catch_up`).
  //
  // Methods that take or return git OIDs fail at None: OIDs only make sense in a repository. Methods that only deal
  // with names, such as `commit_ids_to_head` or `tags_matching`, work at any VCS level.

  pub fn commit_config(&self) -> &CommitConfig { &self.commit_config }

  /// The commit settings of the config, once it is read (see `Mono::open`).
  pub fn set_commit_config(&mut self, commit_config: CommitConfig) { self.commit_config = commit_config; }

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
      published_tags: RefCell::new(HashMap::new()),
      remote_head_behind: RefCell::new(None),
      missing: RefCell::new(BTreeSet::new()),
      fetches: RefCell::new(HashMap::new()),
      pending: RefCell::new(Pending::default()),
      walks: RefCell::new(HashMap::new()),
      changed: RefCell::new(HashMap::new())
    })
  }

  pub fn github_info(&self, auth: &Option<Auth>) -> Result<GithubInfo> {
    match &self.vcs {
      GitVcsLevel::Remote { repo, remote_name, smart: true, .. } => find_github_info(repo, remote_name, auth),
      _ => bail!("No github info at current level")
    }
  }

  pub fn branch_name(&self) -> Result<&Option<String>> {
    match &self.vcs {
      GitVcsLevel::None => err!("No branch name at `none` level."),
      GitVcsLevel::Local { branch_name, .. } | GitVcsLevel::Remote { branch_name, .. } => Ok(branch_name)
    }
  }

  fn repo(&self) -> Result<&gix::Repository> {
    self.repo_and_root().map(|(repo, _)| repo).ok_or_else(|| bad!("No repo at `none` level."))
  }

  /// The repository and its working tree: none at the None level.
  fn repo_and_root(&self) -> Option<(&gix::Repository, &Path)> {
    match &self.vcs {
      GitVcsLevel::None => None,
      GitVcsLevel::Local { repo, root, .. } | GitVcsLevel::Remote { repo, root, .. } => Some((repo, root))
    }
  }

  /// Fails if an operation (merge, rebase...) is in progress, or if the working tree has any change. Untracked files
  /// only count for a command that commits: it would commit them, and remove them if the release fails.
  fn verify_current(&self) -> Result<()> {
    let mut clean = self.clean.borrow_mut();
    let clean = match clean.as_ref() {
      Some(clean) => clean,
      None => clean.insert(check_clean(self.repo()?, self.writes).map_err(|e| format!("{:#}", e)))
    };
    clean.clone().map_err(|e| bad!("{}", e))
  }

  /// Before a fetch: a command that writes fast-forwards the current branch, which needs a clean working tree; one
  /// that reads needs it as at the local level, unless told to ignore it.
  fn verify_fetch(&self) -> Result<()> {
    if self.writes || !self.ignore_current { self.verify_current() } else { Ok(()) }
  }
}

fn open_repo(path: &Path) -> Result<gix::Repository> {
  // Canonical, so the working directory we report is absolute, like the paths versio derives from it.
  let path = path.canonicalize().with_context(|| format!("Can't find {}", path.display()))?;
  let mut repo = gix::discover(path)?;
  // Walking and diffing the history reads the same trees again and again: keep the objects read in memory, unless the
  // git configuration sizes that cache itself (gitoxide.objects.cacheLimit).
  repo.object_cache_size_if_unset(OBJECT_CACHE_BYTES);
  Ok(repo)
}

/// The memory for the objects read from the repository.
const OBJECT_CACHE_BYTES: usize = 64 * 1024 * 1024;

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
  // As for the credentials of the environment: github.com, or the GitHub Enterprise Server that the environment names.
  let server = fetch::github_server(std::env::var("GITHUB_SERVER_URL").ok().as_deref())
    .ok_or_else(|| bad!("GITHUB_SERVER_URL isn't a URL"))?;
  let (owner, name) = github_url::github_remote(url, server.host_str().unwrap_or_default())
    .ok_or_else(|| bad!("Can't find github in remote url {}", url.to_bstring()))?;
  let token = auth.as_ref().and_then(|auth| auth.github_token().clone());
  Ok(GithubInfo::new(server.origin().ascii_serialization(), owner, name, token))
}

fn peel_to_commit_id(repo: &gix::Repository, spec: &str) -> Result<ObjectId> {
  let id = repo.rev_parse_single(spec).with_context(|| format!("Can't find {}", spec))?;
  Ok(id.object()?.peel_to_commit().with_context(|| format!("{} isn't a commit", spec))?.id)
}

fn check_clean(repo: &gix::Repository, untracked: bool) -> Result<()> {
  use gix::status::{Item, UntrackedFiles, index_worktree};

  if let Some(state) = repo.state() {
    bail!("Repository is in the middle of an operation: {:?}.", state);
  }
  let status = repo.status(gix::progress::Discard)?;
  let status = if untracked {
    // Whatever the configuration says: with `status.showUntrackedFiles=no`, gix drops the directory walk, which
    // `untracked_files()` alone wouldn't bring back.
    let walk = repo.dirwalk_options()?.emit_untracked(gix::dir::walk::EmissionMode::Matching);
    status.index_worktree_options_mut(|opts| opts.dirwalk_options = Some(walk))
  } else {
    status.untracked_files(UntrackedFiles::None)
  };
  if let Some(item) = status.into_iter(None)?.next() {
    let item = item?;
    if matches!(item, Item::IndexWorktree(index_worktree::Item::DirectoryContents { .. })) {
      bail!(
        "Repository is not current: {} is untracked, and versio would commit it. Commit it, remove it, or have git \
         ignore it.",
        item.location()
      );
    }
    bail!("Repository is not current: {} has changed.", item.location());
  }
  Ok(())
}
