//! Fetching from the remote: the branches into their remote-tracking branches, with the credentials of the
//! environment when it has some.

use super::cli::Git;
use super::{GitVcsLevel, ObjectId, Repo, peel_to_commit_id};
use crate::errors::{Context as _, Result};
use gix::remote::Direction;
use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use tracing::{info, trace};

impl Repo {
  /// At the remote levels, for a command that writes: fetches the current branch, and brings it up to the remote (see
  /// `catch_up`), so that the files it reads next are those it releases.
  pub fn catch_up_head(&self) -> Result<()> {
    match &self.vcs {
      GitVcsLevel::Remote { .. } if self.writes => self.get_oid_head().map(|_| ()),
      _ => Ok(())
    }
  }

  pub(super) fn get_oid_head(&self) -> Result<ObjectId> {
    match self.branch_name()? {
      Some(branch_name) => self.get_oid(branch_name),
      None => self.get_oid("HEAD")
    }
  }

  /// The commit that `spec` points at. At the remote levels, branches are fetched first (into their remote-tracking
  /// branches), and the current branch is compared to its remote counterpart (see `catch_up`).
  pub(super) fn get_oid(&self, spec: &str) -> Result<ObjectId> {
    match &self.vcs {
      GitVcsLevel::None => bail!("Can't get OID at `none`."),
      GitVcsLevel::Local { repo, .. } => {
        if !self.ignore_current {
          self.verify_current().context("Can't complete get.")?;
        }
        peel_to_commit_id(repo, spec)
      }
      // A command that only reads leaves the current branch where it is: its HEAD is where `catch_up` says.
      GitVcsLevel::Remote { branch_name: Some(branch_name), .. } if spec == "HEAD" && !self.writes => {
        self.get_oid(branch_name)
      }
      GitVcsLevel::Remote { repo, .. } if spec == "HEAD" => {
        if !self.ignore_current {
          self.verify_current().context("Can't complete HEAD get.")?;
        }
        peel_to_commit_id(repo, spec)
      }
      GitVcsLevel::Remote { repo, root, branch_name, remote_name, .. } => {
        if let Some(oid) = self.fetches.borrow().get(spec) {
          return Ok(*oid);
        }
        if self.missing.borrow().contains(spec) {
          bail!("The remote has no {}.", remote_ref(spec));
        }
        self.verify_fetch().context("Can't start fetch.")?;
        let mut oid = fetch_branch(repo, remote_name, spec)?;

        if branch_name.as_deref() == Some(spec) {
          oid = self.catch_up(repo, root, spec, remote_name, oid)?;
        }
        self.fetches.borrow_mut().insert(spec.to_string(), oid);
        Ok(oid)
      }
    }
  }

  /// Compares the current branch `branch` to `remote`, its head on the remote, and returns the commit to work from.
  /// Behind, that is `remote`: a command that writes fast-forwards the branch to it. Ahead, it is the local HEAD, so
  /// that a read shows what a release would release; a command that writes pushes the branch with the release, which
  /// so publishes the commits that the remote lacks. A branch that has diverged from the remote is refused. Only a
  /// command that writes moves anything.
  fn catch_up(
    &self, repo: &gix::Repository, root: &Path, branch: &str, remote_name: &str, remote: ObjectId
  ) -> Result<ObjectId> {
    let local = peel_to_commit_id(repo, "HEAD")?;
    let base = merge_base(repo, local, remote)?;
    if base == Some(local) {
      if local != remote && self.writes {
        info!("Fast-forwarding \"{}\" to {}.", branch, remote);
        Git::new(root).merge_ff_only(&remote.to_string())?;
      }
      Ok(remote)
    } else if base == Some(remote) {
      if self.writes {
        info!("\"{}\" is ahead of {}: working from its HEAD {}, and pushing it.", branch, remote_name, local);
        self.pending.borrow_mut().branch = true;
      } else {
        info!("\"{}\" is ahead of {}: reading from its HEAD {}.", branch, remote_name, local);
      }
      *self.remote_head_behind.borrow_mut() = Some(remote);
      Ok(local)
    } else {
      bail!(
        "Branch \"{}\" has diverged from {}: bring it up to date with the remote (pull or rebase), then try again.",
        branch,
        remote_name
      )
    }
  }

  /// When the current branch is ahead of the remote, once fetched: the head of the branch on the remote, the latest
  /// commit of the branch that the remote (and its GitHub API) knows.
  pub fn remote_head_behind(&self) -> Option<ObjectId> { *self.remote_head_behind.borrow() }

  /// For a paused release that resumes: when the current branch has commits that the remote lacks, it is pushed with
  /// the release, as `catch_up` does, even if the resume commits nothing, so that the tags never point at commits that
  /// the remote lacks. The paused file doesn't record it: the branch of the remote is fetched again to find out.
  pub fn push_branch_if_ahead(&self) -> Result<()> {
    let GitVcsLevel::Remote { repo, branch_name: Some(branch), remote_name, .. } = &self.vcs else { return Ok(()) };
    let remote = fetch_branch(repo, remote_name, branch)?;
    let local = peel_to_commit_id(repo, "HEAD")?;
    if merge_base(repo, local, remote)? != Some(local) {
      info!("\"{}\" has commits that {} lacks: pushing it.", branch, remote_name);
      self.pending.borrow_mut().branch = true;
    }
    Ok(())
  }

  /// The head of pull request `number`: `head_oid` (its `headRefOid`) once its commit is here, or else where the
  /// remote's `refs/pull/<number>/head` points. GitHub keeps that ref after the branch is gone, and has it for the pull
  /// requests from forks too: the branch of the same name on the remote, if any, is another one.
  pub fn pull_head(&self, number: u32, head_oid: Option<&str>) -> Result<ObjectId> {
    let fetched = self.get_oid(&pull_ref(number));
    let known = head_oid.and_then(|oid| peel_to_commit_id(self.repo().ok()?, oid).ok());
    known.map_or(fetched, Ok)
  }

  /// At the remote levels, fetches the branches or the pull request heads (see `pull_ref`) `specs` in one go, so that
  /// `get_oid` finds them already fetched.
  ///
  /// The refs that the remote doesn't have are recorded as missing: `get_oid` fails for them at once. It fetches the
  /// current branch alone, which it also compares to the local one. A failed fetch records nothing.
  pub fn prefetch<'s>(&self, specs: impl IntoIterator<Item = &'s str>) {
    let GitVcsLevel::Remote { repo, branch_name, remote_name, .. } = &self.vcs else { return };
    let mut wanted: Vec<&str> = Vec::new();
    for spec in specs {
      let fetched = self.fetches.borrow().contains_key(spec);
      if !fetched && spec != "HEAD" && branch_name.as_deref() != Some(spec) && !wanted.contains(&spec) {
        wanted.push(spec);
      }
    }
    // One branch is fetched as well by `get_oid`; it also checks first that the working tree is current.
    if wanted.len() < 2 || self.verify_fetch().is_err() {
      return;
    }

    let trackings: Vec<String> = wanted.iter().map(|spec| tracking_ref(remote_name, spec)).collect();
    let refspecs: Vec<String> =
      wanted.iter().zip(&trackings).map(|(spec, tracking)| fetch_refspec(spec, tracking)).collect();
    let refspecs: Vec<&str> = refspecs.iter().map(String::as_str).collect();
    let outcome = match fetch(repo, remote_name, &refspecs) {
      Ok(outcome) => outcome,
      Err(e) => {
        trace!("Couldn't fetch the refs together, fetching them one by one: {:#}", e);
        return;
      }
    };

    for (spec, tracking) in wanted.iter().zip(&trackings) {
      if !outcome.as_ref().is_some_and(|outcome| fetched_into(outcome, tracking)) {
        self.missing.borrow_mut().insert(spec.to_string());
      } else if let Ok(oid) = peel_to_commit_id(repo, tracking) {
        self.fetches.borrow_mut().insert(spec.to_string(), oid);
      }
    }
  }
}

/// Fetches the branch `branch` of the remote, or a full ref such as a pull request head, where `tracking_ref` says,
/// and returns the commit it points at.
fn fetch_branch(repo: &gix::Repository, remote_name: &str, branch: &str) -> Result<ObjectId> {
  let tracking = tracking_ref(remote_name, branch);
  let outcome = fetch(repo, remote_name, &[&fetch_refspec(branch, &tracking)])?;
  if !outcome.is_some_and(|outcome| fetched_into(&outcome, &tracking)) {
    bail!("The remote has no {}.", remote_ref(branch));
  }
  peel_to_commit_id(repo, &tracking)
}

/// The ref of the remote that points at the head of pull request `number`.
pub fn pull_ref(number: u32) -> String { format!("refs/pull/{}/head", number) }

/// The full name, on the remote, of `spec`: a branch name, or a full ref.
fn remote_ref(spec: &str) -> String {
  if spec.starts_with("refs/") { spec.to_string() } else { format!("refs/heads/{}", spec) }
}

/// Where `spec` (see `remote_ref`) is fetched: a branch into its remote-tracking branch, a pull request head under
/// `refs/versio/pull/<remote>/`.
fn tracking_ref(remote_name: &str, spec: &str) -> String {
  match spec.strip_prefix("refs/pull/") {
    Some(pull) => format!("refs/versio/pull/{}/{}", remote_name, pull),
    None => format!("refs/remotes/{}/{}", remote_name, spec)
  }
}

/// The refspec that fetches `spec` (see `remote_ref`) into `tracking`.
fn fetch_refspec(spec: &str, tracking: &str) -> String { format!("+{}:{}", remote_ref(spec), tracking) }

/// The best common ancestor of the commits `one` and `two`, if they have one.
fn merge_base(repo: &gix::Repository, one: ObjectId, two: ObjectId) -> Result<Option<ObjectId>> {
  Ok(repo.merge_base(one, two)?.map(|base| base.detach()))
}

/// Fetch `refspecs` from the remote: none when the remote has none of the refs they name exactly. Credentials come
/// from git's configuration (credential helpers, ssh agent), or from `GITHUB_USER` / `GITHUB_TOKEN` when both are set.
pub(super) fn fetch(
  repo: &gix::Repository, remote_name: &str, refspecs: &[&str]
) -> Result<Option<gix::remote::fetch::Outcome>> {
  if let Some(state) = repo.state() {
    bail!("Can't fetch: repository is in the middle of an operation: {:?}.", state);
  }
  info!("Fetching {:?} from {}.", refspecs, remote_name);

  // Exactly `refspecs`: `with_refspecs` would add them to those of the remote's configuration, fetching every branch.
  let mut remote = repo.find_remote(remote_name)?.with_fetch_tags(gix::remote::fetch::Tags::None);
  remote.replace_refspecs(refspecs.iter().copied(), Direction::Fetch)?;
  let mut connection = remote.connect(Direction::Fetch)?;
  if let Some(creds) = env_credentials() {
    // Only for GitHub over https: any other request goes to git's configuration, as without them.
    let mut configured = connection.configured_credentials_for_current_url();
    connection = connection.with_credentials(move |action| match action {
      gix::credentials::helper::Action::Get(ctx) if creds.serve(&ctx) => {
        Ok(Some(gix::credentials::protocol::Outcome {
          credentials: gix::sec::identity::Credentials::UsernamePassword {
            username: creds.user.clone(),
            password: creds.token.clone(),
            oauth_refresh_token: None
          },
          next: ctx.into()
        }))
      }
      action => configured(action)
    });
  }

  let interrupt = AtomicBool::new(false);
  let prepared = connection.prepare_fetch(gix::progress::Discard, Default::default())?;
  if prepared.ref_map().is_missing_required_mapping() {
    trace!("The remote has none of {:?}.", refspecs);
    return Ok(None);
  }
  let outcome = prepared.receive(gix::progress::Discard, &interrupt)?;
  trace!("Fetched: {:?}", outcome.status);
  Ok(Some(outcome))
}

/// Whether the fetch of `outcome` updated `local` from a ref the remote has: a branch the remote doesn't have maps to
/// nothing, and the ref it would have updated may be a stale one.
fn fetched_into(outcome: &gix::remote::fetch::Outcome, local: &str) -> bool {
  outcome.ref_map.mappings.iter().any(|m| m.local.as_ref().is_some_and(|l| l == local))
}

/// The user and token of `GITHUB_USER` / `GITHUB_TOKEN`, which fetches and pushes both use when both are set (and
/// not empty), for the GitHub host only.
pub(super) fn env_credentials() -> Option<EnvCredentials> {
  let (user, token) = credentials_from(std::env::var_os("GITHUB_USER"), std::env::var_os("GITHUB_TOKEN"))?;
  let host = github_host(std::env::var("GITHUB_SERVER_URL").ok().as_deref())?;
  Some(EnvCredentials { user, token, host })
}

/// Credentials of the environment, and the only host they go to, over https.
pub(super) struct EnvCredentials {
  pub(super) user: String,
  pub(super) token: String,
  /// As git's credential requests name a host: with its port, unless it is https's.
  pub(super) host: String
}

impl EnvCredentials {
  /// Whether they go to `url`.
  pub(super) fn serve_url(&self, url: &gix::Url) -> bool {
    self.serve(&gix::credentials::protocol::Context { url: Some(url.to_bstring()), ..Default::default() })
  }

  /// Whether to answer the credential request `ctx`: only for the GitHub host, over https.
  fn serve(&self, ctx: &gix::credentials::protocol::Context) -> bool {
    let mut ctx = ctx.clone();
    if ctx.destructure_url_in_place(false).is_err() {
      return false;
    }
    ctx.protocol.as_deref() == Some("https") && ctx.host.as_deref() == Some(self.host.as_str())
  }
}

/// The web address of GitHub: `server_url` (`GITHUB_SERVER_URL`) when set, or else github.com. None when it isn't a URL.
pub(super) fn github_server(server_url: Option<&str>) -> Option<reqwest::Url> {
  reqwest::Url::parse(server_url.filter(|url| !url.is_empty()).unwrap_or("https://github.com")).ok()
}

/// The host of GitHub: that of `server_url` (`GITHUB_SERVER_URL`, which GitHub Actions sets, also for GitHub Enterprise
/// Server) when set, or else github.com. None when it isn't a URL with a host.
fn github_host(server_url: Option<&str>) -> Option<String> {
  let url = github_server(server_url)?;
  let host = url.host_str()?;
  Some(url.port().map_or_else(|| host.to_string(), |port| format!("{}:{}", host, port)))
}

/// The credentials of a user and a token, when both are set, not empty and valid Unicode.
fn credentials_from(user: Option<OsString>, token: Option<OsString>) -> Option<(String, String)> {
  let usable = |value: Option<OsString>| value?.into_string().ok().filter(|v| !v.is_empty());
  Some((usable(user)?, usable(token)?))
}

#[cfg(test)]
mod test {
  use super::{EnvCredentials, credentials_from, github_host};
  use std::ffi::OsString;

  #[test]
  fn github_host_follows_the_server_url() {
    assert_eq!(github_host(None).as_deref(), Some("github.com"));
    assert_eq!(github_host(Some("")).as_deref(), Some("github.com"));
    assert_eq!(github_host(Some("https://ghe.example.com")).as_deref(), Some("ghe.example.com"));
    assert_eq!(github_host(Some("https://ghe.example.com:8443/")).as_deref(), Some("ghe.example.com:8443"));
    assert_eq!(github_host(Some("not a url")), None);
  }

  /// The token goes to GitHub over https, and nowhere else.
  #[test]
  fn credentials_only_serve_github_over_https() {
    let creds = EnvCredentials { user: "u".into(), token: "t".into(), host: "github.com".into() };
    let serves = |url: &str| {
      let ctx = gix::credentials::protocol::Context { url: Some(url.into()), ..Default::default() };
      creds.serve(&ctx)
    };
    assert!(serves("https://github.com/acme/ci.git"));
    assert!(!serves("http://github.com/acme/ci.git"));
    assert!(!serves("https://github.com.evil.example/acme/ci.git"));
    assert!(!serves("https://github.com:8443/acme/ci.git"));
    assert!(!serves("https://gitlab.com/acme/ci.git"));
    let url = |url: &str| gix::url::parse(gix::bstr::BStr::new(url)).unwrap();
    assert!(creds.serve_url(&url("https://github.com/acme/ci.git")));
    assert!(!creds.serve_url(&url("git@github.com:acme/ci.git")));
    assert!(!creds.serve_url(&url("/srv/git/ci.git")));
  }

  #[test]
  fn credentials_need_a_user_and_a_token() {
    let os = |v: &str| Some(OsString::from(v));
    assert_eq!(credentials_from(os("u"), os("t")), Some(("u".into(), "t".into())));
    assert_eq!(credentials_from(None, os("t")), None);
    assert_eq!(credentials_from(os("u"), None), None);
    assert_eq!(credentials_from(os(""), os("t")), None);
    assert_eq!(credentials_from(os("u"), os("")), None);
  }

  #[cfg(unix)]
  #[test]
  fn credentials_must_be_unicode() {
    use std::os::unix::ffi::OsStringExt;
    let invalid = Some(OsString::from_vec(vec![0xff]));
    assert_eq!(credentials_from(Some("u".into()), invalid), None);
  }
}
