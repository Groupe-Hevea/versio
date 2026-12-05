//! The JSON schema of the configuration file, which editors use to validate `.versio.yaml`.

mod common;

use common::Sandbox;

#[test]
fn schema_is_stable() {
  let sb = Sandbox::local();
  insta::assert_snapshot!("schema", sb.versio(&["schema"]));
}
