//! Plain data types describing commits, pull requests and refs: they don't depend on any git library.

use crate::errors::Result;
use gix::ObjectId;
use jiff::Timestamp;
use regex::Regex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::fmt;
use std::rc::Rc;
use std::sync::LazyLock;

/// A git commit-ish (hash, branch, tag, ...) to walk "from" (a.k.a. "hide"), which may be allowed to not exist.
#[derive(Clone)]
pub struct FromTag<'a> {
  tag: &'a str,
  else_none: bool
}

impl<'a> FromTag<'a> {
  pub fn new(tag: &'a str, else_none: bool) -> FromTag<'a> { FromTag { tag, else_none } }
  pub fn tag(&self) -> &'a str { self.tag }
  pub(super) fn else_none(&self) -> bool { self.else_none }
}

impl<'a> From<&'a str> for FromTag<'a> {
  fn from(a: &'a str) -> FromTag<'a> { FromTag::new(a, false) }
}

impl fmt::Display for FromTag<'_> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "[from {}{}]", self.tag, if self.else_none { " (else none)" } else { "" })
  }
}

#[derive(Clone)]
pub struct FromTagBuf {
  tag: String,
  else_none: bool
}

impl FromTagBuf {
  pub fn new(tag: String, else_none: bool) -> FromTagBuf { FromTagBuf { tag, else_none } }
  pub fn as_from_tag(&self) -> FromTag<'_> { FromTag::new(&self.tag, self.else_none) }
  pub fn tag(&self) -> &str { &self.tag }
}

impl fmt::Display for FromTagBuf {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { self.as_from_tag().fmt(f) }
}

#[derive(Clone)]
pub struct GithubInfo {
  /// The web address of GitHub, such as `https://github.com`.
  server: String,
  owner_name: String,
  repo_name: String,
  token: Option<String>
}

impl GithubInfo {
  pub fn new(server: String, owner_name: String, repo_name: String, token: Option<String>) -> GithubInfo {
    GithubInfo { server, owner_name, repo_name, token }
  }

  pub fn server(&self) -> &str { &self.server }
  /// The web address of the repository.
  pub fn repo_url(&self) -> String { format!("{}/{}/{}", self.server, self.owner_name, self.repo_name) }

  pub fn owner_name(&self) -> &str { &self.owner_name }
  pub fn repo_name(&self) -> &str { &self.repo_name }
  pub fn token(&self) -> &Option<String> { &self.token }
}

#[derive(Deserialize, Default)]
pub struct Auth {
  github_token: Option<String>
}

impl Auth {
  pub fn new(github_token: Option<String>) -> Auth { Auth { github_token } }
  pub fn github_token(&self) -> &Option<String> { &self.github_token }
  pub fn set_github_token(&mut self, token: Option<String>) { self.github_token = token; }
}

/// Never print the token itself.
impl fmt::Debug for Auth {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    f.debug_struct("Auth").field("github_token", &self.github_token.as_ref().map(|_| "<redacted>")).finish()
  }
}

#[derive(Clone)]
pub struct CommitInfoBuf {
  id: String,
  summary: String,
  message: String,
  kind: String,
  files: Rc<[String]>,
  time: Timestamp
}

impl PartialEq for CommitInfoBuf {
  fn eq(&self, other: &CommitInfoBuf) -> bool { self.id == other.id }
}

impl Eq for CommitInfoBuf {}

impl PartialOrd for CommitInfoBuf {
  fn partial_cmp(&self, other: &CommitInfoBuf) -> Option<Ordering> { Some(self.cmp(other)) }
}

/// Chronological, with the id breaking ties: two distinct commits made in the same second stay distinct.
impl Ord for CommitInfoBuf {
  fn cmp(&self, other: &CommitInfoBuf) -> Ordering {
    if self.id == other.id { Ordering::Equal } else { self.time.cmp(&other.time).then_with(|| self.id.cmp(&other.id)) }
  }
}

impl CommitInfoBuf {
  pub fn new(
    id: String, kind: String, summary: String, message: String, files: Rc<[String]>, time: Timestamp
  ) -> CommitInfoBuf {
    CommitInfoBuf { id, summary, message, kind, files, time }
  }

  /// A placeholder for a commit we know only by its id.
  pub fn guess(id: String) -> CommitInfoBuf {
    CommitInfoBuf::new(id, "-".into(), "-".into(), "".into(), Rc::from([]), Timestamp::now())
  }

  pub fn id(&self) -> &str { &self.id }
  pub fn summary(&self) -> &str { &self.summary }
  pub fn message(&self) -> &str { &self.message }
  pub fn kind(&self) -> &str { &self.kind }
  pub fn files(&self) -> &[String] { &self.files }
}

pub struct FullPr {
  number: u32,
  title: String,
  head_ref: String,
  head_oid: Option<ObjectId>,
  /// Where the pull request starts, as a revision spec: a commit id, or the previous release tag for "PR zero".
  base: FromTagBuf,
  /// The commit `base` points at, if any.
  base_commit: Option<ObjectId>,
  base_time: Timestamp,
  commits: Vec<CommitInfoBuf>,
  /// The ids of `commits`, to tell at once whether the pull request has a commit.
  commit_ids: HashSet<String>,
  /// The commits left out of the pull request, in the order they were found, and as a set.
  excludes: Vec<String>,
  exclude_ids: HashSet<String>,
  discovery_order: usize
}

impl FullPr {
  #[allow(clippy::too_many_arguments)]
  pub fn new(
    number: u32, title: String, head_ref: String, head_oid: Option<ObjectId>, base: FromTagBuf,
    base_commit: Option<ObjectId>, base_time: Timestamp, commits: Vec<CommitInfoBuf>, discovery_order: usize
  ) -> FullPr {
    let commit_ids = commits.iter().map(|c| c.id().to_string()).collect();
    FullPr {
      number,
      title,
      head_ref,
      head_oid,
      base,
      base_commit,
      base_time,
      commits,
      commit_ids,
      excludes: Vec::new(),
      exclude_ids: HashSet::new(),
      discovery_order
    }
  }

  pub fn number(&self) -> u32 { self.number }
  pub fn title(&self) -> &str { &self.title }
  pub fn head_ref(&self) -> &str { &self.head_ref }
  pub fn head_oid(&self) -> &Option<ObjectId> { &self.head_oid }
  pub fn base(&self) -> FromTag<'_> { self.base.as_from_tag() }
  pub fn commits(&self) -> &[CommitInfoBuf] { &self.commits }
  pub fn excludes(&self) -> &[String] { &self.excludes }
  pub fn best_guess(&self) -> bool { self.head_oid.is_none() }
  pub fn has_exclude(&self, oid: &str) -> bool { self.exclude_ids.contains(oid) }
  pub fn discovery_order(&self) -> usize { self.discovery_order }

  pub fn included_commits(&self) -> impl Iterator<Item = &CommitInfoBuf> + '_ {
    self.commits.iter().filter(move |c| !self.has_exclude(c.id()))
  }

  pub fn span(&self) -> Option<Span> {
    self.head_oid.map(|hoid| Span::new(self.number, hoid, self.base_time, self.base_commit))
  }

  pub fn add_commit(&mut self, data: CommitInfoBuf) {
    if self.commit_ids.insert(data.id().to_string()) {
      self.commits.push(data)
    }
  }

  pub fn add_exclude(&mut self, commit_oid: &str) {
    if self.exclude_ids.insert(commit_oid.to_string()) {
      self.excludes.push(commit_oid.to_string());
    }
  }

  pub fn contains(&self, commit_oid: &str) -> bool { self.commit_ids.contains(commit_oid) }
}

#[derive(Clone)]
pub struct Span {
  number: u32,
  end: ObjectId,
  since: Timestamp,
  /// The commit the span starts from, excluded with all its ancestors; none if its start doesn't exist (yet).
  begin: Option<ObjectId>
}

impl Span {
  fn new(number: u32, end: ObjectId, since: Timestamp, begin: Option<ObjectId>) -> Span {
    Span { number, end, since, begin }
  }

  /// The same span, up to `end` instead.
  pub fn ending_at(self, end: ObjectId) -> Span { Span { end, ..self } }

  pub fn number(&self) -> u32 { self.number }
  pub fn end(&self) -> ObjectId { self.end }
  pub fn begin(&self) -> Option<ObjectId> { self.begin }
  pub fn since(&self) -> &Timestamp { &self.since }
}

/// The epoch, for spans with no known start.
pub(super) fn epoch() -> Timestamp { Timestamp::UNIX_EPOCH }

/// Converts a git timestamp to an instant.
pub(super) fn git_time(time: gix::date::Time) -> Result<Timestamp> {
  Timestamp::from_second(time.seconds).map_err(|e| bad!("Invalid commit time {}: {}", time.seconds, e))
}

static BREAKING: LazyLock<Regex> = LazyLock::new(|| {
  Regex::new("^(?s).*?\\r?\\n\\r?\\n((BREAKING CHANGE|BREAKING-CHANGE):|.*\n(BREAKING CHANGE|BREAKING-CHANGE):)")
    .expect("valid regex")
});

/// Finds a conventional commit "type" from a commit message.
///
/// The type can be one of the special characters "-" (no type found) or "!" ("BREAKING CHANGE:" or
/// "BREAKING-CHANGE:" starting footer, or "!" after type/scope). The messages that git writes have one too: `Revert
/// "feat: x"` is a "revert", and `Reapply "feat: x"` a "feat".
pub(crate) fn extract_kind(message: &str) -> String {
  if BREAKING.is_match(message) {
    return "!".into();
  }

  let mut message = message;
  while let Some(reapplied) = message.strip_prefix("Reapply \"") {
    message = reapplied;
  }
  if message.starts_with("Revert \"") {
    return "revert".into();
  }

  match message.char_indices().find(|(_, c)| *c == ':' || *c == '\n') {
    Some((i, ':')) => {
      let kind = message[.. i].trim();
      let kind = match kind.find('(') {
        Some(paren) if !kind.ends_with('!') => kind[.. paren].trim(),
        _ => kind
      };
      if kind.ends_with('!') { "!".into() } else { kind.to_lowercase() }
    }
    _ => "-".to_string()
  }
}

// The message and identity of the commits of a release. (Not a doc comment, which would end up in the JSON schema.)
#[derive(Serialize, Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct CommitConfig {
  #[serde(default = "CommitConfig::default_message")]
  message: String,
  #[serde(default = "CommitConfig::default_author")]
  author: String,
  #[serde(default = "CommitConfig::default_email")]
  email: String
}

impl CommitConfig {
  pub fn message(&self) -> &str { &self.message }
  pub fn author(&self) -> &str { &self.author }
  pub fn email(&self) -> &str { &self.email }

  fn default_message() -> String { "build(deploy): Versio update versions".into() }
  fn default_author() -> String { "Versio".into() }
  fn default_email() -> String { "noreply@versio.invalid".into() }
}

impl Default for CommitConfig {
  fn default() -> Self {
    Self {
      message: CommitConfig::default_message(),
      author: CommitConfig::default_author(),
      email: CommitConfig::default_email()
    }
  }
}

#[cfg(test)]
mod test {
  use super::extract_kind;

  #[test]
  fn test_kind_simple() {
    assert_eq!(&extract_kind("thing: this is thing"), "thing");
  }

  #[test]
  fn test_kind_bang() {
    assert_eq!(&extract_kind("thing! : this is thing"), "!");
  }

  #[test]
  fn test_kind_paren() {
    assert_eq!(&extract_kind("thing(scope): this is thing"), "thing");
  }

  #[test]
  fn test_kind_complex() {
    assert_eq!(&extract_kind("thing(scope)!: this is thing"), "!");
  }

  #[test]
  fn test_kind_backwards() {
    assert_eq!(&extract_kind("thing!(scope): this is thing"), "!");
  }

  #[test]
  fn test_kind_breaking() {
    assert_eq!(&extract_kind("thing(scope): this is thing\n\nbody\n\nBREAKING CHANGE: yup"), "!");
  }

  #[test]
  fn test_kind_breaking_no_body() {
    assert_eq!(&extract_kind("thing(scope): this is thing\n\nBREAKING CHANGE: yup"), "!");
  }

  #[test]
  fn test_kind_breaking_later() {
    assert_eq!(&extract_kind("thing(scope): this is thing\n\nbody\n\nfoot: 1\nBREAKING CHANGE: yup"), "!");
  }

  #[test]
  fn test_kind_breaking_both() {
    assert_eq!(&extract_kind("thing(scope)!: this is thing\n\nbody\n\nBREAKING CHANGE: yup"), "!");
  }

  #[test]
  fn test_kind_breaking_dash() {
    assert_eq!(&extract_kind("thing(scope): this is thing\n\nbody\n\nBREAKING-CHANGE: yup"), "!");
  }

  #[test]
  fn test_kind_breaking_crlf() {
    assert_eq!(&extract_kind("fix: this is thing\r\n\r\nBREAKING CHANGE: yup"), "!");
    assert_eq!(&extract_kind("fix: this is thing\r\n\r\nbody\r\n\r\nfoot: 1\r\nBREAKING-CHANGE: yup\r\n"), "!");
    assert_eq!(&extract_kind("fix: this is thing\r\nBREAKING CHANGE: not a footer"), "fix");
  }

  #[test]
  fn test_kind_git_revert() {
    assert_eq!(&extract_kind("Revert \"feat(scope)!: this is thing\"\n\nThis reverts commit 1234."), "revert");
    assert_eq!(&extract_kind("Revert \"unconventional\""), "revert");
    assert_eq!(&extract_kind("Reapply \"feat: this is thing\"\n\nThis reverts commit 1234."), "feat");
    assert_eq!(&extract_kind("Reapply \"Reapply \"fix(a): this is thing\"\""), "fix");
    assert_eq!(&extract_kind("revert: feat: this is thing"), "revert");
    assert_eq!(&extract_kind("Revert that thing"), "-");
  }

  #[test]
  fn test_empty() {
    assert_eq!(&extract_kind(""), "-");
  }

  #[test]
  fn test_unconventional() {
    assert_eq!(&extract_kind("-"), "-");
  }

  #[test]
  fn test_uncertain() {
    assert_eq!(&extract_kind("ENG-123: I forgot to conventinal commit"), "eng-123");
  }
}
