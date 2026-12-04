//! End-to-end release scenarios, modelled on how allopneus-ci drives versio.

mod common;

use common::Sandbox;

const CONFIG: &str = include_str!("fixtures/monorepo.versio.yaml");
const CHANGELOG_TMPL: &str = include_str!("fixtures/changelog.liquid");

/// The initial state of a small monorepo: a workflows project that depends on action alpha, and action beta.
fn seed(sb: &Sandbox) {
  sb.commit(
    "chore: initial import",
    &[
      (".versio.yaml", CONFIG),
      ("changelog.liquid", CHANGELOG_TMPL),
      ("Version.toml", "[package]\nversion = \"1.0.0\"\n"),
      ("wf/main.yml", "steps:\n  - uses: ./actions/alpha # v0.1.0\n"),
      ("actions/alpha/Version.toml", "[package]\nversion = \"0.1.0\"\n"),
      ("actions/alpha/README.md", "uses: acme/ci/actions/alpha@alpha/v0.1.0\n"),
      ("actions/alpha/action.sh", "echo alpha\n"),
      ("actions/beta/package.json", "{\n  \"name\": \"beta\",\n  \"version\": \"0.3.0\"\n}\n"),
      ("actions/beta/index.js", "console.log('beta');\n")
    ]
  );
  sb.git(&["tag", "-a", "-m", r#"{"versions":{}}"#, "versio-prev"]);
  sb.git(&["tag", "alpha/v0.1.0"]);
  sb.git(&["tag", "beta/v0.3.0"]);
  sb.git(&["tag", "v1.0.0"]);
}

fn feature_work(sb: &Sandbox) {
  sb.commit("feat: alpha learns a trick", &[("actions/alpha/action.sh", "echo alpha trick\n")]);
  sb.commit("fix: beta stops crashing", &[("actions/beta/index.js", "console.log('beta fixed');\n")]);
  sb.commit("docs: unrelated readme", &[("README.md", "hello\n")]);
}

fn snapshot_files(sb: &Sandbox) -> String {
  [
    "Version.toml",
    "wf/main.yml",
    "CHANGELOG.md",
    "actions/alpha/Version.toml",
    "actions/alpha/README.md",
    "actions/alpha/CHANGELOG.md",
    "actions/beta/package.json"
  ]
  .iter()
  .map(|f| format!("=== {}\n{}", f, std::fs::read_to_string(sb.work.join(f)).unwrap_or_else(|_| "<absent>\n".into())))
  .collect()
}

#[test]
fn read_only_commands() {
  let sb = Sandbox::local();
  seed(&sb);
  feature_work(&sb);

  insta::assert_snapshot!("check", sb.versio(&["-l", "local", "check"]));
  insta::assert_snapshot!("show", sb.versio(&["-l", "local", "show"]));
  insta::assert_snapshot!("get_alpha", sb.versio(&["-l", "local", "get", "-i", "1", "-v"]));
  insta::assert_snapshot!(
    "info_json",
    sb.versio(&["-l", "local", "info", "--all", "-N", "-T", "-V", "-F", "-R", "-I"])
  );
  insta::assert_snapshot!("plan", sb.versio(&["-l", "local", "plan"]));
  insta::assert_snapshot!("files", sb.versio(&["-l", "local", "files"]));
}

#[test]
fn local_release_then_second_release() {
  // Commits created by versio itself carry the current time, so their hashes vary between runs.
  let mut settings = insta::Settings::clone_current();
  settings.add_filter(r"commit [0-9a-f]{7}", "commit [hash]");
  let _guard = settings.bind_to_scope();

  let sb = Sandbox::local();
  seed(&sb);
  feature_work(&sb);

  insta::assert_snapshot!("release1_output", sb.versio(&["-l", "local", "release"]));
  insta::assert_snapshot!("release1_files", snapshot_files(&sb));
  insta::assert_snapshot!("release1_tags", sb.tags());
  insta::assert_snapshot!("release1_log", sb.log());
  assert_eq!(sb.git(&["status", "--porcelain"]), "", "release must leave a clean tree");

  sb.commit("fix: alpha edge case", &[("actions/alpha/action.sh", "echo alpha trick fixed\n")]);
  insta::assert_snapshot!("release2_plan", sb.versio(&["-l", "local", "plan"]));
  insta::assert_snapshot!("release2_output", sb.versio(&["-l", "local", "release"]));
  insta::assert_snapshot!("release2_files", snapshot_files(&sb));
  insta::assert_snapshot!("release2_tags", sb.tags());

  insta::assert_snapshot!("release3_noop", sb.versio(&["-l", "local", "release"]));
}

#[test]
fn dry_run_changes_nothing() {
  let sb = Sandbox::local();
  seed(&sb);
  feature_work(&sb);
  let before = (sb.tags(), sb.log(), snapshot_files(&sb));
  sb.versio(&["-l", "local", "release", "--dry-run"]);
  assert_eq!(before, (sb.tags(), sb.log(), snapshot_files(&sb)));
}

#[test]
fn remote_release_pushes_branch_and_tags() {
  let sb = Sandbox::with_remote();
  seed(&sb);
  feature_work(&sb);
  sb.git(&["push", "-q", "origin", "main", "--tags"]);

  sb.versio(&["-l", "remote", "release"]);

  assert_eq!(sb.git(&["rev-parse", "HEAD"]), sb.remote_git(&["rev-parse", "main"]), "branch pushed");
  assert_eq!(sb.tags(), sb.remote_tags(), "tags pushed");
  insta::assert_snapshot!("remote_tags", sb.remote_tags());
}

#[test]
fn remote_release_picks_up_remote_commits() {
  let sb = Sandbox::with_remote();
  seed(&sb);
  sb.git(&["push", "-q", "origin", "main", "--tags"]);

  // Someone else pushes a feature; our clone is behind.
  let other = sb.work.with_file_name("other");
  std::process::Command::new("git")
    .args(["clone", "-q", sb.remote.as_ref().unwrap().to_str().unwrap(), other.to_str().unwrap()])
    .status()
    .unwrap();
  std::fs::write(other.join("actions/beta/index.js"), "console.log('remote feature');\n").unwrap();
  for args in [
    vec!["-c", "user.name=Other", "-c", "user.email=o@example.com", "commit", "-qam", "feat: beta remote feature"],
    vec!["push", "-q", "origin", "main"]
  ] {
    assert!(std::process::Command::new("git").current_dir(&other).args(&args).status().unwrap().success());
  }

  sb.versio(&["-l", "remote", "release"]);
  insta::assert_snapshot!("remote_pull_tags", sb.remote_tags());
}

#[test]
fn unclean_tree_is_refused() {
  let sb = Sandbox::local();
  seed(&sb);
  feature_work(&sb);
  sb.write("actions/alpha/action.sh", "dirty\n");
  let out = sb.run(&["-l", "local", "release"]);
  assert!(!out.status.success());
}

#[test]
fn rejected_push_publishes_nothing() {
  let sb = Sandbox::with_remote();
  seed(&sb);
  feature_work(&sb);
  sb.git(&["push", "-q", "origin", "main", "--tags"]);
  let remote_head = sb.remote_git(&["rev-parse", "main"]);
  let remote_tags = sb.remote_tags();

  // The remote refuses to move versio-prev, as a concurrent release would make it do.
  let hook = sb.remote.as_ref().unwrap().join("hooks/update");
  std::fs::write(&hook, "#!/bin/sh\n[ \"$1\" = refs/tags/versio-prev ] && exit 1\nexit 0\n").unwrap();
  #[cfg(unix)]
  {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
  }

  let out = sb.run(&["-l", "remote", "release"]);
  assert!(!out.status.success(), "the release must fail");
  assert_eq!(sb.remote_git(&["rev-parse", "main"]), remote_head, "branch must not move");
  assert_eq!(sb.remote_tags(), remote_tags, "no tag must be published");
}

#[test]
fn release_commits_only_what_it_changed() {
  let sb = Sandbox::local();
  // A post-write hook leaves a build artifact behind: it must not end up in the release commit.
  let config = CONFIG.replace(
    "    root: \"actions/beta\"\n",
    "    root: \"actions/beta\"\n    hooks:\n      post_write: \"echo artifact > generated.tmp\"\n"
  );
  seed(&sb);
  sb.commit("chore: add a hook", &[(".versio.yaml", &config)]);
  feature_work(&sb);

  sb.versio(&["-l", "local", "release"]);

  assert_eq!(sb.git(&["status", "--porcelain"]), "?? actions/beta/generated.tmp\n");
  let committed = sb.git(&["show", "--name-only", "--format=", "HEAD"]);
  assert!(committed.contains("actions/beta/package.json"), "{}", committed);
  assert!(!committed.contains("generated.tmp"), "{}", committed);
}

#[test]
fn remote_release_over_ssh() {
  // allopneus-ci checks out with an ssh key: versio must fetch with gitoxide and push with git over ssh.
  let sb = Sandbox::with_ssh_remote();
  seed(&sb);
  feature_work(&sb);
  sb.git(&["push", "-q", "origin", "main", "--tags"]);
  // Behind the remote by one commit, to exercise the fetch and fast-forward.
  sb.git(&["reset", "-q", "--hard", "HEAD~1"]);

  sb.versio(&["-l", "remote", "release"]);

  assert_eq!(sb.git(&["rev-parse", "HEAD"]), sb.remote_git(&["rev-parse", "main"]), "branch pushed");
  assert_eq!(sb.tags(), sb.remote_tags(), "tags pushed");
  assert_eq!(sb.git(&["log", "-1", "--format=%an <%ae>"]), "Versio <noreply@versio.invalid>\n");
}

#[test]
fn setter_receives_the_version_as_one_argument() {
  let sb = Sandbox::local();
  let config = r#"options:
  prev_tag: "versio-prev"
projects:
  - name: tool
    id: 1
    tag_prefix: ""
    version:
      get: "cat ver.txt"
      set: "printf '%s|%s' \"$#\" > ver.txt"
sizes:
  use_angular: true
"#;
  sb.commit("chore: seed", &[(".versio.yaml", config), ("ver.txt", "0.1.0")]);
  sb.git(&["tag", "-a", "-m", r#"{"versions":{}}"#, "versio-prev"]);
  sb.commit("feat: something", &[("src.txt", "x\n")]);

  sb.versio(&["-l", "local", "release"]);

  // One argument: the version, after the command's own words.
  assert_eq!(sb.read("ver.txt"), "1|0.2.0");
  assert_eq!(sb.git(&["status", "--porcelain"]), "", "setter changes are committed");
}

#[test]
fn floating_tags_and_optional_also() {
  let sb = Sandbox::with_remote();
  let config = CONFIG.replace(
    "    tag_prefix: \"alpha\"\n",
    "    tag_prefix: \"alpha\"\n    floating_tags: [major, minor]\n"
  ).replace(
    "        pattern: 'uses: acme/ci/actions/alpha@alpha/v(\\d+\\.\\d+\\.\\d+)'\n",
    "        pattern: 'uses: acme/ci/actions/alpha@alpha/v(\\d+\\.\\d+\\.\\d+)'\n      \
     - file: \"USAGE.md\"\n        pattern: 'v(\\d+\\.\\d+\\.\\d+)'\n        optional: true\n      \
     - file: \"absent.md\"\n        pattern: 'v(\\d+\\.\\d+\\.\\d+)'\n        optional: true\n"
  );
  assert_ne!(config, CONFIG);
  seed(&sb);
  sb.commit("chore: floating tags", &[(".versio.yaml", &config), ("actions/alpha/USAGE.md", "no version here\n")]);
  feature_work(&sb);
  sb.git(&["push", "-q", "origin", "main", "--tags"]);

  sb.versio(&["-l", "remote", "release"]);
  let first = sb.git(&["rev-parse", "alpha/v0.2.0^{commit}"]);
  for floating in ["alpha/v0", "alpha/v0.2"] {
    assert_eq!(sb.git(&["rev-parse", &format!("{}^{{commit}}", floating)]), first, "{} follows the release", floating);
  }

  sb.commit("fix: alpha edge case", &[("actions/alpha/action.sh", "echo alpha fixed\n")]);
  sb.git(&["push", "-q", "origin", "main"]);
  sb.versio(&["-l", "remote", "release"]);
  let second = sb.git(&["rev-parse", "alpha/v0.2.1^{commit}"]);
  assert_ne!(first, second);
  for floating in ["alpha/v0", "alpha/v0.2"] {
    assert_eq!(
      sb.remote_git(&["rev-parse", &format!("{}^{{commit}}", floating)]),
      second,
      "{} moved on the remote",
      floating
    );
  }
  assert_eq!(sb.tags(), sb.remote_tags());
  assert_eq!(sb.read("actions/alpha/USAGE.md"), "no version here\n");
}
