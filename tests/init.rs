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

/// Every kind of project init knows; a workspace's root Cargo.toml has no package, and a Go module inside another is
/// part of it.
#[test]
fn init_finds_every_kind_of_project() {
  let sb = Sandbox::local();
  sb.commit(
    "chore: seed",
    &[
      ("Cargo.toml", "[workspace]\nmembers = [\"crates/x\"]\n"),
      ("crates/x/Cargo.toml", "[package]\nname = \"x\"\nversion = \"0.3.0\"\n"),
      ("svc/go.mod", "module example.com/svc\n"),
      ("svc/inner/go.mod", "module example.com/svc/inner\n"),
      ("java/pom.xml", "<project><artifactId>app</artifactId><version>1.4.0</version></project>\n"),
      ("py/setup.py", "setup(name='pkg', version='2.0.1')\n"),
      ("gems/a/a.gemspec", "spec.name = \"alpha\"\nspec.version = \"1.2.3\"\n"),
      ("gems/b/b.gemspec", "spec.name = \"beta\"\nspec.version = Beta::VERSION\n"),
      ("gems/b/lib/b/version.rb", "VERSION = \"0.4.0\"\n")
    ]
  );

  sb.versio(&["-l", "none", "init"]);

  let show = sb.versio(&["-l", "none", "show"]);
  let mut projects: Vec<_> = show.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
  projects.sort();
  assert_eq!(projects, ["alpha : 1.2.3", "app : 1.4.0", "beta : 0.4.0", "pkg : 2.0.1", "svc : 0.0.0", "x : 0.3.0"]);
}

/// A gem whose version init can't find gets a placeholder to edit, with a warning.
#[test]
fn init_leaves_unfound_gem_versions_to_edit() {
  let sb = Sandbox::local();
  sb.commit(
    "chore: seed",
    &[
      ("c/c.gemspec", "spec.name = \"gamma\"\nspec.version = Gamma::VERSION\n"),
      ("d/d.gemspec", "spec.name = \"delta\"\nspec.version = compute_version\n")
    ]
  );

  let out = sb.run(&["-l", "none", "init"]);
  assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
  let config = sb.read(".versio.yaml");
  assert_eq!(config.matches("EDIT_ME").count(), 4, "{}", config);
}

#[test]
fn init_runs_once() {
  let sb = Sandbox::local();
  sb.commit("chore: seed", &[("README.md", "nothing to version\n")]);

  let out = sb.run(&["-l", "none", "init"]);
  assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
  assert!(String::from_utf8_lossy(&out.stdout).contains("No projects found."));

  let out = sb.run(&["-l", "none", "init"]);
  assert!(!out.status.success());
  assert!(String::from_utf8_lossy(&out.stderr).contains("Versio is already initialized."));
}

/// The ids follow the names of the files, not the order in which the file system lists them; the module at the top is a
/// project.
#[test]
fn init_is_deterministic_and_finds_the_top() {
  let sb = Sandbox::local();
  let files = ["go.mod", "e/go.mod", "d/main.tf", "c/Dockerfile", "b/x/go.mod", "a/y/go.mod"];
  sb.commit("chore: seed", &files.map(|f| (f, "")));

  sb.versio(&["-l", "none", "init"]);

  let show = sb.versio(&["-l", "none", "show"]);
  let names: Vec<_> = show.lines().map(|l| l.split_whitespace().next().unwrap()).collect();
  assert_eq!(names, ["y", "x", "docker", "terraform", "project"], "{}", sb.read(".versio.yaml"));
}

/// A terraform module at the top has no root to be named after.
#[test]
fn init_finds_terraform_at_the_top() {
  let sb = Sandbox::local();
  sb.commit("chore: seed", &[("main.tf", ""), ("infra/main.tf", "")]);
  sb.versio(&["-l", "none", "init"]);
  assert!(!sb.read(".versio.yaml").contains("root: \"\""), "{}", sb.read(".versio.yaml"));
  assert_eq!(sb.versio(&["-l", "none", "show"]).lines().count(), 2);
}

/// Manifests that hold no version of their own are left out, and named: the config must load.
#[test]
fn init_skips_what_it_cannot_version() {
  let sb = Sandbox::local();
  sb.commit(
    "chore: seed",
    &[
      ("a/package.json", "{ \"private\": true }"),
      ("b/package.json", "{ \"version\": \"1.0.0\" }"),
      ("c/package.json", "not json"),
      ("d/Cargo.toml", "[package]\nname = \"d\"\nversion.workspace = true\n"),
      ("e/Cargo.toml", "not toml"),
      ("f/pom.xml", "<project><artifactId>f</artifactId></project>"),
      ("g/setup.py", "setup(name='g')"),
      ("h/h.gemspec", "nothing"),
      ("i/pom.xml", "<project><artifactId>i</artifactId><version>1.0-SNAPSHOT</version></project>")
    ]
  );

  let out = sb.run(&["-l", "none", "init"]);

  let stderr = String::from_utf8_lossy(&out.stderr);
  assert!(out.status.success(), "{}", stderr);
  for skipped in ["a/package.json", "c/package.json", "d/Cargo.toml", "e/Cargo.toml", "f/pom.xml", "g/setup.py"] {
    assert!(stderr.contains(&format!("Warning: Skipping \"./{}\": ", skipped)), "{}: {}", skipped, stderr);
  }
  assert_eq!(stderr.matches("Skipping").count(), 8, "{}", stderr);
  assert_eq!(sb.versio(&["-l", "none", "show"]), "b : 1.0.0\n");
}
