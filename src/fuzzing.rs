//! Entry points for the fuzz targets in `fuzz/`, behind the `fuzzing` feature: not a stable API.

use crate::config::ConfigFile;
use crate::errors::Result;
use crate::mark::{NamedData, Picker};
use crate::plan::model::{Changelog, CommitMeta};
use crate::scan::parts::parse_path;
use crate::scan::{JsonScanner, TomlScanner, XmlScanner, YamlScanner};
use crate::snapshot::ProjLine;
use std::collections::BTreeMap;
use std::path::PathBuf;

pub use crate::config::ProjectId;
pub use crate::snapshot::tags::PrevTagMessage;
pub use crate::version::{Size, Version};

/// The formats versio finds a version in by its path, such as `package.version`.
#[derive(Clone, Copy, Debug)]
pub enum Format {
  Json,
  Yaml,
  Toml,
  Xml
}

fn picker(format: Format, path: &str) -> Picker {
  let parts = parse_path(path);
  match format {
    Format::Json => Picker::Json(JsonScanner::build(parts)),
    Format::Yaml => Picker::Yaml(YamlScanner::build(parts)),
    Format::Toml => Picker::Toml(TomlScanner::build(parts)),
    Format::Xml => Picker::Xml(XmlScanner::build(parts))
  }
}

/// A value found in a file, and where it starts, in bytes.
#[derive(Debug, PartialEq, Eq)]
pub struct Found {
  pub value: String,
  pub start: usize
}

/// The value at `path` in `data`, as the scanners find it: it needn't be a version.
pub fn find(format: Format, path: &str, data: &str) -> Result<Found> {
  let marked = picker(format, path).scanner().scan(NamedData::new(PathBuf::new(), data.to_string()))?;
  Ok(Found { value: marked.value().to_string(), start: marked.start() })
}

/// The version at `path` in `data`, as versio reads the current version.
pub fn find_version(format: Format, path: &str, data: &str) -> Result<Found> {
  let mark = picker(format, path).find(data)?;
  Ok(Found { start: mark.start(), value: mark.into_value() })
}

/// `data` with the version at `path` replaced by `new_value`, as a release writes it: only a version is replaced.
pub fn rewrite(format: Format, path: &str, data: &str, new_value: &str) -> Result<String> {
  let mut marked = picker(format, path).scan(NamedData::new(PathBuf::new(), data.to_string()))?;
  marked.set_value(new_value)?;
  Ok(marked.data().to_string())
}

/// Reads a `.versio.yaml`.
pub fn read_config(data: &str) -> Result<()> { ConfigFile::read(data).map(drop) }

/// `path` as git writes it, as versio reads the paths of the config.
pub fn normalized(path: &str) -> String { crate::config::normalized(path) }

/// Whether a project with this `root` and include pattern covers `file`; none if the pattern doesn't compile.
pub fn covers(root: &str, include: &str, file: &str) -> Option<bool> {
  // Every character is escaped: YAML refuses some as they are, such as control characters and U+FFFF.
  let quoted = |text: &str| {
    let escaped: String = text.chars().map(|c| format!("\\U{:08x}", u32::from(c))).collect();
    format!("\"{}\"", escaped)
  };
  let config = format!(
    "projects:\n  - {{ name: p, id: 1, root: {}, includes: [{}], version: {{ file: V }} }}\n",
    quoted(root),
    quoted(include)
  );
  let coverages = ConfigFile::read(&config).ok()?.coverages();
  coverages.check_patterns().ok()?;
  Some(coverages.candidates(file).any(|project| project.covers(file).expect("the patterns compile")))
}

/// What a release keeps of an old changelog.
pub fn old_content(changelog: &str) -> String { crate::mono::content_between_markers(changelog) }

/// The conventional commit type of a commit message: `!` for a breaking change, `-` if there is none.
pub fn commit_kind(message: &str) -> String { crate::git::extract_kind(message) }

/// The `(owner, repository)` of a remote URL, if it is a GitHub one.
pub fn github_remote(url: &[u8]) -> Option<(String, String)> {
  let url = gix::url::parse(gix::bstr::BStr::new(url)).ok()?;
  crate::git::github_remote(&url, "github.com")
}

/// The versions in the annotation of the previous release tag.
pub fn prev_annotation(anno: &str) -> Result<BTreeMap<ProjectId, String>> {
  crate::snapshot::tags::parse_annotation(anno)
}

/// A commit of a changelog.
pub struct Commit {
  pub summary: String,
  pub message: String,
  pub url: Option<String>,
  pub size: Size
}

/// The changelog of one pull request, rendered by a builtin template (`html` or `json`).
pub fn render_changelog(
  builtin: &str, number: u32, title: String, url: Option<String>, commits: Vec<Commit>, old_content: String
) -> Result<String> {
  let oid = "0123456789abcdef0123456789abcdef01234567";
  let commits =
    commits.into_iter().map(|c| (CommitMeta::new(oid.to_string(), c.summary, c.message, c.url), c.size)).collect();
  let changelog = Changelog::of_pr(number, title, url, commits);
  let proj = ProjLine {
    id: ProjectId::from_id(1),
    name: "project".into(),
    tag_prefix: Some("project".into()),
    tag_prefix_separator: "-".into(),
    version: "1.2.3".into(),
    full_version: Some("project-v1.2.3".into()),
    root: None
  };
  let template = match builtin {
    "html" => include_str!("tmpl/changelog.liquid"),
    "json" => include_str!("tmpl/json.liquid"),
    other => bail!("Unknown builtin template: {}", other)
  };
  crate::template::construct_changelog_html(&changelog, proj, old_content, template.to_string())
}
