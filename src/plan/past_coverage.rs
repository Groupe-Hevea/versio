//! What the projects covered at past commits, read once for each distinct config.

use crate::config::{CONFIG_FILENAME, ConfigFile, Coverages, Project};
use crate::errors::Result;
use crate::git::{FromTagBuf, ObjectId, Repo};
use crate::snapshot::Files;
use std::collections::HashMap;
use std::rc::Rc;

/// The coverage of the projects at past commits, kept for each commit, as planning and finding the last commits of
/// the projects both ask for them. The commits that share their `.versio.yaml` share its coverage, unless it has
/// subprojects: they depend on the directories of each commit.
#[derive(Default)]
pub struct PastCoverage {
  by_config: HashMap<Option<ObjectId>, Rc<Coverages>>,
  by_commit: HashMap<String, Rc<Coverages>>,
  /// The config of commits not read yet, known from a child that didn't change it: the walks go from child to parent.
  config_of: HashMap<ObjectId, Option<ObjectId>>
}

impl PastCoverage {
  /// The coverage of each project of the config at `commit_id`.
  pub fn at(&mut self, repo: &Repo, commit_id: &str) -> Result<Rc<Coverages>> {
    if let Some(coverage) = self.by_commit.get(commit_id) {
      return Ok(coverage.clone());
    }
    let coverage = self.read(repo, commit_id)?;
    self.by_commit.insert(commit_id.to_string(), coverage.clone());
    Ok(coverage)
  }

  fn read(&mut self, repo: &Repo, commit_id: &str) -> Result<Rc<Coverages>> {
    let slice = repo.slice(FromTagBuf::new(commit_id.to_string(), false));
    let oid = ObjectId::from_hex(commit_id.as_bytes())?;
    let config_id = match self.config_of.remove(&oid) {
      Some(config_id) => config_id,
      None => slice.blob_id(CONFIG_FILENAME)?
    };
    // A commit that changed no file named so has the config of its parent.
    let (parent, files) = repo.changes_of(oid)?;
    if let Some(parent) = parent
      && !files.iter().any(|file| file == CONFIG_FILENAME)
    {
      self.config_of.insert(parent, config_id);
    }
    if let Some(coverage) = self.by_config.get(&config_id) {
      return Ok(coverage.clone());
    }

    let files = Files::Commit(slice);
    let config = ConfigFile::unexpanded(&files)?;
    let shared = !config.has_subs();
    let coverage = Rc::new(Coverages::new(config.expand(&files)?.projects().iter().map(Project::coverage).collect()));
    if shared {
      self.by_config.insert(config_id, coverage.clone());
    }
    Ok(coverage)
  }
}
