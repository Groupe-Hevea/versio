//! The files a project covers, matched against the include and exclude patterns of its config.

use super::id::ProjectId;
use crate::errors::Result;
use glob::{MatchOptions, Pattern, PatternError};
use std::collections::HashMap;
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

  /// The first pattern that doesn't compile, if any.
  fn bad_pattern(&self) -> Option<&PatternError> {
    self.includes.iter().chain(&self.excludes).find_map(|p| p.as_ref().err())
  }

  /// The directories (each ending with `/`, or empty for the top) that every path it covers starts with: one for each
  /// include pattern. A pattern that doesn't compile gives the top, so that its error shows wherever it is reached.
  fn dirs(&self) -> Vec<&str> {
    if self.bad_pattern().is_some() {
      return vec![""];
    }
    self.includes.iter().flatten().map(|p| literal_dir(p.as_str())).collect()
  }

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

/// The directory that the literal start of `pattern` names, up to its last `/`: every path the pattern matches starts
/// with it. Empty if the pattern starts with a wildcard, or if its start has a backslash, which some platforms read as
/// a separator.
fn literal_dir(pattern: &str) -> &str {
  let literal = pattern.find(['*', '?', '[']).map_or(pattern, |wild| &pattern[.. wild]);
  match literal.rfind('/') {
    Some(_) if literal.contains('\\') => "",
    Some(slash) => &literal[..= slash],
    None => ""
  }
}

/// The coverage of all the projects of a config, indexed by the directories that their includes start with: a path is
/// only matched against the projects that may cover it, rather than against all of them.
pub struct Coverages {
  all: Vec<Coverage>,
  /// The projects (their indexes in `all`) whose include patterns start with each directory.
  by_dir: HashMap<String, Vec<usize>>
}

impl Coverages {
  pub fn new(all: Vec<Coverage>) -> Coverages {
    let mut by_dir: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, coverage) in all.iter().enumerate() {
      for dir in coverage.dirs() {
        let indexes = by_dir.entry(dir.to_string()).or_default();
        if indexes.last() != Some(&index) {
          indexes.push(index);
        }
      }
    }
    Coverages { all, by_dir }
  }

  /// Fails if a pattern of a project doesn't compile.
  pub fn check_patterns(&self) -> Result<()> {
    for coverage in &self.all {
      if let Some(e) = coverage.bad_pattern() {
        bail!("Bad pattern in project {}: {}", coverage.id, e);
      }
    }
    Ok(())
  }

  /// The projects that may cover `path`, in their order: the others don't cover it.
  pub fn candidates(&self, path: &str) -> impl Iterator<Item = &Coverage> {
    let dirs = path.match_indices('/').map(|(slash, _)| &path[..= slash]);
    let mut indexes: Vec<usize> =
      std::iter::once("").chain(dirs).filter_map(|dir| self.by_dir.get(dir)).flatten().copied().collect();
    indexes.sort_unstable();
    indexes.dedup();
    indexes.into_iter().map(|index| &self.all[index])
  }
}

#[cfg(test)]
mod test {
  use super::{Coverage, Coverages};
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

  /// The ids of the candidates for `path` among projects 1, 2... with the given includes (and no excludes).
  fn candidates(includes: &[&[&str]], path: &str) -> Vec<String> {
    let all = includes.iter().enumerate().map(|(i, inc)| {
      let strings = inc.iter().map(|p| p.to_string()).collect();
      Coverage::new(ProjectId::from_id(i as u32 + 1), strings, Vec::new())
    });
    Coverages::new(all.collect()).candidates(path).map(|c| c.id().to_string()).collect()
  }

  #[test]
  fn candidates_start_with_the_literal_dirs() {
    let includes: &[&[&str]] =
      &[&["a/b/**/*"], &["a/*.rs", "c/**/*"], &["**/*"], &["a/bc/x"], &["a/b?/*"], &["d\\e/*"], &["src/[ab]/*"]];
    assert_eq!(candidates(includes, "a/b/c/d.rs"), ["1", "2", "3", "5", "6"]);
    assert_eq!(candidates(includes, "a/bc/x"), ["2", "3", "4", "5", "6"]);
    assert_eq!(candidates(includes, "c/x"), ["2", "3", "6"]);
    assert_eq!(candidates(includes, "src/a/x"), ["3", "6", "7"]);
    assert_eq!(candidates(includes, "README.md"), ["3", "6"]);
  }

  #[test]
  fn a_bad_pattern_is_always_a_candidate() {
    assert_eq!(candidates(&[&["a/*"], &["b/*", "["]], "c/x"), ["2"]);
  }

  #[test]
  fn a_bad_pattern_fails_only_when_reached() {
    let cov = coverage(&["src/*", "[", "*"], &[]);
    assert!(cov.covers("src/a.rs").unwrap());
    assert!(cov.covers("a.rs").is_err());
  }
}
