//! Reading the files of the repository as they are at a given commit.

use super::types::git_time;
use super::{FromTagBuf, ObjectId, Repo};
use crate::errors::Result;
use gix::bstr::ByteSlice as _;
use jiff::Timestamp;
use tracing::trace;

impl Repo {
  pub fn slice(&self, refspec: FromTagBuf) -> Slice<'_> { Slice { repo: self, refspec } }
}

/// A view of the repository at a given commit.
#[derive(Clone)]
pub struct Slice<'r> {
  repo: &'r Repo,
  refspec: FromTagBuf
}

impl<'r> Slice<'r> {
  pub fn has_blob(&self, path: &str) -> Result<bool> { Ok(self.blob_id(path)?.is_some()) }

  /// The id of the file at `path`, if there is one.
  pub fn blob_id(&self, path: &str) -> Result<Option<ObjectId>> {
    Ok(self.entry(path)?.filter(|e| e.mode().is_blob()).map(|e| e.object_id()))
  }

  /// The content of the file at `path`.
  pub fn blob(&self, path: &str) -> Result<Vec<u8>> {
    let entry = self.entry(path)?.ok_or_else(|| bad!("No file {} at {}.", path, self.refspec.tag()))?;
    if !entry.mode().is_blob() {
      bail!("Not a file: {} at {}.", path, self.refspec.tag());
    }
    Ok(entry.object()?.detach().data)
  }

  /// Names of the entries of the directory at `path` (the root if `None`) matching `regex`.
  pub fn subdirs(&self, path: Option<&str>, regex: &str) -> Result<Vec<String>> {
    trace!("Finding git subdirs at {:?}", path);
    let regex = regex::Regex::new(regex)?;
    let tree = self.tree()?;
    let tree = match path.filter(|p| !p.is_empty()) {
      None => tree,
      Some(path) => {
        let entry = tree.lookup_entry_by_path(normalize(path))?.ok_or_else(|| bad!("No directory {}.", path))?;
        entry.object()?.try_into_tree().map_err(|_| bad!("Not a directory: {}", path))?
      }
    };
    let decoded = tree.decode()?;
    Ok(decoded.entries.iter().map(|e| e.filename.to_str_lossy().into_owned()).filter(|n| regex.is_match(n)).collect())
  }

  pub(super) fn date(&self) -> Result<Option<Timestamp>> {
    let repo = self.repo.repo()?;
    match self.repo.commit_id(self.refspec.tag()) {
      Ok(oid) => Ok(Some(git_time(repo.find_commit(oid)?.time()?)?)),
      Err(_) if self.refspec.as_from_tag().else_none() => Ok(None),
      Err(e) => Err(e)
    }
  }

  fn tree(&self) -> Result<gix::Tree<'r>> {
    let repo = self.repo.repo()?;
    let oid = self.repo.commit_id(self.refspec.tag())?;
    Ok(repo.find_commit(oid)?.tree()?)
  }

  fn entry(&self, path: &str) -> Result<Option<gix::object::tree::Entry<'r>>> {
    match self.tree() {
      Ok(tree) => Ok(tree.lookup_entry_by_path(normalize(path))?),
      Err(e) if self.refspec.as_from_tag().else_none() => {
        trace!("No tree at {}: {:#}", self.refspec, e);
        Ok(None)
      }
      Err(e) => Err(e)
    }
  }
}

/// Paths in git trees always use `/`.
fn normalize(path: &str) -> String { path.replace('\\', "/") }
