//! Where the version of a project is: a file, tags, or commands that get and set it.

use super::id::ProjectId;
use super::rooted;
use super::string_or::string_or_seq;
use crate::errors::Result;
use crate::mark::{FilePicker, LinePicker, Picker};
use crate::release::staging::{PickPath, StateWrite};
use crate::scan::parts::{Part, parse_path};
use crate::scan::{JsonScanner, TomlScanner, XmlScanner, YamlScanner};
use crate::shell::bash;
use crate::snapshot::Files;
use crate::snapshot::tags::OldTags;
use liquid::ParserBuilder;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, de};
use std::borrow::Cow;

#[derive(Clone, Debug, Deserialize)]
#[serde(try_from = "RawLocation")]
pub(super) enum Location {
  File(FileLocation),
  Tag(TagLocation),
  Cmd(Getter, Setter)
}

#[derive(Clone, Debug)]
pub(super) struct Getter {
  cmd: String
}

impl From<&str> for Getter {
  fn from(v: &str) -> Getter { Getter { cmd: v.into() } }
}

impl Getter {
  pub fn exec(&self, root: Option<&str>) -> Result<String> {
    let output = bash(&self.cmd, root, &[]).output()?;
    if !output.status.success() {
      bail!("Unable to run getter {}.", &self.cmd);
    } else {
      Ok(String::from_utf8(output.stdout)?.trim().to_string())
    }
  }
}

#[derive(Clone, Debug)]
pub(super) struct Setter {
  cmd: String
}

impl From<&str> for Setter {
  fn from(v: &str) -> Setter { Setter { cmd: v.into() } }
}

impl Setter {
  pub fn exec(&self, write: &mut StateWrite, root: Option<&str>, vers: &str, id: &ProjectId) {
    write.send_cmd(self.cmd.clone(), vers.to_string(), root.map(str::to_string), id)
  }
}

impl Location {
  /// The version tags of the given majors, as in an expanded subproject.
  pub(super) fn major_tags(majors: Vec<u32>) -> Location {
    Location::Tag(TagLocation { tags: TagSpec::MajorTag(MajorTagSpec { majors }) })
  }

  pub fn is_tags(&self) -> bool { matches!(self, Location::Tag(_)) }

  pub fn tag_majors(&self) -> Option<&[u32]> {
    match self {
      Location::File(_) => None,
      Location::Cmd(..) => None,
      Location::Tag(tagl) => tagl.majors()
    }
  }

  pub fn write_value(&self, write: &mut StateWrite, root: Option<&str>, vers: &str, id: &ProjectId) -> Result<()> {
    match self {
      Location::File(l) => l.write_value(write, root, vers, id),
      Location::Tag(_) => Ok(()),
      Location::Cmd(_, setter) => {
        setter.exec(write, root, vers, id);
        Ok(())
      }
    }
  }

  pub fn read_value(&self, files: &Files, tags: &OldTags, root: Option<&str>, proj: &ProjectId) -> Result<String> {
    match self {
      Location::File(l) => l.read_value(files, root),
      Location::Tag(l) => Ok(l.read_value(tags, proj)),
      // The getter reads the working tree: at a past commit, the version is the one that its release recorded, if any.
      Location::Cmd(..) if let (Files::Commit(_), Some(recorded)) = (files, tags.latest(proj)) => Ok(recorded.clone()),
      Location::Cmd(getter, _) => getter.exec(root)
    }
  }

  pub fn is_optional(&self) -> bool { matches!(self, Location::File(FileLocation { optional: true, .. })) }

  #[cfg(test)]
  pub fn picker(&self) -> &Picker {
    match self {
      Location::File(l) => &l.picker,
      _ => panic!("Not a file location")
    }
  }
}

// A version location as written in the config: `Location::try_from` checks which keys go together. (Not a doc
// comment, which would end up in the JSON schema.)
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RawLocation {
  file: Option<String>,
  tags: Option<TagSpec>,
  json: Option<Parts>,
  yaml: Option<Parts>,
  toml: Option<Parts>,
  xml: Option<Parts>,
  pattern: Option<String>,
  format: Option<String>,
  optional: Option<bool>,
  get: Option<String>,
  set: Option<String>
}

/// The parts of a file to scan for the version, such as `package.version` or `[package, version]`.
#[derive(Deserialize)]
#[serde(transparent)]
struct Parts(#[serde(deserialize_with = "deser_parts")] Vec<Part>);

fn deser_parts<'de, D: Deserializer<'de>>(desr: D) -> std::result::Result<Vec<Part>, D::Error> {
  let parts = string_or_seq(desr, "a parts target", parse_path)?;
  if parts.is_empty() {
    return Err(de::Error::custom("empty parts target: it must name at least one key or index"));
  }
  Ok(parts)
}

impl JsonSchema for Parts {
  fn schema_name() -> Cow<'static, str> { "PartSpec".into() }

  fn json_schema(_gen: &mut SchemaGenerator) -> Schema {
    json_schema!({
      "type": ["string", "array"],
      "items": { "type": "string" }
    })
  }
}

impl TryFrom<RawLocation> for Location {
  type Error = String;

  fn try_from(raw: RawLocation) -> std::result::Result<Location, String> {
    let RawLocation { file, tags, json, yaml, toml, xml, pattern, format, optional, get, set } = raw;
    let picks = pattern.is_some() || json.is_some() || yaml.is_some() || toml.is_some() || xml.is_some();

    // Even `optional: false`: the key has no meaning there.
    if optional.is_some() && file.is_none() {
      return Err("only 'file' locations can be optional".into());
    }
    let optional = optional.unwrap_or(false);

    if let Some(file) = file {
      if tags.is_some() {
        return Err("can't have both 'file' and 'tags' for location".into());
      }
      if get.is_some() || set.is_some() {
        return Err("can't have both 'file' and 'get'/'set' for location".into());
      }
      let scans = [
        json.map(|Parts(p)| Picker::Json(JsonScanner::build(p))),
        yaml.map(|Parts(p)| Picker::Yaml(YamlScanner::build(p))),
        toml.map(|Parts(p)| Picker::Toml(TomlScanner::build(p))),
        xml.map(|Parts(p)| Picker::Xml(XmlScanner::build(p)))
      ];
      let mut scans = scans.into_iter().flatten();
      let scan = scans.next();
      if scans.next().is_some() {
        return Err("can't have more than one of 'json', 'yaml', 'toml' and 'xml' for location".into());
      }
      let picker = match (pattern, scan) {
        (Some(_), Some(_)) => return Err("can't have both 'pattern' and parts field".into()),
        (Some(pattern), None) => Picker::Line(LinePicker::new(&pattern).map_err(|e| format!("{:#}", e))?),
        (None, Some(scan)) => scan,
        (None, None) => Picker::File(FilePicker {})
      };
      Ok(Location::File(FileLocation { file, format, optional, picker }))
    } else if let Some(tags) = tags {
      if format.is_some() {
        Err("can't have 'format' in 'tags' location".into())
      } else if picks {
        Err("can't have 'pattern' or parts field in 'tags' location".into())
      } else if get.is_some() || set.is_some() {
        Err("can't have both 'tags' and 'get'/'set' for location".into())
      } else {
        Ok(Location::Tag(TagLocation { tags }))
      }
    } else if get.is_some() && set.is_some() && (picks || format.is_some()) {
      Err("can't have 'pattern', parts field or 'format' in 'get'/'set' location".into())
    } else {
      match (get, set) {
        (Some(get), Some(set)) => Ok(Location::Cmd(get.trim().into(), set.trim().into())),
        (Some(_), None) => Err("must have 'set' with 'get' for location".into()),
        (None, Some(_)) => Err("must have 'get' with 'set' for location".into()),
        (None, None) => Err("must have 'file', 'tags', or 'get'/'set' for location".into())
      }
    }
  }
}

impl JsonSchema for Location {
  fn schema_name() -> Cow<'static, str> { "Location".into() }

  fn json_schema(generator: &mut SchemaGenerator) -> Schema { RawLocation::json_schema(generator) }
}

#[derive(Clone, Debug)]
pub(super) struct TagLocation {
  tags: TagSpec
}

impl TagLocation {
  pub fn majors(&self) -> Option<&[u32]> { self.tags.majors() }

  fn read_value(&self, tags: &OldTags, proj: &ProjectId) -> String {
    tags.latest(proj).cloned().unwrap_or_else(|| self.tags.default_value())
  }
}

#[derive(Clone, Deserialize, JsonSchema, Debug)]
#[serde(untagged)]
enum TagSpec {
  DefaultTag(DefaultTagSpec),
  MajorTag(MajorTagSpec)
}

impl TagSpec {
  pub fn majors(&self) -> Option<&[u32]> {
    match self {
      TagSpec::DefaultTag(_) => None,
      TagSpec::MajorTag(mtag) => Some(mtag.majors())
    }
  }

  pub fn default_value(&self) -> String {
    match self {
      TagSpec::DefaultTag(spec) => spec.default.clone(),
      TagSpec::MajorTag(MajorTagSpec { majors }) => {
        let small = majors.iter().min().copied().unwrap_or(0);
        format!("{}.0.0", small)
      }
    }
  }
}

#[derive(Clone, Deserialize, JsonSchema, Debug)]
#[serde(deny_unknown_fields)]
struct DefaultTagSpec {
  default: String
}

#[derive(Clone, Deserialize, JsonSchema, Debug)]
#[serde(deny_unknown_fields)]
struct MajorTagSpec {
  majors: Vec<u32>
}

impl MajorTagSpec {
  pub fn majors(&self) -> &[u32] { &self.majors }
}

#[derive(Clone, Debug)]
pub(super) struct FileLocation {
  pub(super) file: String,
  pub(super) picker: Picker,
  pub(super) format: Option<String>,
  /// When set, a missing file or value is skipped with a warning instead of failing the release.
  pub(super) optional: bool
}

impl FileLocation {
  pub fn write_value(&self, write: &mut StateWrite, root: Option<&str>, vers: &str, id: &ProjectId) -> Result<()> {
    let file = rooted(root, &self.file);
    let val = self.format_vers(vers)?;
    let pick = PickPath::new(file, self.picker.clone(), self.optional, self.format.is_some());
    write.update_mark(pick, val, id);
    Ok(())
  }

  fn format_vers(&self, vers: &str) -> Result<String> {
    if let Some(format) = &self.format {
      let tmpl = ParserBuilder::with_stdlib().build()?.parse(format)?;
      let globals = liquid::object!({ "v": vers });
      Ok(tmpl.render(&globals)?)
    } else {
      Ok(vers.to_string())
    }
  }

  pub fn read_value(&self, files: &Files, root: Option<&str>) -> Result<String> {
    let file = rooted(root, &self.file);
    let data: String = files.read_file(&file)?;
    self.picker.find(&data).map(|m| m.into_value())
  }
}
