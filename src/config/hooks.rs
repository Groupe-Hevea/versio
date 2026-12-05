//! The commands run at some steps of a release.

use crate::errors::Result;
use crate::shell::bash;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashMap;

/// Serialized for the default value in the JSON schema.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(transparent)]
pub struct HookSet {
  pub(super) hooks: HashMap<String, Hook>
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
      "additionalProperties": generator.subschema_for::<Hook>()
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
