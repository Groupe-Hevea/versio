//! What versio reads of the projects: their config, their files and the versions in their tags, either now or at
//! the previous release.

pub mod tags;

use crate::analyze::AnnotatedMark;
use crate::config::{ConfigFile, Project, ProjectId};
use crate::errors::{Context as _, Result};
use crate::git::{FromTagBuf, Repo, Slice};
use path_slash::{PathBufExt as _, PathExt as _};
use regex::Regex;
use std::path::{Path, PathBuf};
use tags::OldTags;

/// The config of the projects, with the files and tags their versions are read from.
pub struct Snapshot<'r> {
  files: Files<'r>,
  tags: OldTags,
  config: ConfigFile
}

impl Snapshot<'_> {
  /// The projects as they are in the working tree `root`.
  pub fn current(root: PathBuf, config: ConfigFile, tags: OldTags) -> Snapshot<'static> {
    Snapshot { files: Files::Worktree(root), tags, config }
  }

  /// The projects at the previous release, as its commit and its tag annotation have them.
  pub fn previous<'r>(&self, repo: &'r Repo) -> Result<Snapshot<'r>> {
    let spec = FromTagBuf::new(self.config.prev_tag().to_string(), true);
    let files = Files::Commit(repo.slice(spec));
    let config = ConfigFile::from_files(&files)?;
    Ok(Snapshot { files, tags: self.tags.previous(), config })
  }

  pub fn config(&self) -> &ConfigFile { &self.config }
  pub fn old_tags(&self) -> &OldTags { &self.tags }

  /// The version of a project.
  pub fn version(&self, proj: &Project) -> Result<String> { proj.get_value(&self.files, &self.tags) }

  /// The version of the project `id`, if there is such a project.
  pub fn get_value(&self, id: &ProjectId) -> Result<Option<String>> {
    self.config.get_project(id).map(|proj| self.version(proj)).transpose()
  }

  pub fn annotate(&self) -> Result<Vec<AnnotatedMark>> {
    self
      .config
      .projects()
      .iter()
      .map(|p| Ok(AnnotatedMark::new(p.id().clone(), p.name().into(), self.version(p)?)))
      .collect()
  }

  pub fn check(&self) -> Result<()> {
    for project in self.config.projects() {
      project.check(&self.files, &self.tags)?;
    }
    Ok(())
  }
}

/// What the commands show of a project at a version.
pub struct ProjLine {
  pub id: ProjectId,
  pub name: String,
  pub tag_prefix: Option<String>,
  pub tag_prefix_separator: String,
  pub version: String,
  pub full_version: Option<String>,
  pub root: Option<String>
}

impl ProjLine {
  /// The line of a project, at its version in `snap`.
  pub fn from(p: &Project, snap: &Snapshot) -> Result<ProjLine> { Ok(ProjLine::from_version(p, snap.version(p)?)) }

  pub fn from_version(p: &Project, version: String) -> ProjLine {
    let id = p.id().clone();
    let name = p.name().to_string();
    let tag_prefix = p.tag_prefix().clone();
    let tag_prefix_separator = p.tag_prefix_separator().to_string();
    let full_version = p.full_version(&version);
    let root = p.root().map(str::to_string);
    ProjLine { id, name, tag_prefix, tag_prefix_separator, version, full_version, root }
  }
}

/// The files of the projects: in the working tree, or at a commit.
pub enum Files<'r> {
  Worktree(PathBuf),
  Commit(Slice<'r>)
}

impl Files<'_> {
  pub fn has_file(&self, path: &Path) -> Result<bool> {
    match self {
      Files::Worktree(root) => Ok(root.join(path).exists()),
      Files::Commit(slice) => slice.has_blob(&path.to_slash_lossy())
    }
  }

  pub fn read_file(&self, path: &Path) -> Result<String> {
    match self {
      Files::Worktree(root) => Ok(std::fs::read_to_string(root.join(path))?),
      Files::Commit(slice) => {
        let path = path.to_slash_lossy();
        let blob = slice.blob(&path)?;
        String::from_utf8(blob).with_context(|| format!("Not UTF8 content: {}", path))
      }
    }
  }

  /// The names of the entries of the directory `root` (the top if `None`) that match `regex`.
  pub fn subdirs(&self, root: Option<&str>, regex: &str) -> Result<Vec<String>> {
    match self {
      Files::Worktree(top) => {
        let filter = Regex::new(regex)?;
        let root = root.unwrap_or(".");
        top
          .join(PathBuf::from_slash(root))
          .read_dir()?
          .filter_map(|e| e.map(|e| e.file_name().into_string().ok()).transpose())
          .filter(|n| n.as_ref().map(|n| filter.is_match(n)).unwrap_or(true))
          .map(|r| r.map_err(|e| e.into()))
          .collect()
      }
      Files::Commit(slice) => slice.subdirs(root, regex)
    }
  }
}
