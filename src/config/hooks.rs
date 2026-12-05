//! The commands run at some steps of a release.

use crate::errors::Result;
use crate::shell::bash;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashMap;

/// The hooks versio runs; serialized for the default value in the JSON schema.
const HOOKS: [&str; 1] = ["post_write"];

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(try_from = "HashMap<String, Hook>", into = "HashMap<String, Hook>")]
pub struct HookSet {
  pub(super) hooks: HashMap<String, Hook>
}

impl TryFrom<HashMap<String, Hook>> for HookSet {
  type Error = String;

  fn try_from(hooks: HashMap<String, Hook>) -> std::result::Result<HookSet, String> {
    match hooks.keys().find(|k| !HOOKS.contains(&k.as_str())) {
      Some(unknown) => Err(format!("unknown hook `{}`, expected one of: {}", unknown, HOOKS.join(", "))),
      None => Ok(HookSet { hooks })
    }
  }
}

impl From<HookSet> for HashMap<String, Hook> {
  fn from(set: HookSet) -> HashMap<String, Hook> { set.hooks }
}

impl HookSet {
  pub fn execute(&self, which: &str, root: &Option<&String>) -> Result<()> {
    if let Some(hook) = self.hooks.get(which) {
      hook.execute(root)?;
    }

    Ok(())
  }

  pub fn execute_post_write(&self, root: &Option<&String>) -> Result<()> { self.execute("post_write", root) }
}

impl JsonSchema for HookSet {
  fn schema_name() -> Cow<'static, str> { "HookSet".into() }

  fn json_schema(generator: &mut SchemaGenerator) -> Schema {
    json_schema!({
      "type": "object",
      "properties": { "post_write": generator.subschema_for::<Hook>() },
      "additionalProperties": false
    })
  }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(transparent)]
pub struct Hook {
  pub(super) cmd: String
}

impl Hook {
  pub fn execute(&self, root: &Option<&String>) -> Result<()> {
    let status = bash(&self.cmd, root.map(String::as_str), &[]).status()?;
    if !status.success() {
      bail!("Unable to run hook {}.", self.cmd);
    } else {
      Ok(())
    }
  }
}

impl JsonSchema for Hook {
  fn schema_name() -> Cow<'static, str> { "Hook".into() }
  fn json_schema(_gen: &mut SchemaGenerator) -> Schema { json_schema!({ "type": "string" }) }
}
