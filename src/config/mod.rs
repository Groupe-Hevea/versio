//! The configuration of the projects: reading, validating and expanding `.versio.yaml`.

mod hooks;
mod id;
mod location;
mod project;
mod sizes;

pub use hooks::HookSet;
pub use id::ProjectId;
pub use project::{Depends, Project};

use crate::analyze::AnnotatedMark;
use crate::errors::Result;
use crate::git::{FromTagBuf, Repo, Slice};
use crate::state::{CurrentFiles, CurrentState, FilesRead, OldTags, PrevFiles, PrevState, StateRead};
use crate::version::Size;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sizes::{deser_sizes, insert_angular, schema_sizes};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

pub const CONFIG_FILENAME: &str = ".versio.yaml";

pub struct Config<S: StateRead> {
  state: S,
  file: ConfigFile
}

impl Config<CurrentState> {
  pub fn prev_tag(&self) -> &str { self.file.prev_tag() }

  pub fn slice_to_prev<'r>(&self, repo: &'r Repo) -> Result<Config<PrevState<'r>>> {
    let spec = FromTagBuf::new(self.prev_tag().to_string(), true);
    let old_tags = self.state.old_tags().slice_to_prev()?;
    let prev_state = PrevState::new(repo.slice(spec), old_tags);
    Config::from_state(prev_state)
  }

  pub fn old_tags(&self) -> &OldTags { self.state.old_tags() }

  pub fn hooks(&self) -> BTreeMap<ProjectId, (Option<&String>, &HookSet)> { self.file.hooks() }
}

impl<S: StateRead> Config<S> {
  pub fn new(state: S, file: ConfigFile) -> Config<S> { Config { state, file } }

  pub fn from_state(state: S) -> Result<Config<S>> {
    let file = ConfigFile::from_read(&state)?;
    Ok(Config::new(state, file))
  }

  pub fn file(&self) -> &ConfigFile { &self.file }
  pub fn state_read(&self) -> &S { &self.state }
  pub fn projects(&self) -> &[Project] { self.file.projects() }
  pub fn get_project(&self, id: &ProjectId) -> Option<&Project> { self.file.get_project(id) }
  pub fn branch(&self) -> &Option<String> { self.file.branch() }

  pub fn find_unique(&self, name: &str) -> Result<&ProjectId> {
    let mut iter = self.file.projects.iter().filter(|p| p.name.contains(name)).map(|p| p.id());
    let id = iter.next().ok_or_else(|| bad!("No project named {}", name))?;
    if iter.next().is_some() {
      bail!("Multiple projects with name {}", name);
    }
    Ok(id)
  }

  pub fn find_exact(&self, name: &str) -> Result<&ProjectId> {
    let mut iter = self.file.projects.iter().filter(|p| p.name == name).map(|p| p.id());
    let id = iter.next().ok_or_else(|| bad!("No project named {name}"))?;
    if iter.next().is_some() {
      bail!("Multiple projects with name {name}");
    }
    Ok(id)
  }

  pub fn annotate(&self) -> Result<Vec<AnnotatedMark>> {
    self.file.projects.iter().map(|p| p.annotate(&self.state)).collect()
  }

  pub fn get_value(&self, id: &ProjectId) -> Result<Option<String>> { self.do_project_read(id, |p, s| p.get_value(s)) }

  fn do_project_read<F, T>(&self, id: &ProjectId, f: F) -> Result<Option<T>>
  where
    F: FnOnce(&Project, &S) -> Result<T>
  {
    self.get_project(id).map(|proj| f(proj, &self.state)).transpose()
  }
}

pub struct FsConfig<F: FilesRead> {
  files: F,
  file: ConfigFile
}

impl<'r> FsConfig<PrevFiles<'r>> {
  pub fn slice_to(&self, spec: FromTagBuf) -> Result<FsConfig<PrevFiles<'r>>> {
    FsConfig::from_read(self.files.slice_to(spec)?)
  }

  pub fn from_slice(slice: Slice<'r>) -> Result<FsConfig<PrevFiles<'r>>> {
    FsConfig::from_read(PrevFiles::from_slice(slice)?)
  }
}

impl<F: FilesRead> FsConfig<F> {
  pub fn new(files: F, file: ConfigFile) -> FsConfig<F> { FsConfig { files, file } }

  pub fn from_read(files: F) -> Result<FsConfig<F>> {
    let file = ConfigFile::from_read(&files)?;
    Ok(FsConfig::new(files, file))
  }

  pub fn file(&self) -> &ConfigFile { &self.file }
}

#[derive(Deserialize, JsonSchema, Debug)]
pub struct ConfigFile {
  #[serde(default)]
  options: Options,

  #[serde(default)]
  projects: Vec<Project>,

  #[serde(default)]
  commit: CommitConfig,

  #[serde(deserialize_with = "deser_sizes", default)]
  #[schemars(schema_with = "schema_sizes", default)]
  sizes: HashMap<String, Size>
}

impl Default for ConfigFile {
  fn default() -> ConfigFile {
    let mut sizes = HashMap::new();
    insert_angular(&mut sizes);
    sizes.insert("*".into(), Size::Fail);

    ConfigFile { options: Default::default(), projects: Default::default(), commit: Default::default(), sizes }
  }
}

impl ConfigFile {
  pub fn from_read<R: FilesRead>(read: &R) -> Result<ConfigFile> {
    if !read.has_file(CONFIG_FILENAME.as_ref())? {
      return Ok(Default::default());
    }
    ConfigFile::read(&read.read_file(CONFIG_FILENAME.as_ref())?)?.expand(read)
  }

  pub fn from_dir<P: AsRef<Path>>(p: P) -> Result<ConfigFile> {
    let files = CurrentFiles::new(p.as_ref().to_path_buf());
    ConfigFile::from_read(&files)
  }

  fn read(data: &str) -> Result<ConfigFile> {
    let file: ConfigFile = serde_saphyr::from_str(data)?;
    file.validate()?;
    Ok(file)
  }

  fn expand<R: FilesRead>(self, read: &R) -> Result<ConfigFile> {
    let mut projects = Vec::new();
    for project in self.projects {
      projects.extend(project.expand(read)?);
    }

    Ok(ConfigFile { projects, ..self })
  }

  pub fn prev_tag(&self) -> &str { self.options.prev_tag() }
  pub fn projects(&self) -> &[Project] { &self.projects }
  pub fn get_project(&self, id: &ProjectId) -> Option<&Project> { self.projects.iter().find(|p| p.id() == id) }
  pub fn sizes(&self) -> &HashMap<String, Size> { &self.sizes }
  pub fn branch(&self) -> &Option<String> { self.options.branch() }

  pub fn hooks(&self) -> BTreeMap<ProjectId, (Option<&String>, &HookSet)> {
    self.projects.iter().map(|p| (p.id().clone(), (p.root(), p.hooks()))).collect()
  }

  pub fn commit_config(&self) -> &CommitConfig { &self.commit }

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
    }

    Ok(())
  }
}

#[derive(Deserialize, JsonSchema, Debug)]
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

#[derive(Serialize, Deserialize, JsonSchema, Debug, Clone)]
pub struct CommitConfig {
  #[serde(default = "CommitConfig::default_message")]
  message: String,
  #[serde(default = "CommitConfig::default_author")]
  author: String,
  #[serde(default = "CommitConfig::default_email")]
  email: String
}

impl CommitConfig {
  pub fn message(&self) -> &str { &self.message }
  pub fn author(&self) -> &str { &self.author }
  pub fn email(&self) -> &str { &self.email }

  pub fn default_message() -> String { "build(deploy): Versio update versions".into() }
  pub fn default_author() -> String { "Versio".into() }
  pub fn default_email() -> String { "noreply@versio.invalid".into() }
}

impl Default for CommitConfig {
  fn default() -> Self {
    Self {
      message: CommitConfig::default_message(),
      author: CommitConfig::default_author(),
      email: CommitConfig::default_email()
    }
  }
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
  use crate::mark::{Picker, ScanningPicker};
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
        picker: Picker::Json(ScanningPicker::new(vec![Part::Map("version".into())])),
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

    assert!(proj.does_cover("base/somefile.txt").unwrap());
    assert!(!proj.does_cover("outerfile.txt").unwrap());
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
        picker: Picker::Json(ScanningPicker::new(vec![Part::Map("version".into())])),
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

    assert!(!proj.does_cover("base/internal/infile.txt").unwrap());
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
        picker: Picker::Json(ScanningPicker::new(vec![Part::Map("version".into())])),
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
