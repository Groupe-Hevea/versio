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
/// each commit, until every current project has its last commit. The plan has usually walked these commits already:
/// what they changed and covered is then read again from `repo` and `past`.
pub fn find_last_commits(
  current: &ConfigFile, repo: &Repo, past: &mut PastCoverage
) -> Result<BTreeMap<ProjectId, String>> {
  let mut last_commits = BTreeMap::new();
  let wanted = current.projects().len();

  for commit_id in repo.commit_ids_to_head(FromTag::new(current.prev_tag(), true), false)? {
    if last_commits.len() == wanted {
      break;
    }
    let commit_id = commit_id?;
    let id = commit_id.to_string();
    let prev = past.at(repo, current, &id)?;
    for path in repo.files_of(commit_id)?.iter() {
      for prev_project in prev.candidates(path) {
        let proj_id = prev_project.id();
        if current.get_project(proj_id).is_some() && !last_commits.contains_key(proj_id) && prev_project.covers(path)? {
          last_commits.insert(proj_id.clone(), id.clone());
        }
      }
    }
  }

  trace!("Found last commits: {:?}", last_commits);
  Ok(last_commits)
}
