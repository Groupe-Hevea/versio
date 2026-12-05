//! A project of the config, and its expansion into one project per major version directory.

use super::hooks::HookSet;
use super::id::ProjectId;
use super::location::Location;
use crate::analyze::AnnotatedMark;
use crate::errors::{Context as _, Result};
use crate::release::staging::StateWrite;
use crate::snapshot::{FilesRead, StateRead};
use crate::version::{RelativeSize, Size, Version};
use glob::{MatchOptions, Pattern, glob_with};
use path_slash::PathBufExt as _;
use regex::{Regex, escape};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::Deserialize;
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::iter::once;
use std::path::PathBuf;
use tracing::trace;

#[derive(Deserialize, JsonSchema, Debug)]
pub struct Project {
  pub(super) name: String,
  pub(super) id: ProjectId,
  pub(super) root: Option<String>,
  #[serde(default = "default_includes")]
  pub(super) includes: Vec<String>,
  #[serde(default)]
  pub(super) excludes: Vec<String>,
  #[serde(default)]
  pub(super) depends: BTreeMap<ProjectId, Depends>,
  pub(super) changelog: Option<ChangelogConfig>,
  pub(super) version: Location,
  #[serde(default)]
  pub(super) also: Vec<Location>,
  #[serde(default, deserialize_with = "deser_labels")]
  #[schemars(schema_with = "schema_labels")]
  pub(super) labels: Vec<String>,
  pub(super) tag_prefix: Option<String>,
  pub(super) tag_prefix_separator: Option<String>,
  /// Tags such as `v1` or `v1.2` that versio moves to each new release of that major or minor version.
  #[serde(default)]
  pub(super) floating_tags: Vec<FloatingTag>,
  #[serde(default)]
  pub(super) subs: Option<Subs>,
  #[serde(default)]
  pub(super) hooks: HookSet
}

impl Project {
  pub fn id(&self) -> &ProjectId { &self.id }
  pub fn name(&self) -> &str { &self.name }
  pub fn depends(&self) -> &BTreeMap<ProjectId, Depends> { &self.depends }
  pub fn root(&self) -> Option<&String> { self.root.as_ref().filter(|&r| r != ".") }
  pub fn hooks(&self) -> &HookSet { &self.hooks }
  pub fn labels(&self) -> &[String] { &self.labels }

  pub(super) fn annotate<S: StateRead>(&self, state: &S) -> Result<AnnotatedMark> {
    Ok(AnnotatedMark::new(self.id.clone(), self.name.clone(), self.get_value(state)?))
  }

  pub fn verify_restrictions(&self, vers: &Version) -> Result<()> {
    if let Some(tag_majors) = self.tag_majors()
      && !tag_majors.contains(&vers.major())
    {
      bail!("Illegal version {} for restricted project \"{}\" with majors {:?}.", vers, self.id, tag_majors);
    }
    Ok(())
  }

  pub fn changelog(&self) -> Option<(Cow<'_, str>, &str)> {
    self.changelog.as_ref().map(|changelog| {
      if let Some(root) = self.root() {
        (
          Cow::Owned(
            PathBuf::from_slash(root).join(PathBuf::from_slash(changelog.file())).to_slash_lossy().into_owned()
          ),
          changelog.template()
        )
      } else {
        (Cow::Borrowed(changelog.file()), changelog.template())
      }
    })
  }

  pub fn tag_prefix(&self) -> &Option<String> { &self.tag_prefix }
  pub fn tag_prefix_separator(&self) -> &str { self.tag_prefix_separator.as_deref().unwrap_or("-") }
  pub fn tag_majors(&self) -> Option<&[u32]> { self.version.tag_majors() }

  pub fn size(&self, parent_sizes: &HashMap<String, Size>, kind: &str) -> Result<Size> {
    let kind = kind.trim();
    parent_sizes
      .get(kind)
      .copied()
      .map(Ok)
      .unwrap_or_else(|| parent_sizes.get("*").copied().map(Ok).unwrap_or_else(|| err!("Unknown kind \"{}\".", kind)))
  }

  pub fn does_cover(&self, path: &str) -> Result<bool> {
    let excludes = self.excludes.iter().try_fold::<_, _, Result<_>>(false, |val, cov| {
      Ok(
        val || {
          let rooted = self.rooted_pattern(cov);
          let result = Pattern::new(&rooted)?.matches_with(path, match_opts());
          trace!("exclude {} match {} vs {}: {}", self.id(), rooted, path, result);
          result
        }
      )
    })?;

    if excludes {
      return Ok(false);
    }

    self.includes.iter().try_fold(false, |val, cov| {
      Ok(
        val || {
          let rooted = self.rooted_pattern(cov);
          let result = Pattern::new(&rooted)?.matches_with(path, match_opts());
          trace!("include {} match {} vs {}: {}", self.id(), rooted, path, result);
          result
        }
      )
    })
  }

  pub fn check<S: StateRead>(&self, state: &S) -> Result<()> {
    // Check that we can find the given mark.
    self.get_value(state)?;

    self.check_excludes()?;

    self.check_prefix()?;

    // Check that each pattern includes at least one file.
    for cov in &self.includes {
      let pattern = self.rooted_pattern(cov);
      if !glob_with(&pattern, match_opts())?.any(|_| true) {
        return err!("No files in proj. {} covered by \"{}\".", self.id, pattern);
      }
    }

    Ok(())
  }

  /// Ensure that we don't have excludes without includes.
  pub(super) fn check_excludes(&self) -> Result<()> {
    if !self.excludes.is_empty() && self.includes.is_empty() {
      bail!("Proj {} has excludes, but no includes.", self.id);
    }
    Ok(())
  }

  /// Ensure that we don't have a version tag without a tag_prefix.
  fn check_prefix(&self) -> Result<()> {
    if self.version.is_tags() && self.tag_prefix.is_none() {
      bail!("Proj {} has version: tag without tag_prefix.", self.id);
    }
    Ok(())
  }

  pub fn get_value<S: StateRead>(&self, read: &S) -> Result<String> {
    self.version.read_value(read, self.root(), self.id())
  }

  pub fn set_value(&self, write: &mut StateWrite, vers: &str) -> Result<()> {
    self.version.write_value(write, self.root(), vers, &self.id)?;
    self.set_also(write, vers)?;
    self.forward_tag(write, vers)
  }

  fn set_also(&self, write: &mut StateWrite, vers: &str) -> Result<()> {
    for loc in &self.also {
      loc.write_value(write, self.root(), vers, &self.id)?;
    }
    Ok(())
  }

  pub fn forward_tag(&self, write: &mut StateWrite, vers: &str) -> Result<()> {
    if let Some(full_tag) = self.full_version(vers) {
      write.tag_head_or_last(vers, full_tag, &self.id)?;
      for floating in &self.floating_tags {
        if let Some(tag) = self.full_version(&floating.truncate(vers)?) {
          write.tag_head_or_last(vers, tag, &self.id)?;
        }
      }
    }
    Ok(())
  }

  pub fn full_version(&self, vers: &str) -> Option<String> {
    let tag_prefix_separator = self.tag_prefix_separator();

    self.tag_prefix.as_ref().map(|tag_prefix| {
      if tag_prefix.is_empty() {
        format!("v{}", vers)
      } else {
        format!("{}{}v{}", tag_prefix, tag_prefix_separator, vers)
      }
    })
  }

  fn rooted_pattern(&self, pat: &str) -> String {
    if let Some(root) = self.root() {
      PathBuf::from_slash(root).join(PathBuf::from_slash(pat)).to_slash_lossy().into_owned()
    } else {
      pat.to_string()
    }
  }

  pub(super) fn expand<R: FilesRead>(self, read: &R) -> Result<Vec<Project>> {
    if let Some(subs) = self.read_subs(read)? {
      Ok(
        subs
          .into_iter()
          .map(|sub| Project {
            name: expand_name(&self.name, &sub),
            id: self.id.expand(&sub),
            root: expand_root(self.root(), &sub),
            includes: self.includes.clone(),
            excludes: expand_excludes(&self.excludes, &sub),
            depends: expand_depends(&self.depends, &sub),
            changelog: self.changelog.clone(),
            version: expand_version(&self.version, &sub),
            also: expand_also(&self.also),
            labels: Default::default(),
            tag_prefix: self.tag_prefix.clone(),
            tag_prefix_separator: self.tag_prefix_separator.clone(),
            floating_tags: self.floating_tags.clone(),
            subs: None,
            hooks: self.hooks.clone()
          })
          .collect()
      )
    } else {
      Ok(vec![self])
    }
  }

  fn read_subs<R: FilesRead>(&self, read: &R) -> Result<Option<Vec<SubExtent>>> {
    if let Some(subs) = &self.subs {
      let pattern = format!("^{}$", escape(subs.dirs()).replace("<>", "([0-9]+)"));
      let dirs = read.subdirs(self.root(), &pattern)?;
      let regex = Regex::new(&pattern)?;
      let extents: Vec<_> = dirs
        .iter()
        .cloned()
        .map(|dir| {
          let caps = regex.captures(&dir).ok_or_else(|| bad!("Unable to capture major from {}", dir))?;
          let major: u32 = caps[1].parse().with_context(|| format!("Can't parse dir {} as major.", dir))?;
          Ok((dir, major))
        })
        .collect::<Result<_>>()?;
      let largest = extents.iter().map(|(_, m)| *m).max();
      let excludes = dirs.iter().map(|d| format!("{}/**/*", d)).collect();
      let majors = subs.tops().to_vec();

      let list = once(SubExtent { dir: None, majors, largest: dirs.is_empty(), excludes })
        .chain(extents.into_iter().map(|(dir, major)| SubExtent {
          dir: Some(dir),
          majors: vec![major],
          largest: major == *largest.as_ref().unwrap(),
          excludes: Vec::new()
        }))
        .collect::<Vec<_>>();

      Ok(Some(list))
    } else {
      Ok(None)
    }
  }
}

#[derive(Clone, Debug)]
pub struct ChangelogConfig {
  file: String,
  template: String
}

impl ChangelogConfig {
  pub fn from_file(file: String) -> ChangelogConfig { ChangelogConfig { file, template: default_changelog_template() } }

  pub fn file(&self) -> &str { &self.file }
  pub fn template(&self) -> &str { &self.template }
}

fn default_changelog_template() -> String { "builtin:html".to_string() }

impl<'de> Deserialize<'de> for ChangelogConfig {
  fn deserialize<D: Deserializer<'de>>(desr: D) -> std::result::Result<ChangelogConfig, D::Error> {
    struct TheVisitor;
    type T = ChangelogConfig;
    type R<T, E> = std::result::Result<T, E>;

    impl<'de> Visitor<'de> for TheVisitor {
      type Value = T;

      fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result { write!(f, "a changelog config") }

      fn visit_str<E: de::Error>(self, v: &str) -> R<T, E> { Ok(ChangelogConfig::from_file(v.to_string())) }
      fn visit_string<E: de::Error>(self, v: String) -> R<T, E> { Ok(ChangelogConfig::from_file(v)) }

      fn visit_map<M: MapAccess<'de>>(self, map: M) -> R<T, M::Error> {
        #[derive(Deserialize)]
        struct InnerConfig {
          file: String,
          #[serde(default = "default_changelog_template")]
          template: String
        }

        impl InnerConfig {
          pub fn into_changelog(self) -> ChangelogConfig {
            ChangelogConfig { file: self.file, template: self.template }
          }
        }

        let i: InnerConfig = Deserialize::deserialize(de::value::MapAccessDeserializer::new(map))?;
        Ok(i.into_changelog())
      }
    }

    desr.deserialize_any(TheVisitor)
  }
}

impl JsonSchema for ChangelogConfig {
  fn schema_name() -> Cow<'static, str> { "ChangelogConfig".into() }

  fn json_schema(_gen: &mut SchemaGenerator) -> Schema {
    json_schema!({
      "type": ["string", "object"],
      "maxProperties": 2,
      "minProperties": 1,
      "required": ["file"],
      "properties": {
        "file": { "type": "string" },
        "template": { "type": "string" }
      }
    })
  }
}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
pub struct Depends {
  #[serde(default)]
  files: Vec<Location>,
  #[serde(default = "default_relative_size")]
  size: RelativeSize
}

impl Depends {
  pub fn write_values(
    &self, write: &mut StateWrite, root: Option<&String>, val: &str, proj_id: &ProjectId
  ) -> Result<()> {
    for file in &self.files {
      file.write_value(write, root, val, proj_id)?;
    }
    Ok(())
  }

  pub fn size(&self) -> &RelativeSize { &self.size }
}

fn default_relative_size() -> RelativeSize { RelativeSize::Match }

fn expand_name(name: &str, sub: &SubExtent) -> String {
  match sub.dir() {
    Some(subdir) => format!("{}/{}", name, subdir),
    None => name.to_string()
  }
}

fn expand_root(root: Option<&String>, sub: &SubExtent) -> Option<String> {
  match root {
    Some(root) => match sub.dir() {
      Some(subdir) => Some(PathBuf::from_slash(root).join(subdir).to_slash_lossy().into_owned()),
      None => Some(root.clone())
    },
    None => sub.dir().clone()
  }
}

fn expand_excludes(excludes: &[String], sub: &SubExtent) -> Vec<String> {
  let mut result = excludes.to_vec();
  result.extend_from_slice(sub.excludes());
  result
}

fn expand_depends(depends: &BTreeMap<ProjectId, Depends>, sub: &SubExtent) -> BTreeMap<ProjectId, Depends> {
  if sub.is_largest() { depends.clone() } else { BTreeMap::new() }
}

fn expand_version(version: &Location, sub: &SubExtent) -> Location {
  if version.is_tags() { Location::major_tags(sub.majors().to_vec()) } else { version.clone() }
}

fn expand_also(also: &[Location]) -> Vec<Location> { also.iter().filter(|l| !l.is_tags()).cloned().collect() }

pub(super) struct SubExtent {
  // TODO: ensure `dir` will always be a single-level relative path (i.e. no slashes)
  dir: Option<String>,
  majors: Vec<u32>,
  largest: bool,
  excludes: Vec<String>
}

impl SubExtent {
  pub fn dir(&self) -> &Option<String> { &self.dir }
  pub fn excludes(&self) -> &[String] { &self.excludes }
  pub fn is_largest(&self) -> bool { self.largest }
  pub fn majors(&self) -> &[u32] { &self.majors }
}

/// A version tag that follows the latest release of its major (`v1`) or minor (`v1.2`) version.
#[derive(Clone, Copy, Deserialize, JsonSchema, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FloatingTag {
  Major,
  Minor
}

impl FloatingTag {
  pub(super) fn truncate(self, vers: &str) -> Result<String> {
    let vers = Version::parse(vers)?;
    Ok(match self {
      FloatingTag::Major => vers.major().to_string(),
      FloatingTag::Minor => format!("{}.{}", vers.major(), vers.minor())
    })
  }
}

#[derive(Deserialize, JsonSchema, Debug)]
pub(super) struct Subs {
  #[serde(default)]
  dirs: Option<String>,
  #[serde(default)]
  tops: Option<Vec<u32>>
}

impl Subs {
  fn dirs(&self) -> &str { self.dirs.as_deref().unwrap_or("v<>") }
  fn tops(&self) -> &[u32] { self.tops.as_deref().unwrap_or(&[0, 1]) }
}

fn default_includes() -> Vec<String> { vec!["**/*".into()] }

fn deser_labels<'de, D: Deserializer<'de>>(desr: D) -> std::result::Result<Vec<String>, D::Error> {
  struct StringsVisitor;
  type T = Vec<String>;

  impl<'de> Visitor<'de> for StringsVisitor {
    type Value = T;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result { formatter.write_str("a string or list") }

    fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<T, E> { Ok(vec![v.to_string()]) }
    fn visit_borrowed_str<E: de::Error>(self, v: &'de str) -> std::result::Result<T, E> { Ok(vec![v.to_string()]) }
    fn visit_string<E: de::Error>(self, v: String) -> std::result::Result<T, E> { Ok(vec![v]) }

    fn visit_seq<S: SeqAccess<'de>>(self, seq: S) -> std::result::Result<T, S::Error> {
      Deserialize::deserialize(de::value::SeqAccessDeserializer::new(seq))
    }
  }

  desr.deserialize_any(StringsVisitor)
}

fn schema_labels(_gen: &mut SchemaGenerator) -> Schema {
  json_schema!({
    "default": [],
    "type": ["string", "array"],
    "items": { "type": "string" }
  })
}

fn match_opts() -> MatchOptions { MatchOptions { require_literal_separator: true, ..Default::default() } }
