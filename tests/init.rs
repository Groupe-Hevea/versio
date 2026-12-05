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

/// Projects found under the same name are named after their directory: a config can't have the same name twice.
#[test]
fn init_names_each_project_once() {
  let sb = Sandbox::local();
  sb.commit(
    "chore: seed",
    &[
      ("infra/prod/main.tf", "terraform {}\n"),
      ("infra/staging/main.tf", "terraform {}\n"),
      ("api/Dockerfile", "FROM scratch\n"),
      ("worker/Dockerfile", "FROM scratch\n"),
      ("a/package.json", "{ \"name\": \"web\", \"version\": \"1.0.0\" }\n"),
      ("b/package.json", "{ \"name\": \"web\", \"version\": \"2.0.0\" }\n"),
      ("c/package.json", "{ \"name\": \"both\", \"version\": \"3.0.0\" }\n"),
      ("c/Cargo.toml", "[package]\nname = \"both\"\nversion = \"3.0.0\"\n")
    ]
  );

  sb.versio(&["-l", "none", "init"]);

  // The generated configuration must load. The order of the projects is the one of the walk.
  let show = sb.versio(&["-l", "none", "show"]);
  let mut projects: Vec<_> = show.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
  projects.sort();
  let expected = [
    "both-c : 3.0.0",
    "both-c_2 : 3.0.0",
    "docker-api : 0.0.0",
    "docker-worker : 0.0.0",
    "terraform-infra/prod : 0.0.0",
    "terraform-infra/staging : 0.0.0",
    "web-a : 1.0.0",
    "web-b : 2.0.0"
  ];
  assert_eq!(projects, expected);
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
