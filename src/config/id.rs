//! The ids of the projects.

use super::project::SubExtent;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::ser::Serializer;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fmt;

/// How the command line names a project.
pub enum Ident {
  Id(u32),
  /// A part of its name.
  Partial(String),
  /// Its whole name.
  Exact(String),
  /// The only project of the config.
  Solo
}

#[derive(Hash, Debug, Eq, PartialEq, Ord, PartialOrd, Clone, Deserialize)]
#[serde(try_from = "RawProjectId")]
pub struct ProjectId {
  id: u32,
  majors: Vec<u32>
}

impl ProjectId {
  pub fn new(id: u32, majors: Vec<u32>) -> ProjectId { ProjectId { id, majors } }
  pub fn from_id(id: u32) -> ProjectId { ProjectId { id, majors: Vec::new() } }

  /// Whether the id has no majors, as the id of a project that isn't a subproject.
  pub(super) fn is_plain(&self) -> bool { self.majors.is_empty() }

  pub(super) fn expand(&self, sub: &SubExtent) -> ProjectId {
    assert!(self.majors.is_empty(), "ProjectId {} expanding.", self);
    ProjectId { id: self.id, majors: sub.majors().to_vec() }
  }
}

impl fmt::Display for ProjectId {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    if self.majors.is_empty() { write!(f, "{}", self.id) } else { write!(f, "{} {:?}", self.id, self.majors) }
  }
}

impl Serialize for ProjectId {
  fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
    if self.majors.is_empty() {
      serializer.serialize_u32(self.id)
    } else {
      serializer.serialize_str(&format!("{} {:?}", self.id, self.majors))
    }
  }
}

/// A project id as written in the config: a number, or a string such as `1 [2, 3]`, as written by `Display`.
#[derive(Deserialize)]
#[serde(untagged, expecting = "a project id must be a number, or a string such as \"1\" or \"1 [2, 3]\"")]
enum RawProjectId {
  Number(i64),
  Text(String)
}

impl TryFrom<RawProjectId> for ProjectId {
  type Error = String;

  fn try_from(raw: RawProjectId) -> std::result::Result<ProjectId, String> {
    match raw {
      RawProjectId::Number(v) => {
        u32::try_from(v).map(ProjectId::from_id).map_err(|_| format!("invalid project id {}", v))
      }
      RawProjectId::Text(v) => parse_project_id(&v).ok_or_else(|| format!("invalid project id \"{}\"", v))
    }
  }
}

fn parse_project_id(v: &str) -> Option<ProjectId> {
  let (id, majors) = match v.split_once(' ') {
    Some((id, majors)) => (id, Some(majors)),
    None => (v, None)
  };
  let id = id.parse().ok()?;
  let Some(majors) = majors else { return Some(ProjectId::from_id(id)) };
  let majors = majors.strip_prefix('[')?.strip_suffix(']')?;
  let majors = majors.split(',').map(|m| m.trim().parse()).collect::<std::result::Result<Vec<u32>, _>>().ok()?;
  Some(ProjectId::new(id, majors))
}

impl JsonSchema for ProjectId {
  fn schema_name() -> Cow<'static, str> { "ProjectId".into() }

  fn json_schema(_gen: &mut SchemaGenerator) -> Schema { json_schema!({ "type": ["number", "string"] }) }
}
