//! A repository with major subprojects versioned by tags, and projects versioned in YAML and XML files.

mod common;

use common::Sandbox;

const CONFIG: &str = r#"options:
  prev_tag: "versio-prev"

projects:
  - name: "lib"
    id: 1
    root: "lib"
    tag_prefix: "lib"
    subs: {}
    version:
      tags:
        majors: [0, 1]

  - name: "chart"
    id: 2
    root: "chart"
    tag_prefix: "chart"
    version:
      file: "Chart.yaml"
      yaml: "version"

  - name: "java"
    id: 3
    root: "java"
    tag_prefix: "java"
    version:
      file: "pom.xml"
      xml: "project.version"

sizes:
  use_angular: true
"#;

const CHART: &str = "apiVersion: v2\nname: chart\nversion: 0.5.0 # chart version\nappVersion: \"1.0\"\n";
const POM: &str = "<?xml version=\"1.0\"?>\n<project>\n  <parent><version>9.9.9</version></parent>\n  \
                   <version>1.4.2</version>\n</project>\n";

/// `lib` has a `v2` subdirectory: `lib` covers majors 0 and 1, and `lib/v2` major 2. Versions held by tags are read
/// from the tags after versio-prev, else from its annotation, as a previous release would have left them.
fn seed(sb: &Sandbox) {
  sb.commit(
    "chore: initial import",
    &[
      (".versio.yaml", CONFIG),
      ("lib/src.txt", "lib\n"),
      ("lib/v2/src.txt", "lib v2\n"),
      ("chart/Chart.yaml", CHART),
      ("java/pom.xml", POM)
    ]
  );
  sb.git(&["tag", "-a", "-m", r#"{"versions":{"1 [0, 1]":"1.2.0","1 [2]":"2.0.3"}}"#, "versio-prev"]);
  sb.git(&["tag", "lib-v1.2.0"]);
  sb.git(&["tag", "lib-v2.0.3"]);
  sb.git(&["tag", "chart-v0.5.0"]);
  sb.git(&["tag", "java-v1.4.2"]);
}

#[test]
fn subs_and_file_formats() {
  // Commits created by versio itself carry the current time, so their hashes vary between runs.
  let mut settings = insta::Settings::clone_current();
  settings.add_filter(r"commit [0-9a-f]{7}", "commit [hash]");
  let _guard = settings.bind_to_scope();

  let sb = Sandbox::local();
  seed(&sb);
  sb.commit("feat: lib learns a trick", &[("lib/src.txt", "lib trick\n")]);
  sb.commit("fix: lib v2 stops crashing", &[("lib/v2/src.txt", "lib v2 fixed\n")]);
  sb.commit("feat!: chart drops a value", &[("chart/values.yaml", "a: 1\n")]);
  sb.commit("fix: java edge case", &[("java/Main.java", "class Main {}\n")]);

  insta::assert_snapshot!("show", sb.versio(&["-l", "local", "show", "--wide"]));
  insta::assert_snapshot!("plan", sb.versio(&["-l", "local", "plan"]));
  insta::assert_snapshot!("release", sb.versio(&["-l", "local", "release"]));
  insta::assert_snapshot!("tags", sb.tags());
  insta::assert_snapshot!("files", format!("{}{}", sb.read("chart/Chart.yaml"), sb.read("java/pom.xml")));
  assert_eq!(sb.git(&["status", "--porcelain"]), "", "release must leave a clean tree");
  insta::assert_snapshot!("show_after", sb.versio(&["-l", "local", "show", "--wide"]));
}

#[test]
fn major_outside_the_sub_is_refused() {
  let sb = Sandbox::local();
  seed(&sb);
  // A breaking change would take `lib` to 2.0.0, which belongs to `lib/v2`.
  sb.commit("feat!: lib breaks", &[("lib/src.txt", "lib broken\n")]);

  let out = sb.run(&["-l", "local", "release"]);
  assert!(!out.status.success());
  insta::assert_snapshot!("refused", String::from_utf8_lossy(&out.stderr));
  assert!(!sb.tags().contains("lib-v2.0.0"));
}

/// A project new since the previous release, versioned by the tags of major 1, though the annotation of the previous
/// release still has it at 10.0.0 (from before it was dropped, say). The plan reports it, as the release refuses it.
#[test]
fn new_project_outside_its_majors() {
  let sb = Sandbox::local();
  sb.commit("chore: initial import", &[(".versio.yaml", "projects: []\nsizes:\n  use_angular: true\n")]);
  sb.git(&["tag", "-a", "-m", r#"{"versions":{"1":"10.0.0"}}"#, "versio-prev"]);
  let config =
    "projects:\n  - name: lib\n    id: 1\n    root: lib\n    tag_prefix: lib\n    version:\n      tags:\n        \
     majors: [1]\nsizes:\n  use_angular: true\n";
  sb.commit("feat: lib appears", &[(".versio.yaml", config), ("lib/src.txt", "lib\n")]);

  let plan = sb.versio(&["-l", "local", "plan"]);
  assert!(plan.contains("  ! Illegal size change for restricted project 1.\n"), "{}", plan);

  let out = sb.run(&["-l", "local", "release"]);
  assert!(!out.status.success());
  let stderr = String::from_utf8_lossy(&out.stderr);
  assert!(stderr.contains("Illegal version 10.0.0 for restricted project \"1\" with majors [1]."), "{}", stderr);
}

/// A reading command reads the working tree as it is: an untracked major subdirectory shows up as a project. A
/// release refuses it, as it would commit it.
#[test]
fn untracked_major_is_read_but_not_released() {
  let sb = Sandbox::local();
  seed(&sb);
  sb.write("lib/v3/src.txt", "lib v3\n");

  let show = sb.versio(&["-l", "local", "show", "--wide"]);
  assert!(show.contains("lib/v3"), "{}", show);
  let out = sb.run(&["-l", "local", "release"]);
  assert!(String::from_utf8_lossy(&out.stderr).contains("lib/v3/src.txt is untracked"));
}

/// The labels of a project are those of its subprojects.
#[test]
fn subs_keep_the_labels() {
  let sb = Sandbox::local();
  sb.write("lib/v2/x", "x\n");
  let config = "projects:\n  - name: lib\n    id: 1\n    root: lib\n    tag_prefix: lib\n    labels: go\n    subs: \
                {}\n    version:\n      tags:\n        default: \"0.0.0\"\n";
  sb.commit("chore: seed", &[(".versio.yaml", config)]);
  let info = sb.versio(&["-l", "local", "info", "-l", "go", "-N"]);
  assert_eq!(info, "[{\"name\":\"lib\"},{\"name\":\"lib/v2\"}]\n");
}

/// The root of a project moves in a commit, and its config follows in the next one.
#[test]
fn root_moved_before_the_config() {
  let config = |root: &str| {
    format!(
      "projects:\n  - name: lib\n    id: 1\n    root: {}\n    tag_prefix: lib\n    subs: {{}}\n    version:\n      \
       tags:\n        default: \"0.0.0\"\nsizes:\n  use_angular: true\n",
      root
    )
  };
  let sb = Sandbox::local();
  sb.commit("chore: seed", &[(".versio.yaml", &config("old")), ("old/x", "x\n")]);
  sb.git(&["tag", "-a", "-m", r#"{"versions":{}}"#, "versio-prev"]);
  sb.git(&["mv", "old", "new"]);
  sb.commit("feat: move", &[]);
  sb.commit("chore: follow", &[(".versio.yaml", &config("new"))]);

  let out = sb.run(&["-l", "local", "plan"]);
  assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
  assert!(
    String::from_utf8_lossy(&out.stdout).starts_with("lib : minor\n"),
    "{}",
    String::from_utf8_lossy(&out.stdout)
  );
}
