//! Recognizes GitHub remotes, whatever form their URL takes.

use gix::bstr::ByteSlice as _;

/// The `(owner, repository)` of a remote on the GitHub at `github_host`.
pub fn github_remote(url: &gix::Url, github_host: &str) -> Option<(String, String)> {
  if !url.host().is_some_and(|host| host.eq_ignore_ascii_case(github_host)) {
    return None;
  }
  owner_repo(&url.path.to_str_lossy())
}

/// The `(owner, repository)` of a GitHub remote, given the path of its URL.
///
/// Handles the path shapes git produces for `https://`, `ssh://` and scp-like (`git@github.com:o/r`) URLs, with or
/// without a trailing `.git` or `/`.
fn owner_repo(path: &str) -> Option<(String, String)> {
  let path = path.trim_matches('/');
  let path = path.strip_suffix(".git").unwrap_or(path);
  let (owner, repo) = path.split_once('/')?;
  if owner.is_empty() || repo.is_empty() || repo.contains('/') {
    return None;
  }
  Some((owner.to_string(), repo.to_string()))
}

#[cfg(test)]
mod test {
  use super::github_remote;

  fn parse(url: &str) -> Option<(String, String)> { parse_on("github.com", url) }

  fn parse_on(host: &str, url: &str) -> Option<(String, String)> {
    github_remote(&gix::url::parse(gix::bstr::BStr::new(url)).expect("valid url"), host)
  }

  fn some(owner: &str, repo: &str) -> Option<(String, String)> { Some((owner.into(), repo.into())) }

  #[test]
  fn https() {
    assert_eq!(parse("https://github.com/acme/ci.git"), some("acme", "ci"));
  }

  #[test]
  fn https_without_suffix_and_trailing_slash() {
    assert_eq!(parse("https://github.com/acme/ci/"), some("acme", "ci"));
  }

  #[test]
  fn https_with_user() {
    assert_eq!(parse("https://bot@github.com/acme/ci.git"), some("acme", "ci"));
  }

  #[test]
  fn scp_like() {
    assert_eq!(parse("git@github.com:acme/ci.git"), some("acme", "ci"));
  }

  #[test]
  fn ssh_scheme() {
    assert_eq!(parse("ssh://git@github.com/acme/ci.git"), some("acme", "ci"));
  }

  #[test]
  fn enterprise_server() {
    for url in ["https://ghe.example.com:8443/acme/ci.git", "git@GHE.example.com:acme/ci.git"] {
      assert_eq!(parse_on("ghe.example.com", url), some("acme", "ci"), "{}", url);
      assert_eq!(parse(url), None, "{}", url);
    }
    assert_eq!(parse_on("ghe.example.com", "https://github.com/acme/ci.git"), None);
  }

  #[test]
  fn other_host() {
    assert_eq!(parse("https://gitlab.com/acme/ci.git"), None);
  }

  #[test]
  fn local_path() {
    assert_eq!(parse("/tmp/origin.git"), None);
  }

  #[test]
  fn nested_path() {
    assert_eq!(parse("https://github.com/acme/ci/extra"), None);
  }
}
