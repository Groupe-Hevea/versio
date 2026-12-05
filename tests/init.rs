//! `versio init` on small repositories.

mod common;

use common::Sandbox;

#[test]
fn init_writes_a_valid_config() {
  let sb = Sandbox::local();
  sb.commit(
    "chore: seed",
    &[
      ("web/package.json", "{\n  \"name\": \"web \\\"quoted\\\"\",\n  \"version\": \"1.2.3\"\n}\n"),
      ("infra/main.tf", "terraform {}\n"),
      (".gitignore", "/target\n/.versio-paused")
    ]
  );

  sb.versio(&["-l", "none", "init"]);

  let config = sb.read(".versio.yaml");
  assert!(config.contains(r#"name: "web \"quoted\"""#), "{}", config);
  assert!(config.contains("  - name: \"terraform\"\n    root: \"infra\""), "terraform module detected: {}", config);
  // The generated configuration must load.
  insta::assert_snapshot!("init_show", sb.versio(&["-l", "none", "show"]));
  assert_eq!(sb.read(".gitignore"), "/target\n/.versio-paused", "no duplicate ignore line");
}

/// The root of a cargo workspace has no package, so no version: its members are the projects.
#[test]
fn init_skips_a_cargo_workspace_root() {
  let sb = Sandbox::local();
  sb.commit(
    "chore: seed",
    &[
      ("Cargo.toml", "[workspace]\nmembers = [\"app\"]\n"),
      ("app/Cargo.toml", "[package]\nname = \"app\"\nversion = \"0.3.0\"\n")
    ]
  );

  sb.versio(&["-l", "none", "init"]);

  assert_eq!(sb.versio(&["-l", "none", "show"]), "app : 0.3.0\n");
}
