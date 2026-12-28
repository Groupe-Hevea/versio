//! The configuration of the projects: reading, validating and expanding `.versio.yaml`.

mod coverage;
mod hooks;
mod id;
mod location;
mod project;
mod sizes;
mod string_or;

pub use coverage::Coverages;
pub use hooks::HookSet;
pub use id::{Ident, ProjectId};
pub use project::{Depends, Project};

use crate::errors::Result;
use crate::git::CommitConfig;
use crate::snapshot::Files;
use crate::version::Size;
use path_slash::PathBufExt as _;
use schemars::JsonSchema;
use serde::Deserialize;
use sizes::{deser_sizes, insert_angular, schema_sizes};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::iter::once;
use std::path::{Path, PathBuf};

pub const CONFIG_FILENAME: &str = ".versio.yaml";

/// The closest directory from `path` up that holds a config.
pub fn find_root(path: &Path) -> Result<PathBuf> {
  if path.join(CONFIG_FILENAME).exists() {
    return Ok(path.to_path_buf());
  }
  // The parents of a relative path such as "." are only its own components: walk those of the absolute one.
  let path = path.canonicalize()?;
  let root = path.ancestors().skip(1).find(|dir| dir.join(CONFIG_FILENAME).exists());
  root.map(Path::to_path_buf).ok_or_else(|| bad!("Not found in path: {}", CONFIG_FILENAME))
}

/// The path of `rel` under `root` (the top if `None`), both slash-separated as the config writes them.
fn rooted(root: Option<&str>, rel: &str) -> PathBuf {
  let path = match root {
    Some(root) => PathBuf::from_slash(root).join(PathBuf::from_slash(rel)),
    None => PathBuf::from_slash(rel)
  };
  PathBuf::from_slash(normalized(&path.to_slash_lossy()))
}

/// The slash-separated `path` (or pattern) as git writes it, without `.` nor `..`. A `..` that leads out of the top, or
/// that follows a `**`, stays: no file of the repository has such a path.
pub(crate) fn normalized(path: &str) -> String {
  let mut parts: Vec<&str> = Vec::new();
  for part in path.split('/') {
    match part {
      "" | "." => {}
      ".." if parts.last().is_some_and(|last| !matches!(*last, ".." | "**")) => {
        parts.pop();
      }
      _ => parts.push(part)
    }
  }
  let top = if path.starts_with('/') { "/" } else { "" };
  format!("{}{}", top, parts.join("/"))
}

/// Whether a `normalized` path leads out of the repository.
fn is_outside(path: &str) -> bool { path.starts_with('/') || path.split('/').any(|part| part == "..") }

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConfigFile {
  #[serde(default)]
  options: Options,

  #[serde(default)]
  projects: Vec<Project>,

  #[serde(default)]
  commit: CommitConfig,

  #[serde(deserialize_with = "deser_sizes", default = "default_sizes")]
  #[schemars(schema_with = "schema_sizes", default)]
  sizes: HashMap<String, Size>,

  /// The index of each project in `projects`, by id.
  #[serde(skip)]
  #[schemars(skip)]
  by_id: HashMap<ProjectId, usize>
}

/// As derived, without the index of the projects.
impl fmt::Debug for ConfigFile {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    f.debug_struct("ConfigFile")
      .field("options", &self.options)
      .field("projects", &self.projects)
      .field("commit", &self.commit)
      .field("sizes", &self.sizes)
      .finish()
  }
}

/// The sizes of a config without a `sizes` section: the angular ones, and any other type fails.
fn default_sizes() -> HashMap<String, Size> {
  let mut sizes = HashMap::new();
  insert_angular(&mut sizes);
  sizes.insert("*".into(), Size::Fail);
  sizes
}

impl Default for ConfigFile {
  fn default() -> ConfigFile {
    ConfigFile {
      options: Default::default(),
      projects: Default::default(),
      commit: Default::default(),
      sizes: default_sizes(),
      by_id: Default::default()
    }
  }
}

impl ConfigFile {
  pub fn from_files(files: &Files) -> Result<ConfigFile> { ConfigFile::unexpanded(files)?.expand(files) }

  /// The config as written in `files`, before the expansion of its subprojects.
  pub fn unexpanded(files: &Files) -> Result<ConfigFile> {
    if !files.has_file(CONFIG_FILENAME.as_ref())? {
      return Ok(Default::default());
    }
    ConfigFile::read(&files.read_file(CONFIG_FILENAME.as_ref())?)
  }

  /// The current config, in the working tree `p`: unlike the configs of past commits, its dependencies must hold.
  pub fn from_dir<P: AsRef<Path>>(p: P) -> Result<ConfigFile> {
    let config = ConfigFile::from_files(&Files::Worktree(p.as_ref().to_path_buf()))?;
    config.check_depends()?;
    Ok(config)
  }

  pub(crate) fn read(data: &str) -> Result<ConfigFile> {
    // A quoted number or boolean, such as `use_angular: "true"`, is read as if it had no quotes.
    let options = serde_saphyr::options! { coerce_quoted_scalars: true };
    let mut file: ConfigFile = serde_saphyr::from_str_with_options(data, options)?;
    file.projects.iter_mut().for_each(Project::normalize_root);
    file.validate()?;
    Ok(file.indexed())
  }

  /// Expands each project with subprojects into one project per major version directory in `files`.
  pub fn expand(self, files: &Files) -> Result<ConfigFile> {
    let mut projects = Vec::new();
    for project in self.projects {
      projects.extend(project.expand(files)?);
    }

    Ok(ConfigFile { projects, ..self }.indexed())
  }

  /// Indexes the projects by id: the first of each id, if several share it.
  fn indexed(mut self) -> ConfigFile {
    self.by_id.clear();
    for (index, project) in self.projects.iter().enumerate() {
      self.by_id.entry(project.id().clone()).or_insert(index);
    }
    self
  }

  /// Whether the expansion of the config depends on the directories of its files.
  pub fn has_subs(&self) -> bool { self.projects.iter().any(|p| p.subs.is_some()) }

  pub fn prev_tag(&self) -> &str { self.options.prev_tag() }
  pub fn projects(&self) -> &[Project] { &self.projects }
  pub fn get_project(&self, id: &ProjectId) -> Option<&Project> {
    self.by_id.get(id).map(|&index| &self.projects[index])
  }

  /// The project `id`, which must exist.
  pub fn project(&self, id: &ProjectId) -> Result<&Project> {
    self.get_project(id).ok_or_else(|| bad!("No such project {}.", id))
  }

  /// The size of a change of type `kind`: the one configured for it, or for `*`.
  pub fn size_of(&self, kind: &str) -> Result<Size> {
    let kind = kind.trim();
    self.sizes.get(kind).or_else(|| self.sizes.get("*")).copied().ok_or_else(|| bad!("Unknown kind \"{}\".", kind))
  }
  pub fn branch(&self) -> &Option<String> { self.options.branch() }

  /// The id of the project that `ident` names. An id is taken as given, even if no project has it.
  pub fn resolve(&self, ident: &Ident) -> Result<ProjectId> {
    match ident {
      Ident::Id(id) => Ok(ProjectId::from_id(*id)),
      Ident::Partial(name) => self.find_named(name, |p| p.name.contains(name.as_str())),
      Ident::Exact(name) => self.find_named(name, |p| p.name == *name),
      Ident::Solo => {
        let [solo] = self.projects.as_slice() else { bail!("No solo project.") };
        Ok(solo.id().clone())
      }
    }
  }

  /// The id of the only project whose name `matches`.
  fn find_named(&self, name: &str, matches: impl Fn(&Project) -> bool) -> Result<ProjectId> {
    let mut iter = self.projects.iter().filter(|p| matches(p)).map(|p| p.id());
    let id = iter.next().ok_or_else(|| bad!("No project named {}", name))?;
    if iter.next().is_some() {
      bail!("Multiple projects with name {}", name);
    }
    Ok(id.clone())
  }

  pub fn hooks(&self) -> BTreeMap<ProjectId, (Option<&str>, &HookSet)> {
    self.projects.iter().map(|p| (p.id().clone(), (p.root(), p.hooks()))).collect()
  }

  /// The files each project covers.
  pub fn coverages(&self) -> Coverages { Coverages::new(self.projects.iter().map(Project::coverage).collect()) }

  pub fn commit_config(&self) -> &CommitConfig { &self.commit }

  /// Checks that the projects depend on projects that exist (after the expansion of the subprojects), without cycles.
  fn check_depends(&self) -> Result<()> {
    for p in &self.projects {
      if let Some(dep) = p.depends().keys().find(|dep| self.get_project(dep).is_none()) {
        bail!("project {} depends on unknown project {}", p.id(), dep);
      }
    }

    // A depth-first search, which meets a project again while it is still on the path only through a cycle.
    fn visit<'c>(
      config: &'c ConfigFile, id: &'c ProjectId, path: &mut Vec<&'c ProjectId>, done: &mut HashSet<&'c ProjectId>
    ) -> Result<()> {
      if let Some(start) = path.iter().position(|p| *p == id) {
        let cycle: Vec<_> = path[start ..].iter().chain(once(&id)).map(|p| p.to_string()).collect();
        bail!("dependency cycle between projects: {}", cycle.join(" -> "));
      }
      if !done.insert(id) {
        return Ok(());
      }
      path.push(id);
      for dep in config.get_project(id).into_iter().flat_map(|p| p.depends().keys()) {
        visit(config, dep, path, done)?;
      }
      path.pop();
      Ok(())
    }

    let mut done = HashSet::new();
    for p in &self.projects {
      visit(self, p.id(), &mut Vec::new(), &mut done)?;
    }
    Ok(())
  }

  /// Check that IDs are unique, etc.
  fn validate(&self) -> Result<()> {
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    let mut prefs = HashSet::new();

    for p in &self.projects {
      if ids.contains(&p.id) {
        bail!("id {} is duplicated", p.id);
      }
      ids.insert(p.id.clone());

      if names.contains(&p.name) {
        bail!("name {} is duplicated", p.name);
      }
      names.insert(p.name.clone());

      if let Some(pref) = &p.tag_prefix {
        if prefs.contains(pref) {
          bail!("tag_prefix {} is duplicated", pref);
        }
        if !legal_tag(pref) {
          bail!("illegal tag_prefix \"{}\"", pref);
        }
        prefs.insert(pref.clone());
      } else if !p.floating_tags.is_empty() {
        bail!("project {} has floating_tags but no tag_prefix", p.id);
      }

      if p.version.is_optional() {
        bail!("the version of project {} can't be optional", p.id);
      }

      p.check_subs()?;
    }

    Ok(())
  }
}

#[derive(Deserialize, JsonSchema, Debug)]
#[serde(deny_unknown_fields)]
struct Options {
  #[serde(default = "default_prev_tag")]
  prev_tag: String,
  #[serde(default = "default_branch")]
  branch: Option<String>
}

impl Default for Options {
  fn default() -> Options { Options { prev_tag: default_prev_tag(), branch: default_branch() } }
}

impl Options {
  pub fn prev_tag(&self) -> &str { &self.prev_tag }
  pub fn branch(&self) -> &Option<String> { &self.branch }
}

fn legal_tag(prefix: &str) -> bool {
  prefix.is_empty()
    || ((prefix.starts_with('_') || prefix.chars().next().unwrap().is_alphabetic())
      && (prefix.chars().all(|c| c.is_ascii() && (c == '/' || c == '_' || c == '-' || c.is_alphanumeric()))))
}

fn default_prev_tag() -> String { "versio-prev".into() }
fn default_branch() -> Option<String> { None }

#[cfg(test)]
mod golden_tests;

#[cfg(test)]
mod test {
  const FLOATING: &str = r#"
projects:
  - name: proj
    id: 1
    tag_prefix: "proj"
    floating_tags: [major, minor]
    version:
      file: "Version.toml"
      toml: "package.version"
    also:
      - file: "README.md"
        pattern: 'v(\d+\.\d+\.\d+)'
        optional: true
"#;

  #[test]
  fn test_floating_and_optional() {
    let config = ConfigFile::read(FLOATING).unwrap();
    let proj = &config.projects[0];
    assert_eq!(proj.floating_tags, vec![FloatingTag::Major, FloatingTag::Minor]);
    assert!(proj.also[0].is_optional());
    assert!(!proj.version.is_optional());
    assert_eq!(FloatingTag::Major.truncate("1.2.3").unwrap(), "1");
    assert_eq!(FloatingTag::Minor.truncate("1.2.3").unwrap(), "1.2");
  }

  #[test]
  fn test_quoted_numbers_and_booleans() {
    let config = FLOATING.replace("id: 1", "id: \"1\"").replace("optional: true", "optional: \"true\"");
    let config = ConfigFile::read(&config).unwrap();
    assert_eq!(config.projects[0].id(), &ProjectId::from_id(1));
    assert!(config.projects[0].also[0].is_optional());
  }

  #[test]
  fn test_floating_needs_prefix() {
    assert!(ConfigFile::read(&FLOATING.replace("    tag_prefix: \"proj\"\n", "")).is_err());
  }

  #[test]
  fn test_version_cant_be_optional() {
    let config =
      FLOATING.replace("      toml: \"package.version\"\n", "      toml: \"package.version\"\n      optional: true\n");
    assert!(ConfigFile::read(&config).is_err());
  }

  #[test]
  fn test_only_files_are_optional() {
    let config = FLOATING.replace(
      "      file: \"Version.toml\"\n      toml: \"package.version\"\n",
      "      tags:\n        default: \"0.0.0\"\n      optional: true\n"
    );
    assert!(ConfigFile::read(&config).is_err());
  }

  /// The current config in a working tree, with three projects whose dependencies are `depends`.
  fn current_with_depends(depends: [&str; 3]) -> crate::errors::Result<ConfigFile> {
    let dir = tempfile::TempDir::new().unwrap();
    let projects: String = depends
      .iter()
      .enumerate()
      .map(|(i, deps)| {
        format!("  - name: p{i}\n    id: {i}\n    depends: {{ {deps} }}\n    version: {{ file: f{i} }}\n")
      })
      .collect();
    std::fs::write(dir.path().join(".versio.yaml"), format!("projects:\n{}", projects)).unwrap();
    ConfigFile::from_dir(dir.path())
  }

  #[test]
  fn test_depends() {
    let message = |depends| current_with_depends(depends).map(|_| ()).map_err(|e| format!("{:#}", e));
    assert_eq!(message(["", "0: {}", "0: {}, 1: { size: minor }"]), Ok(()));
    assert_eq!(message(["", "3: {}", ""]), Err("project 1 depends on unknown project 3".into()));
    assert_eq!(message(["0: {}", "", ""]), Err("dependency cycle between projects: 0 -> 0".into()));
    assert_eq!(message(["2: {}", "0: {}", "1: {}"]), Err("dependency cycle between projects: 0 -> 2 -> 1 -> 0".into()));
    assert_eq!(message(["", "2: {}", "1: {}"]), Err("dependency cycle between projects: 1 -> 2 -> 1".into()));
  }

  #[test]
  fn test_project_id_forms() {
    let parse = |s: &str| serde_json::from_str::<ProjectId>(s);
    assert_eq!(parse("3").unwrap(), ProjectId::from_id(3));
    assert_eq!(parse("\"3\"").unwrap(), ProjectId::from_id(3));
    assert_eq!(parse("\"3 [1, 2]\"").unwrap(), ProjectId::new(3, vec![1, 2]));
    let id = ProjectId::new(4, vec![2]);
    assert_eq!(parse(&serde_json::to_string(&id).unwrap()).unwrap(), id);
    for bad in ["-1", "4294967296", "\"3 [1\"", "\"3 x\"", "\"3 []\"", "\"a\""] {
      assert!(parse(bad).is_err(), "{} should be refused", bad);
    }
  }

  use super::location::{FileLocation, Location};
  use super::project::FloatingTag;
  use super::{ConfigFile, Project, ProjectId};
  use crate::mark::Picker;
  use crate::scan::JsonScanner;
  use crate::scan::parts::Part;
  use crate::version::Size;

  #[test]
  fn test_both_file_and_tags() {
    let data = r#"
projects:
  - name: everything
    id: 1
    version:
      tags:
        default: "1.0.0"
      file: "toplevel.json""#;

    assert!(ConfigFile::read(data).is_err())
  }

  #[test]
  fn test_scan() {
    let data = r#"
projects:
  - name: everything
    id: 1
    version:
      file: "toplevel.json"
      json: "version"

  - name: project1
    id: 2
    root: "project1"
    version:
      file: "Cargo.toml"
      toml: "version"

  - name: "combined a and b"
    id: 3
    root: "nested"
    includes: ["project_a/**/*", "project_b/**/*"]
    version:
      file: "version.txt"
      pattern: "v([0-9]+\\.[0-9]+\\.[0-9]+) .*"

  - name: "build image"
    id: 4
    depends: { 2: { size: match }, 3: { size: match } }
    version:
      file: "build/VERSION""#;

    let config = ConfigFile::read(data).unwrap();

    assert_eq!(config.projects[0].id, ProjectId::from_id(1));
    assert_eq!("line", config.projects[2].version.picker().picker_type());
  }

  #[test]
  fn test_validate() {
    let config = r#"
projects:
  - name: p1
    id: 1
    version: { file: f1 }

  - name: project1
    id: 1
    version: { file: f2 }
    "#;

    assert!(ConfigFile::read(config).is_err());
  }

  #[test]
  fn test_validate_names() {
    let config = r#"
projects:
  - name: p1
    id: 1
    version: { file: f1 }

  - name: p1
    id: 2
    version: { file: f2 }
    "#;

    assert!(ConfigFile::read(config).is_err());
  }

  #[test]
  fn test_validate_illegal_prefix() {
    let config = r#"
projects:
  - name: p1
    id: 1
    tag_prefix: "ixth*&o"
    version: { file: f1 }
    "#;

    assert!(ConfigFile::read(config).is_err());
  }

  #[test]
  fn test_validate_legal_prefix_slash() {
    let config = r#"
projects:
  - name: p1
    id: 1
    tag_prefix: "ixth/o"
    tag_prefix_separator: "/"
    version: { file: f1 }
    "#;

    let config = ConfigFile::read(config).unwrap();

    assert_eq!(config.projects[0].id, ProjectId::from_id(1));
    assert_eq!(config.projects[0].full_version("1.2.3"), Some("ixth/o/v1.2.3".to_string()));
  }

  #[test]
  fn test_validate_unascii_prefix() {
    let config = r#"
projects:
  - name: p1
    id: 1
    tag_prefix: "ixthïo"
    version: { file: f1 }
    "#;

    assert!(ConfigFile::read(config).is_err());
  }

  #[test]
  fn test_validate_prefix() {
    let config = r#"
projects:
  - name: p1
    id: 1
    tag_prefix: proj
    version: { file: f1 }

  - name: p2
    id: 2
    tag_prefix: proj
    version: { file: f2 }
    "#;

    assert!(ConfigFile::read(config).is_err());
  }

  #[test]
  fn test_validate_ok() {
    let config = r#"
projects:
  - name: p1
    id: 1
    tag_prefix: "_proj1-abc"
    version: { file: f1 }

  - name: p2
    id: 2
    tag_prefix: proj2
    version: { file: f2 }
    "#;

    assert!(ConfigFile::read(config).is_ok());
  }

  #[test]
  fn test_sizes() {
    let config = r#"
projects: []
sizes:
  major: [ break, "!" ]
  minor: [ feat ]
  patch: [ fix, "-" ]
  none: [ none ]
"#;

    let config = ConfigFile::read(config).unwrap();
    assert_eq!(&Size::Major, config.sizes.get("break").unwrap());
    assert_eq!(&Size::Major, config.sizes.get("!").unwrap());
    assert_eq!(&Size::Minor, config.sizes.get("feat").unwrap());
    assert_eq!(&Size::Patch, config.sizes.get("fix").unwrap());
    assert_eq!(&Size::Patch, config.sizes.get("-").unwrap());
    assert_eq!(&Size::None, config.sizes.get("none").unwrap());
  }

  #[test]
  fn test_sizes_dup() {
    let config = r#"
projects: []
sizes:
  major: [ break, feat ]
  minor: [ feat ]
  patch: [ fix, "-" ]
  none: [ none ]
"#;

    assert!(ConfigFile::read(config).is_err());
  }

  #[test]
  fn test_include_w_root() {
    let proj = Project {
      name: "test".into(),
      id: ProjectId::from_id(1),
      root: Some("base".into()),
      includes: vec!["**/*".into()],
      excludes: Vec::new(),
      depends: std::collections::BTreeMap::new(),
      changelog: None,
      version: Location::File(FileLocation {
        file: "package.json".into(),
        picker: Picker::Json(JsonScanner::build(vec![Part::Map("version".into())])),
        format: None,
        optional: false
      }),
      also: Vec::new(),
      tag_prefix: None,
      tag_prefix_separator: None,
      floating_tags: Vec::new(),
      labels: Default::default(),
      hooks: Default::default(),
      subs: None
    };

    assert!(proj.coverage().covers("base/somefile.txt").unwrap());
    assert!(!proj.coverage().covers("outerfile.txt").unwrap());
  }

  #[test]
  fn test_exclude_w_root() {
    let proj = Project {
      name: "test".into(),
      id: ProjectId::from_id(1),
      root: Some("base".into()),
      includes: vec!["**/*".into()],
      excludes: vec!["internal/**/*".into()],
      depends: std::collections::BTreeMap::new(),
      changelog: None,
      version: Location::File(FileLocation {
        file: "package.json".into(),
        picker: Picker::Json(JsonScanner::build(vec![Part::Map("version".into())])),
        format: None,
        optional: false
      }),
      also: Vec::new(),
      tag_prefix: None,
      tag_prefix_separator: None,
      floating_tags: Vec::new(),
      labels: Default::default(),
      hooks: Default::default(),
      subs: None
    };

    assert!(!proj.coverage().covers("base/internal/infile.txt").unwrap());
  }

  #[test]
  fn test_excludes_check() {
    let proj = Project {
      name: "test".into(),
      id: ProjectId::from_id(1),
      root: Some("base".into()),
      includes: vec![],
      excludes: vec!["internal/**/*".into()],
      depends: std::collections::BTreeMap::new(),
      changelog: None,
      version: Location::File(FileLocation {
        file: "package.json".into(),
        picker: Picker::Json(JsonScanner::build(vec![Part::Map("version".into())])),
        format: None,
        optional: false
      }),
      also: Vec::new(),
      tag_prefix: None,
      tag_prefix_separator: None,
      floating_tags: Vec::new(),
      labels: Default::default(),
      hooks: Default::default(),
      subs: None
    };

    assert!(proj.check_excludes().is_err());
  }

  #[test]
  fn test_angular_size() {
    let config = r#"
projects: []
sizes:
  use_angular: true
"#;

    let config = ConfigFile::read(config).unwrap();

    assert_eq!(&Size::Major, config.sizes.get("!").unwrap());
    assert_eq!(&Size::None, config.sizes.get("build").unwrap());
    assert_eq!(&Size::None, config.sizes.get("chore").unwrap());
    assert_eq!(&Size::None, config.sizes.get("ci").unwrap());
    assert_eq!(&Size::None, config.sizes.get("docs").unwrap());
    assert_eq!(&Size::Minor, config.sizes.get("feat").unwrap());
    assert_eq!(&Size::Patch, config.sizes.get("fix").unwrap());
    assert_eq!(&Size::None, config.sizes.get("perf").unwrap());
    assert_eq!(&Size::None, config.sizes.get("refactor").unwrap());
    assert_eq!(&Size::None, config.sizes.get("style").unwrap());
    assert_eq!(&Size::None, config.sizes.get("test").unwrap());
  }
}
