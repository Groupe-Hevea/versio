//! The `sizes` section: the size of each kind of commit.

use crate::version::Size;
use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::Deserialize;
use serde::de::{self, Deserializer};
use std::collections::HashMap;

// The `sizes` section: the commit types (kinds) of each size, and whether to add the angular ones.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RawSizes {
  use_angular: Option<bool>,
  fail: Option<Vec<String>>,
  major: Option<Vec<String>>,
  minor: Option<Vec<String>>,
  patch: Option<Vec<String>>,
  none: Option<Vec<String>>,
  empty: Option<Vec<String>>
}

impl RawSizes {
  /// Maps each kind, lowercased, to its size.
  fn into_sizes(self) -> std::result::Result<HashMap<String, Size>, String> {
    let mut result = HashMap::new();
    let sizes = [
      (Size::Fail, self.fail),
      (Size::Major, self.major),
      (Size::Minor, self.minor),
      (Size::Patch, self.patch),
      (Size::None, self.none),
      (Size::Empty, self.empty)
    ];
    for (size, kinds) in sizes {
      for kind in kinds.unwrap_or_default() {
        let kind = kind.to_lowercase();
        if result.contains_key(&kind) {
          return Err(format!("Duplicated kind \"{}\".", kind));
        }
        result.insert(kind, size);
      }
    }

    // Based on [angular.js](https://github.com/angular/angular.js/blob/master/DEVELOPERS.md#type) and
    // [angular](https://github.com/angular/angular/blob/master/CONTRIBUTING.md#type)
    if self.use_angular.unwrap_or(false) {
      insert_angular(&mut result);
    }

    Ok(result)
  }
}

pub(super) fn deser_sizes<'de, D: Deserializer<'de>>(desr: D) -> std::result::Result<HashMap<String, Size>, D::Error> {
  RawSizes::deserialize(desr)?.into_sizes().map_err(de::Error::custom)
}

pub(super) fn schema_sizes(generator: &mut SchemaGenerator) -> Schema { RawSizes::json_schema(generator) }

pub(super) fn insert_angular(result: &mut HashMap<String, Size>) {
  insert_if_missing(result, "!", Size::Major);
  insert_if_missing(result, "feat", Size::Minor);
  insert_if_missing(result, "fix", Size::Patch);
  insert_if_missing(result, "revert", Size::Patch);
  insert_if_missing(result, "docs", Size::None);
  insert_if_missing(result, "style", Size::None);
  insert_if_missing(result, "refactor", Size::None);
  insert_if_missing(result, "perf", Size::None);
  insert_if_missing(result, "test", Size::None);
  insert_if_missing(result, "chore", Size::None);
  insert_if_missing(result, "build", Size::None);
  insert_if_missing(result, "ci", Size::None);
}

fn insert_if_missing(result: &mut HashMap<String, Size>, key: &str, val: Size) {
  if !result.contains_key(key) {
    result.insert(key.to_string(), val);
  }
}
