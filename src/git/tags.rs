//! Tags: listing and matching them, and reading them as the remote has them.

use super::fetch::fetch;
use super::{GitVcsLevel, ObjectId, Repo, peel_to_commit_id};
use crate::errors::{Context as _, Result};
use gix::bstr::ByteSlice as _;
use tracing::trace;

impl Repo {
  /// The tags matching the fnmatch-style `pattern` (where `*` also matches `/`), sorted, each with the commit it
  /// points at.
  pub fn tags_matching(&self, pattern: Option<&str>) -> Result<Vec<(String, ObjectId)>> {
    let Some((repo, _)) = self.repo_and_root() else { return Ok(Vec::new()) };
    self.fetch_tags()?;

    let mut cache = self.tags.borrow_mut();
    let all = match cache.as_ref() {
      Some(all) => all,
      None => cache.insert(self.list_tags(repo)?)
    };
    matching(all, pattern)
  }

  /// At the remote levels, fetches all tags, once. A command that writes fetches them over the local tags: it builds
  /// on them, and pushes its own tags against where the remote had them (see `publish`). A command that only reads leaves the local tags
  /// alone: it fetches the remote's apart, and reads them in place of the local ones of the same names.
  pub(super) fn fetch_tags(&self) -> Result<()> {
    let GitVcsLevel::Remote { repo, remote_name, .. } = &self.vcs else { return Ok(()) };
    if *self.fetched_tags.borrow() {
      return Ok(());
    }
    if self.writes {
      let outcome = fetch(repo, remote_name, &["+refs/tags/*:refs/tags/*"]).context("Can't fetch all tags")?;
      let mappings = outcome.map(|outcome| outcome.ref_map.mappings).unwrap_or_default();
      let published = mappings.iter().filter_map(|m| {
        let name = m.remote.as_name()?.to_str().ok()?.strip_prefix("refs/tags/")?;
        Some((name.to_string(), m.remote.as_id()?.to_owned()))
      });
      *self.published_tags.borrow_mut() = published.collect();
    } else {
      let prefix = remote_tags_prefix(remote_name);
      let outcome =
        fetch(repo, remote_name, &[&format!("+refs/tags/*:{}*", prefix)]).context("Can't fetch all tags")?;
      // Only the tags that the remote has now: the refs left from an earlier fetch may be stale.
      let mappings = outcome.map(|outcome| outcome.ref_map.mappings).unwrap_or_default();
      let names = mappings.iter().filter_map(|m| m.local.as_ref()?.to_str().ok()?.strip_prefix(&prefix));
      *self.remote_tags.borrow_mut() = names.map(str::to_string).collect();
    }
    *self.fetched_tags.borrow_mut() = true;
    self.tags.borrow_mut().take();
    Ok(())
  }

  /// All tags, sorted, with the commit each points at: those of the remote in place of the local ones, if fetched apart.
  fn list_tags(&self, repo: &gix::Repository) -> Result<Vec<(String, ObjectId)>> {
    let remote_tags = self.remote_tags.borrow();
    let mut tags = list_refs(repo, "refs/tags/")?;
    if let GitVcsLevel::Remote { remote_name, .. } = &self.vcs
      && !remote_tags.is_empty()
    {
      tags.retain(|(name, _)| !remote_tags.contains(name));
      let remote = list_refs(repo, &remote_tags_prefix(remote_name))?;
      tags.extend(remote.into_iter().filter(|(name, _)| remote_tags.contains(name)));
      tags.sort();
    }
    Ok(tags)
  }

  /// The ref of the tag `tag`: the one fetched apart from the remote, if any, or else the local one.
  fn tag_ref(&self, tag: &str) -> String {
    match &self.vcs {
      GitVcsLevel::Remote { remote_name, .. } if self.remote_tags.borrow().contains(tag) => {
        format!("{}{}", remote_tags_prefix(remote_name), tag)
      }
      _ => tag_refname(tag)
    }
  }

  /// The commit that `spec` (any revision) points at; a tag is read as `tag_ref` says.
  pub(super) fn commit_id(&self, spec: &str) -> Result<ObjectId> {
    let repo = self.repo()?;
    self.fetch_tags()?;
    if self.remote_tags.borrow().contains(spec) {
      return peel_to_commit_id(repo, &self.tag_ref(spec));
    }
    peel_to_commit_id(repo, spec)
  }

  pub fn annotation_of(&self, tag: &str) -> Option<String> {
    let repo = self.repo().ok()?;
    self.fetch_tags().ok()?;
    let reference = repo.try_find_reference(self.tag_ref(tag).as_str()).ok()??;
    let tag = reference.id().object().ok()?.try_into_tag().ok()?;
    let message = tag.decode().ok()?.message.to_str_lossy().into_owned();
    Some(message)
  }
}

/// The tags of `all`, sorted by name, that match `pattern`. Those it may match start with its literal start, so they
/// are together: only they are matched.
fn matching(all: &[(String, ObjectId)], pattern: Option<&str>) -> Result<Vec<(String, ObjectId)>> {
  let compiled = pattern.map(glob::Pattern::new).transpose()?;
  let literal = pattern.map_or("", |p| p.find(['*', '?', '[']).map_or(p, |wild| &p[.. wild]));
  let first = all.partition_point(|(name, _)| name.as_str() < literal);
  let candidates = all[first ..].iter().take_while(|(name, _)| name.starts_with(literal));
  Ok(candidates.filter(|(name, _)| compiled.as_ref().is_none_or(|p| p.matches(name))).cloned().collect())
}

/// The full name of the local tag `tag`.
pub(super) fn tag_refname(tag: &str) -> String { format!("refs/tags/{}", tag) }

/// Where a command that only reads fetches the tags of `remote`, apart from the local tags.
fn remote_tags_prefix(remote: &str) -> String { format!("refs/versio/tags/{}/", remote) }

/// The tags under `prefix`, sorted by their names without it, with the commit each points at.
fn list_refs(repo: &gix::Repository, prefix: &str) -> Result<Vec<(String, ObjectId)>> {
  let platform = repo.references()?;
  let mut tags = Vec::new();
  for reference in platform.prefixed(prefix)? {
    let mut reference = reference.map_err(|e| bad!("Can't read tag: {}", e))?;
    let full = reference.name().as_bstr().to_str_lossy().into_owned();
    let name = full.strip_prefix(prefix).unwrap_or(&full).to_string();
    match reference.peel_to_commit() {
      Ok(commit) => tags.push((name, commit.id)),
      Err(e) => trace!("Ignoring tag {}, which isn't on a commit: {:#}", name, e)
    }
  }
  tags.sort();
  Ok(tags)
}

#[cfg(test)]
mod test {
  use super::matching;
  use gix::ObjectId;

  /// Only the tags that start with the literal start of a pattern are matched: the same as matching them all.
  #[test]
  fn matching_only_reads_the_literal_start() {
    let mut all: Vec<(String, ObjectId)> =
      ["a-v1", "a-v2.0", "a-v10", "ab-v1", "b-v1", "a/b-v1", "a[x", "v1.2", "v2.0"]
        .iter()
        .map(|name| (name.to_string(), ObjectId::null(gix::hash::Kind::Sha1)))
        .collect();
    all.sort();
    let names = |pattern| -> Vec<String> { matching(&all, pattern).unwrap().into_iter().map(|(n, _)| n).collect() };
    for pattern in ["a-v*", "a-v1*", "*-v1", "a?v1", "a*", "a/*", "v*", "v2.*", "[ab]-v1", "a-v1", "c*", ""] {
      let all_matched: Vec<String> =
        all.iter().map(|(n, _)| n.clone()).filter(|n| glob::Pattern::new(pattern).unwrap().matches(n)).collect();
      assert_eq!(names(Some(pattern)), all_matched, "{}", pattern);
    }
    assert_eq!(names(None).len(), all.len());
    assert_eq!(names(Some("a-v*")), ["a-v1", "a-v10", "a-v2.0"]);
  }
}
