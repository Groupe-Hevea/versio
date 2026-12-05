//! What the projects covered at past commits, read once for each distinct config.

use crate::config::{CONFIG_FILENAME, ConfigFile, Coverages, Project};
use crate::errors::Result;
use crate::git::{FromTagBuf, ObjectId, Repo};
use crate::snapshot::Files;
use std::collections::HashMap;
use std::rc::Rc;

/// The coverage of the projects at past commits. The commits that share their `.versio.yaml` share its coverage,
/// unless it has subprojects: they depend on the directories of each commit.
pub struct PastCoverage<'r> {
  repo: &'r Repo,
  by_config: HashMap<Option<ObjectId>, Rc<Coverages>>
}

impl<'r> PastCoverage<'r> {
  pub fn new(repo: &'r Repo) -> PastCoverage<'r> { PastCoverage { repo, by_config: HashMap::new() } }

  /// The coverage of each project of the config at `commit_id`.
  pub fn at(&mut self, commit_id: &str) -> Result<Rc<Coverages>> {
    let slice = self.repo.slice(FromTagBuf::new(commit_id.to_string(), false));
    let config_id = slice.blob_id(CONFIG_FILENAME)?;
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
