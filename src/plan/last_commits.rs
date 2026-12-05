//! The last commit of each project, which its new tag points at when the release doesn't change its files.

use crate::config::{ConfigFile, Coverage, Project, ProjectId};
use crate::errors::Result;
use crate::git::{FromTag, FromTagBuf, Repo};
use crate::github::line_commits_head;
use std::collections::BTreeMap;
use tracing::trace;

/// Find the last covering commit ID, if any, for each current project.
pub fn find_last_commits(current: &ConfigFile, repo: &Repo) -> Result<BTreeMap<ProjectId, String>> {
  let mut last_commits = BTreeMap::new();

  // Consider the in-line commits to determine the last commit (if any) for each project.
  for commit in line_commits_head(repo, FromTag::new(current.prev_tag(), true))? {
    let commit_id = commit.id().to_string();
    let prev = ConfigFile::from_slice(repo.slice(FromTagBuf::new(commit_id.clone(), false)))?;
    let prev: Vec<Coverage> = prev.projects().iter().map(Project::coverage).collect();
    for path in commit.files() {
      for prev_project in &prev {
        let proj_id = prev_project.id();
        if current.get_project(proj_id).is_some() && prev_project.covers(path)? && !last_commits.contains_key(proj_id) {
          last_commits.insert(proj_id.clone(), commit_id.clone());
        }
      }
    }
  }

  trace!("Found last commits: {:?}", last_commits);
  Ok(last_commits)
}
