//! The last commit of each project, which its new tag points at when the release doesn't change its files.

use super::past_coverage::PastCoverage;
use crate::config::{ConfigFile, ProjectId};
use crate::errors::Result;
use crate::git::{FromTag, Repo};
use std::collections::BTreeMap;
use tracing::trace;

/// Find the last covering commit ID, if any, for each current project.
///
/// Only a commit needs it: it walks back from HEAD to the previous release, and reads what the projects covered at
/// each commit, until every current project has its last commit.
pub fn find_last_commits(current: &ConfigFile, repo: &Repo) -> Result<BTreeMap<ProjectId, String>> {
  let mut last_commits = BTreeMap::new();
  let mut past = PastCoverage::new(repo);
  let wanted = current.projects().len();

  for commit in repo.commits_to_head(FromTag::new(current.prev_tag(), true), false)? {
    if last_commits.len() == wanted {
      break;
    }
    let commit = commit?;
    let commit_id = commit.id();
    let prev = past.at(&commit_id)?;
    for path in commit.files()? {
      for prev_project in prev.candidates(&path) {
        let proj_id = prev_project.id();
        if current.get_project(proj_id).is_some()
          && !last_commits.contains_key(proj_id)
          && prev_project.covers(&path)?
        {
          last_commits.insert(proj_id.clone(), commit_id.clone());
        }
      }
    }
  }

  trace!("Found last commits: {:?}", last_commits);
  Ok(last_commits)
}
