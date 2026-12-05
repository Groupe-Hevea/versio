//! The versions of the projects found in their tags, and in the annotation of the previous release tag.

use crate::config::{Project, ProjectId};
use crate::errors::Result;
use crate::git::{FromTag, ObjectId, Repo};
use crate::version::Version;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use tracing::trace;

pub fn find_old_tags<'s, I: Iterator<Item = &'s Project>>(projects: I, prev_tag: &str, repo: &Repo) -> Result<OldTags> {
  // The tags of each project at each commit, by commit: a commit is then looked up once, not once for each project.
  let mut by_oid: HashMap<ObjectId, BTreeMap<ProjectId, Vec<String>>> = HashMap::new();
  // The projects with tags whose latest version is still to find, and what precedes the version in their tags.
  let mut stems = BTreeMap::new();
  let mut proj_ids = BTreeSet::new();

  // The repository lists (and at remote levels, fetches) all tags once; each project only filters them.
  for proj in projects {
    proj_ids.insert(proj.id().clone());
    for fnmatch in tag_fnmatches(proj) {
      trace!("Searching tags for proj {} matching \"{}\".", proj.id(), fnmatch);
      for (tag, oid) in repo.tags_matching(Some(fnmatch.as_str()))? {
        trace!("Found proj {} tag {} at {}.", proj.id(), tag, oid);
        stems.entry(proj.id().clone()).or_insert_with(|| version_stem(proj));
        by_oid.entry(oid).or_default().entry(proj.id().clone()).or_default().push(tag.to_string());
      }
    }
  }

  // Walk back from HEAD: the first tagged commit of each project holds its latest version. Stop once every project
  // with tags has one.
  let mut current = BTreeMap::new();
  for commit_oid in repo.commit_ids_to_head(FromTag::new(prev_tag, true), false)? {
    if stems.is_empty() {
      break;
    }
    let commit_oid = commit_oid?;
    let Some(by_proj) = by_oid.remove(&commit_oid) else { continue };
    for (proj_id, tags) in by_proj {
      let Some(stem) = stems.get(&proj_id) else { continue };
      let mut versions = tags_to_versions(stem, &tags);
      versions.sort_unstable_by(|a, b| b.cmp(a));
      // Only tags that look like versions without being one (`v1.2`): keep looking further back.
      if let Some(version) = versions.into_iter().next() {
        current.insert(proj_id.clone(), version.into_string());
        stems.remove(&proj_id);
      }
    }
  }

  let prev = pull_from_annotation(repo, prev_tag)?;
  fill_from_prev(&prev, &proj_ids, &mut current);

  let old_tags = OldTags::new(current, prev);
  trace!("Found old tags: {:?}", old_tags);
  Ok(old_tags)
}

fn pull_from_annotation(repo: &Repo, prev_tag: &str) -> Result<BTreeMap<ProjectId, String>> {
  match repo.annotation_of(prev_tag) {
    Some(anno) => parse_annotation(&anno),
    None => Ok(BTreeMap::new())
  }
}

/// The versions in the annotation of the previous release tag, before the signature that may follow them.
pub fn parse_annotation(anno: &str) -> Result<BTreeMap<ProjectId, String>> {
  let clip = anno.find("\n-----BEGIN PGP SIGNATURE-----").map_or(anno, |p| &anno[.. p]);
  Ok(serde_json::from_str::<PrevTagMessage>(clip)?.into_versions())
}

fn fill_from_prev(
  prev: &BTreeMap<ProjectId, String>, proj_ids: &BTreeSet<ProjectId>, current: &mut BTreeMap<ProjectId, String>
) {
  for id in proj_ids {
    if !current.contains_key(id)
      && let Some(tag) = prev.get(id)
    {
      current.insert(id.clone(), tag.clone());
    }
  }
}

/// The fnmatch patterns of a project's tags, for `Repo::tags_matching`: none if the project has no tag_prefix.
fn tag_fnmatches(proj: &Project) -> Vec<String> {
  let majors_v: Vec<String> = match proj.tag_majors() {
    Some(majors) => majors.iter().map(|major| format!("v{}.*", major)).collect(),
    None => vec!["v*".to_string()]
  };

  let sep = proj.tag_prefix_separator();
  match proj.tag_prefix().as_deref() {
    None => Vec::new(),
    Some("") => majors_v,
    Some(pref) => majors_v.into_iter().map(|major_v| format!("{}{}{}", pref, sep, major_v)).collect()
  }
}

/// What precedes the version number in the project's tags: `{prefix}{separator}v`, or `v` with an empty prefix.
fn version_stem(proj: &Project) -> String {
  match proj.tag_prefix().as_deref() {
    None | Some("") => "v".to_string(),
    Some(pref) => format!("{}{}v", pref, proj.tag_prefix_separator())
  }
}

fn tags_to_versions(stem: &str, tags: &[String]) -> Vec<Version> {
  tags.iter().filter_map(|tag| tag.strip_prefix(stem)).filter_map(|v| Version::parse(v).ok()).collect()
}

#[derive(Debug)]
pub struct OldTags {
  current: BTreeMap<ProjectId, String>,
  prev: BTreeMap<ProjectId, String>
}

impl OldTags {
  pub fn new(current: BTreeMap<ProjectId, String>, prev: BTreeMap<ProjectId, String>) -> OldTags {
    OldTags { current, prev }
  }

  pub fn latest(&self, proj: &ProjectId) -> Option<&String> { self.current.get(proj) }
  pub fn current(&self) -> &BTreeMap<ProjectId, String> { &self.current }

  /// The versions at the previous release, from its tag annotation.
  pub fn previous(&self) -> OldTags { OldTags::new(self.prev.clone(), BTreeMap::new()) }
}

/// The annotation of the previous release tag: the version of each project at that release.
#[derive(Deserialize, Serialize, Default)]
pub struct PrevTagMessage {
  versions: BTreeMap<ProjectId, String>
}

impl PrevTagMessage {
  pub fn new(versions: BTreeMap<ProjectId, String>) -> PrevTagMessage { PrevTagMessage { versions } }
  pub fn into_versions(self) -> BTreeMap<ProjectId, String> { self.versions }
}

#[cfg(test)]
mod test {
  use super::tags_to_versions;
  use crate::version::Version;

  #[test]
  fn versions_from_tags() {
    let tags: Vec<String> = ["alpha--v1.2.3", "alpha--v1.2", "alpha--v2.0.0-rc", "beta--v9.9.9", "alpha--v1.10.0"]
      .iter()
      .map(|t| t.to_string())
      .collect();
    let versions = |stem, tags: &[String]| -> Vec<String> {
      tags_to_versions(stem, tags).into_iter().map(Version::into_string).collect()
    };
    assert_eq!(versions("alpha--v", &tags), vec!["1.2.3", "1.10.0"]);
    assert_eq!(versions("v", &["v0.1.0".to_string(), "x0.1.0".to_string()]), vec!["0.1.0"]);
  }
}
