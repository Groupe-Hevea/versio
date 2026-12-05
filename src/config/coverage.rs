//! The files a project covers, matched against the include and exclude patterns of its config.

use super::id::ProjectId;
use crate::errors::Result;
use glob::{MatchOptions, Pattern, PatternError};
use tracing::trace;

/// The patterns of a project, compiled once to match many paths. A pattern that doesn't compile only fails the
/// match when it is reached.
pub struct Coverage {
  id: ProjectId,
  includes: Vec<std::result::Result<Pattern, PatternError>>,
  excludes: Vec<std::result::Result<Pattern, PatternError>>
}

impl Coverage {
  pub(super) fn new(id: ProjectId, includes: Vec<String>, excludes: Vec<String>) -> Coverage {
    let compile = |patterns: Vec<String>| patterns.iter().map(|p| Pattern::new(p)).collect();
    Coverage { id, includes: compile(includes), excludes: compile(excludes) }
  }

  pub fn id(&self) -> &ProjectId { &self.id }

  /// Whether the project covers `path`: one of its includes matches it, and none of its excludes.
  pub fn covers(&self, path: &str) -> Result<bool> {
    if self.any_matches(&self.excludes, "exclude", path)? {
      return Ok(false);
    }
    self.any_matches(&self.includes, "include", path)
  }

  fn any_matches(
    &self, patterns: &[std::result::Result<Pattern, PatternError>], kind: &str, path: &str
  ) -> Result<bool> {
    for pattern in patterns {
      let pattern = pattern.as_ref().map_err(|e| PatternError { pos: e.pos, msg: e.msg })?;
      let result = pattern.matches_with(path, match_opts());
      trace!("{} {} match {} vs {}: {}", kind, self.id, pattern.as_str(), path, result);
      if result {
        return Ok(true);
      }
    }
    Ok(false)
  }
}

pub(super) fn match_opts() -> MatchOptions { MatchOptions { require_literal_separator: true, ..Default::default() } }

#[cfg(test)]
mod test {
  use super::Coverage;
  use crate::config::ProjectId;

  fn coverage(includes: &[&str], excludes: &[&str]) -> Coverage {
    let strings = |patterns: &[&str]| patterns.iter().map(|p| p.to_string()).collect();
    Coverage::new(ProjectId::from_id(1), strings(includes), strings(excludes))
  }

  #[test]
  fn excludes_win() {
    let cov = coverage(&["src/**/*"], &["src/gen/*"]);
    assert!(cov.covers("src/a/b.rs").unwrap());
    assert!(!cov.covers("src/gen/b.rs").unwrap());
    assert!(!cov.covers("README.md").unwrap());
  }

  #[test]
  fn a_bad_pattern_fails_only_when_reached() {
    let cov = coverage(&["src/*", "[", "*"], &[]);
    assert!(cov.covers("src/a.rs").unwrap());
    assert!(cov.covers("a.rs").is_err());
  }
}
