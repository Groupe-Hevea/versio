//! End-to-end snapshots of the commands and options that the release scenarios don't reach.

mod common;

use common::Sandbox;
use common::monorepo::{CONFIG, feature_work, seed, snapshot_files};

fn monorepo() -> Sandbox {
  let sb = Sandbox::local();
  seed(&sb);
  feature_work(&sb);
  sb
}

#[test]
fn read_only_commands() {
  let sb = Sandbox::local();
  let config = CONFIG.replace("    root: \"actions/beta\"\n", "    root: \"actions/beta\"\n    labels: [js, action]\n");
  assert_ne!(config, CONFIG);
  seed(&sb);
  sb.commit("chore: label beta", &[(".versio.yaml", &config)]);
  feature_work(&sb);

  insta::assert_snapshot!("show_prev", sb.versio(&["-l", "local", "show", "--prev"]));
  insta::assert_snapshot!("get_prev", sb.versio(&["-l", "local", "get", "--prev", "-i", "1"]));
  // The changelog is dated with the current day.
  insta::with_settings!({ filters => vec![(r#""date": "\d{4}-\d{2}-\d{2}""#, r#""date": "[date]""#)] }, {
    insta::assert_snapshot!("plan_json", sb.versio(&["-l", "local", "plan", "-t", "builtin:json", "-i", "1"]));
  });
  insta::assert_snapshot!("info_label", sb.versio(&["-l", "local", "info", "-l", "js", "-N", "-V"]));
  insta::assert_snapshot!("changes", sb.versio(&["-l", "local", "changes"]));
  insta::assert_snapshot!("diff_unchanged", sb.versio(&["-l", "local", "diff"]));
}

/// A history long enough to be diffed on several threads is planned as one diffed commit by commit: each commit in
/// the changelog of the project it changed.
#[test]
fn long_history_is_planned_whole() {
  let sb = monorepo();
  let projects = ["actions/alpha/action.sh", "actions/beta/index.js", "README.md"];
  sb.commit_many(1500, |n| projects[n % 3].to_string(), |n| format!("fix: change {}", n));
  let plan = sb.versio(&["-l", "local", "plan"]);
  let changes = |project: &str| -> Vec<usize> {
    let section = plan.split_once(&format!("\n{} : ", project)).unwrap().1.lines().skip(1);
    let section = section.take_while(|l| l.starts_with(' '));
    section.filter_map(|l| l.split_once(": fix: change ")).map(|(_, n)| n.parse().unwrap()).collect()
  };
  assert_eq!(changes("alpha"), (0 .. 1500).rev().filter(|n| n % 3 == 0).collect::<Vec<_>>());
  assert_eq!(changes("beta"), (0 .. 1500).rev().filter(|n| n % 3 == 1).collect::<Vec<_>>());
}

/// Out of a repository, versio looks for the config from the current directory up.
#[test]
fn config_is_found_in_a_parent_directory_out_of_a_repository() {
  let sb = Sandbox::plain();
  sb.write(".versio.yaml", "projects:\n  - name: p\n    id: 1\n    version: { file: VERSION }\n");
  sb.write("VERSION", "1.2.3\n");
  sb.write("a/b/notes.txt", "");
  let out = sb.run_in("a/b", &["show"], &[]);
  assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
  assert_eq!(String::from_utf8_lossy(&out.stdout), "p : 1.2.3\n");
}

/// A reader that goes away, as `head` does once it has its lines, ends the output quietly: no panic.
#[test]
fn closed_output_ends_quietly() {
  let sb = monorepo();
  for args in [&["-l", "local", "plan"][..], &["-l", "local", "show"], &["schema"]] {
    let out = sb.run_closed_stdout(args);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && stderr.is_empty(), "versio {:?}: {}\n{}", args, out.status, stderr);
  }
}

/// A version that commands get and set: the previous one is the one that versio-prev recorded, not the current one.
#[test]
fn prev_of_a_command_location() {
  let sb = Sandbox::local();
  let config = "projects:\n  - name: app\n    id: 1\n    tag_prefix: app\n    version:\n      get: cat VERSION\n      \
                set: tee VERSION\nsizes:\n  use_angular: true\n";
  sb.commit("chore: seed", &[(".versio.yaml", config), ("VERSION", "1.0.0\n")]);
  sb.git(&["tag", "-a", "-m", r#"{"versions":{"1":"1.0.0"}}"#, "versio-prev"]);
  sb.commit("feat: app grows", &[("VERSION", "1.1.0\n")]);

  assert_eq!(sb.versio(&["-l", "local", "show"]), "app : 1.1.0\n");
  assert_eq!(sb.versio(&["-l", "local", "show", "--prev"]), "app : 1.0.0\n");
  assert_eq!(sb.versio(&["-l", "local", "get", "--prev", "-i", "1", "-v"]), "1.0.0\n");
  // Bumped by hand already: the release only tags it.
  assert_eq!(
    sb.versio(&["-l", "local", "release", "--show-all"]),
    "  app : no change: already 1.0.0 -> 1.1.0\nRelease complete.\n"
  );
}

#[test]
fn diff_against_prev() {
  let sb = Sandbox::local();
  seed(&sb);
  // Rename alpha, drop workflows, add gamma, and raise beta by hand.
  let config = CONFIG
    .replacen("  - name: \"workflows\"\n", "  - name: \"gamma\"\n", 1)
    .replace("    id: 0\n", "    id: 3\n")
    .replace("  - name: \"alpha\"\n", "  - name: \"alpha-action\"\n");
  sb.commit(
    "chore: reshape",
    &[
      (".versio.yaml", &config),
      ("actions/beta/package.json", "{\n  \"name\": \"beta\",\n  \"version\": \"0.4.0\"\n}\n")
    ]
  );
  insta::assert_snapshot!("diff", sb.versio(&["-l", "local", "diff"]));
}

/// Each commit is matched against the projects of its own config, even when a later config is the same as an earlier
/// one.
#[test]
fn plan_reads_the_config_of_each_commit() {
  let config = |includes: &str| {
    format!(
      "sizes:\n  use_angular: true\nprojects:\n  - name: app\n    id: 1\n    includes: {}\n    version:\n      file: \
       VERSION\n",
      includes
    )
  };
  let sb = Sandbox::local();
  sb.commit("chore: seed", &[(".versio.yaml", &config("[\"a/**/*\"]")), ("VERSION", "1.0.0\n"), ("a/x", "a\n")]);
  sb.git(&["tag", "-a", "-m", r#"{"versions":{}}"#, "versio-prev"]);
  sb.commit("feat: b before it is covered", &[("b/x", "b\n")]);
  sb.commit("chore: cover b", &[(".versio.yaml", &config("[\"a/**/*\", \"b/**/*\"]"))]);
  sb.commit("fix: b while it is covered", &[("b/x", "b2\n")]);
  sb.commit("chore: stop covering b", &[(".versio.yaml", &config("[\"a/**/*\"]"))]);
  sb.commit("feat: b after it is covered", &[("b/x", "b3\n")]);
  insta::assert_snapshot!("plan_config_history", sb.versio(&["-l", "local", "plan"]));
}

#[test]
fn set_writes_the_version() {
  let sb = monorepo();
  insta::assert_snapshot!("set_output", sb.versio(&["set", "-i", "2", "-v", "9.9.9"]));
  insta::assert_snapshot!("set_status", sb.git(&["status", "--porcelain"]));
  insta::assert_snapshot!("set_files", snapshot_files(&sb));
}

#[test]
fn release_refuses_another_branch() {
  let sb = Sandbox::local();
  let config = CONFIG.replace("  prev_tag: \"versio-prev\"\n", "  prev_tag: \"versio-prev\"\n  branch: \"release\"\n");
  assert_ne!(config, CONFIG);
  seed(&sb);
  sb.commit("chore: release from the release branch", &[(".versio.yaml", &config)]);
  feature_work(&sb);

  let out = sb.run(&["-l", "local", "release"]);
  assert!(!out.status.success());
  let stderr = String::from_utf8_lossy(&out.stderr);
  assert!(stderr.contains("Branch name \"main\" doesn't match \"release\".\n"), "{}", stderr);
}

#[test]
fn release_show_all() {
  let sb = Sandbox::local();
  seed(&sb);
  sb.commit("fix: beta stops crashing", &[("actions/beta/index.js", "console.log('beta fixed');\n")]);
  insta::assert_snapshot!("release_show_all", sb.versio(&["-l", "local", "release", "--show-all"]));
}

/// A feature whose commit already raised the version: the release forwards the tag to it instead of bumping again.
fn bumped_by_hand() -> Sandbox {
  let sb = Sandbox::local();
  seed(&sb);
  sb.commit(
    "feat: beta grows",
    &[("actions/beta/package.json", "{\n  \"name\": \"beta\",\n  \"version\": \"0.4.0\"\n}\n")]
  );
  sb
}

#[test]
fn release_forwards_tags() {
  let sb = bumped_by_hand();
  insta::assert_snapshot!("release_forward", sb.versio(&["-l", "local", "release", "--show-all"]));
  insta::assert_snapshot!("release_forward_tags", sb.tags());
}

#[test]
fn release_lock_tags() {
  let sb = bumped_by_hand();
  insta::assert_snapshot!("release_lock_tags", sb.versio(&["-l", "local", "release", "--show-all", "--lock-tags"]));
  insta::assert_snapshot!("release_lock_tags_tags", sb.tags());

  // The tags stay, but versio-prev records the versions as a release that moves them does.
  let forwarded = bumped_by_hand();
  forwarded.versio(&["-l", "local", "release"]);
  let prev_line = |tags: String| tags.lines().find(|l| l.starts_with("versio-prev ")).unwrap().to_string();
  assert_eq!(prev_line(sb.tags()), prev_line(forwarded.tags()));
}

#[test]
fn release_changelog_only() {
  let sb = monorepo();
  let tags = sb.tags();
  let log = sb.log();
  insta::assert_snapshot!("release_changelog_only", sb.versio(&["-l", "local", "release", "--changelog-only"]));
  insta::assert_snapshot!("release_changelog_only_status", sb.git(&["status", "--porcelain"]));
  insta::assert_snapshot!("release_changelog_only_files", snapshot_files(&sb));
  assert_eq!((sb.tags(), sb.log()), (tags, log), "nothing is committed nor tagged");
}

/// The options that can't go together are refused before anything runs, each with the options it names.
#[test]
fn option_conflicts() {
  let sb = monorepo();
  let cases: &[&[&str]] = &[
    &["-l", "local", "-m", "none", "-x", "local", "show"],
    &["-m", "none", "show"],
    &["-x", "local", "show"],
    &["get", "--prev"],
    &["release", "--dry-run", "--pause", "commit"],
    &["release", "--dry-run", "--resume"],
    &["release", "--dry-run", "--abort"],
    &["release", "--dry-run", "--changelog-only"],
    &["release", "--changelog-only", "--pause", "commit"],
    &["release", "--changelog-only", "--resume"],
    &["release", "--changelog-only", "--abort"],
    &["release", "--lock-tags", "--pause", "commit"],
    &["release", "--lock-tags", "--resume"],
    &["release", "--lock-tags", "--abort"],
    &["release", "--resume", "--abort"]
  ];
  let report: String = cases
    .iter()
    .map(|args| {
      let out = sb.run(args);
      assert_eq!(out.status.code(), Some(2), "{:?}", args);
      let stderr = String::from_utf8_lossy(&out.stderr);
      // The message, without the usage that follows it.
      let message: Vec<&str> =
        stderr.lines().take_while(|l| !l.starts_with("Usage:")).filter(|l| !l.is_empty()).collect();
      format!("{}\n  {}\n", args.join(" "), message.join("\n  "))
    })
    .collect();
  insta::assert_snapshot!("option_conflicts", report);
}

/// An id that no project has gets the same answer from every command.
#[test]
fn unknown_project_id() {
  let sb = monorepo();
  for args in [
    &["-l", "local", "get", "-i", "99"][..],
    &["-l", "local", "get", "--prev", "-i", "99"],
    &["-l", "local", "set", "-i", "99", "-v", "1.0.0"]
  ] {
    let out = sb.run(args);
    assert!(!out.status.success(), "{:?}", args);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("Error: No such project 99.\n"), "{:?}: {}", args, stderr);
  }
}

/// `set` and `release` commit what they change, so they need a clean working tree whatever `--no-current` says: they
/// warn that they ignore it.
#[test]
fn no_current_is_ignored_by_writing_commands() {
  let sb = monorepo();
  let warning = "ignores --no-current";
  for args in
    [&["-c", "-l", "local", "set", "-i", "2", "-v", "0.4.0"][..], &["-c", "-l", "local", "release", "--dry-run"]]
  {
    let out = sb.run(args);
    assert!(out.status.success(), "{:?}: {}", args, String::from_utf8_lossy(&out.stderr));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains(warning), "{:?}: {}", args, stderr);
  }
  let out = sb.run(&["-c", "-l", "local", "show"]);
  assert!(!String::from_utf8_lossy(&out.stderr).contains(warning), "a reading command takes it");
}

/// An untracked file changes nothing that a reading command reads, at the local and the remote levels; a command that
/// commits refuses it, as it would commit it (and remove it, if the release failed).
#[test]
fn untracked_files_only_stop_the_commands_that_commit() {
  let sb = monorepo();
  sb.write(".vscode/settings.json", "{}\n");
  let reads: [&[&str]; 8] = [
    &["-l", "local", "show"],
    &["-l", "local", "plan"],
    &["-l", "local", "get", "--prev", "-i", "1"],
    &["-l", "local", "info", "--all"],
    &["-l", "local", "diff"],
    &["-l", "local", "files"],
    &["-l", "local", "changes"],
    &["-l", "local", "check"]
  ];
  for args in reads {
    sb.versio(args);
  }
  let tags = sb.tags();
  let head = sb.git(&["rev-parse", "HEAD"]);
  for args in [&["-l", "local", "set", "-i", "2", "-v", "0.4.0"][..], &["-l", "local", "release"]] {
    let out = sb.run(args);
    assert!(!out.status.success(), "{:?} took an untracked file", args);
    assert_eq!(sb.git(&["rev-parse", "HEAD"]), head, "{:?} committed", args);
    assert_eq!(sb.tags(), tags, "{:?} tagged", args);
    assert_eq!(sb.git(&["status", "--porcelain", "--untracked-files=no"]), "", "{:?} wrote", args);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
      stderr.contains(".vscode/settings.json is untracked, and versio would commit it"),
      "{:?}: {}",
      args,
      stderr
    );
  }
  assert_eq!(sb.read(".vscode/settings.json"), "{}\n");

  // Whatever git's configuration says about showing them.
  sb.git(&["config", "status.showUntrackedFiles", "no"]);
  let out = sb.run(&["-l", "local", "release"]);
  assert!(!out.status.success(), "release took an untracked file hidden by status.showUntrackedFiles");
  assert_eq!(sb.git(&["rev-parse", "HEAD"]), head);
  sb.git(&["config", "--unset", "status.showUntrackedFiles"]);

  // A change to a tracked file still stops a reading command, unless --no-current.
  sb.write("README.md", "changed\n");
  let out = sb.run(&["-l", "local", "show"]);
  assert!(String::from_utf8_lossy(&out.stderr).contains("README.md has changed"));
  sb.versio(&["-c", "-l", "local", "show"]);
}

#[test]
fn untracked_files_dont_stop_reading_at_the_remote_level() {
  let sb = Sandbox::with_remote();
  seed(&sb);
  sb.git(&["push", "-q", "origin", "HEAD"]);
  sb.write("notes.txt", "mine\n");
  sb.versio(&["-l", "remote", "plan"]);
  sb.versio(&["-l", "remote", "show"]);

  let (head, remote_head) = (sb.git(&["rev-parse", "HEAD"]), sb.remote_git(&["rev-parse", "HEAD"]));
  for args in [&["-l", "remote", "set", "-i", "2", "-v", "0.4.0"][..], &["-l", "remote", "release"]] {
    let out = sb.run(args);
    assert!(!out.status.success(), "{:?} took an untracked file", args);
    assert!(String::from_utf8_lossy(&out.stderr).contains("notes.txt is untracked"), "{:?}", args);
    assert_eq!(sb.git(&["rev-parse", "HEAD"]), head, "{:?} committed", args);
    assert_eq!(sb.remote_git(&["rev-parse", "HEAD"]), remote_head, "{:?} pushed", args);
  }
  assert_eq!(sb.read("notes.txt"), "mine\n");
}

/// The latest commit of each project, where a release puts the tags of the projects it doesn't change, is only looked
/// for by the commands that commit: the others don't read the past configs, nor warn of one that can't be read.
#[test]
fn only_commits_look_for_the_latest_commits() {
  let sb = monorepo();
  sb.commit("chore: break the config", &[(".versio.yaml", "projects: [")]);
  sb.commit("chore: repair the config", &[(".versio.yaml", CONFIG)]);

  for args in [&["-l", "local", "show"][..], &["-l", "local", "get", "-i", "1"], &["-l", "local", "check"]] {
    let out = sb.run(args);
    assert!(out.status.success() && out.stderr.is_empty(), "{:?}: {}", args, String::from_utf8_lossy(&out.stderr));
  }
  let out = sb.run(&["-l", "local", "set", "-i", "1", "-v", "0.2.0"]);
  let stderr = String::from_utf8_lossy(&out.stderr);
  assert!(out.status.success(), "{}", stderr);
  assert_eq!(stderr.matches("Warning: using the current .versio.yaml for commit ").count(), 1, "{}", stderr);
}

/// Commits can't be changed once released from: one with a broken config is planned with the current one.
#[test]
fn a_broken_past_config_does_not_stop_the_release() {
  for broken in ["projects: [", &CONFIG.replace("wf/*.yml", "wf/[")] {
    let sb = Sandbox::local();
    seed(&sb);
    sb.commit(
      "feat: alpha learns a trick",
      &[(".versio.yaml", broken), ("actions/alpha/action.sh", "echo alpha trick\n")]
    );
    sb.commit("chore: repair the config", &[(".versio.yaml", CONFIG)]);

    let plan = sb.versio(&["-l", "local", "plan"]);
    assert!(plan.contains("alpha : minor\n"), "{}", plan);
    sb.versio(&["-l", "local", "release"]);
    assert_eq!(sb.versio(&["-l", "none", "get", "-v", "-e", "alpha"]), "0.2.0\n");
  }
}

/// A value that no command could read back is refused before anything is written.
#[test]
fn set_refuses_what_is_not_a_version() {
  let sb = monorepo();
  let before = (sb.tags(), sb.log());
  for value in ["junk", "1.2", "v1.2.3", "1.2.3-rc1", ""] {
    let out = sb.run(&["-l", "local", "set", "-i", "1", "-v", value]);
    assert!(!out.status.success(), "{:?}", value);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("Can't set the version"), "{}", stderr);
  }
  assert_eq!((sb.tags(), sb.log(), sb.git(&["status", "--porcelain"])), (before.0, before.1, String::new()));
}

/// The help, the version, the schema and the templates are what one needs to repair a config.
#[test]
fn a_broken_config_leaves_the_help() {
  let sb = Sandbox::local();
  sb.commit("chore: seed", &[(".versio.yaml", "projects: ["), ("sub/t.liquid", "text")]);
  for args in [&["--help"][..], &["--version"], &["release", "--help"], &["schema"]] {
    assert!(!sb.versio(args).is_empty(), "{:?}", args);
  }
  let out = sb.run_in("sub", &["template", "--template", "file:t.liquid"], &[]);
  assert_eq!(String::from_utf8_lossy(&out.stdout), "text\n");
  assert!(!sb.run(&["show"]).status.success());
}

/// A config of one project `app`, with `keys` added to it.
fn solo(keys: &str) -> String {
  format!(
    "projects:\n  - name: app\n    id: 1\n{}    version:\n      file: VERSION\nsizes:\n  use_angular: true\n",
    keys
  )
}

/// Seeds a repository with `config` and `files`, then plans a feature that changes `changed`.
fn plan_of(config: &str, files: &[(&str, &str)], changed: &str) -> (Sandbox, String) {
  let sb = Sandbox::local();
  sb.write(".versio.yaml", config);
  sb.commit("chore: seed", files);
  sb.git(&["tag", "-a", "-m", r#"{"versions":{}}"#, "versio-prev"]);
  sb.commit("feat: change", &[(changed, "changed\n")]);
  let plan = sb.versio(&["-l", "local", "plan"]);
  (sb, plan)
}

/// The patterns match the paths as git writes them, however the config writes them.
#[test]
fn patterns_out_of_the_root_and_special_roots() {
  let cases = [
    ("    root: app\n    includes: [\"**/*\", \"../shared/**/*\"]\n", "app/VERSION", "shared/x"),
    ("    root: \"app/[id]\"\n", "app/[id]/VERSION", "app/[id]/page"),
    ("    root: ./pkg/\n", "pkg/VERSION", "pkg/x"),
    ("    root: ./\n    includes: [\"./src/*\"]\n", "VERSION", "src/x")
  ];
  for (keys, version, changed) in cases {
    let (sb, plan) = plan_of(&solo(keys), &[(version, "1.0.0\n"), (changed, "x\n")], changed);
    assert!(plan.starts_with("app : minor\n"), "{}: {}", keys, plan);
    sb.versio(&["-l", "local", "check"]);
    sb.versio(&["-l", "local", "release"]);
    assert_eq!(sb.read(version), "1.1.0\n", "{}", keys);
  }
}

#[test]
fn check_refuses_a_pattern_out_of_the_repository() {
  for pattern in ["../../other/**/*", "/etc/*"] {
    let config = solo(&format!("    root: app\n    includes: [\"{}\"]\n", pattern));
    let sb = Sandbox::local();
    sb.commit("chore: seed", &[(".versio.yaml", &config), ("app/VERSION", "1.0.0\n")]);
    let out = sb.run(&["-l", "local", "check"]);
    assert!(!out.status.success(), "{}", pattern);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("it isn't in the repository"), "{}", stderr);
  }
}

/// Without a `sizes` section, the angular types have their sizes and the others fail.
#[test]
fn a_config_without_sizes_has_the_angular_ones() {
  let config = "projects:\n  - name: app\n    id: 1\n    version:\n      file: VERSION\n";
  let (sb, plan) = plan_of(config, &[("VERSION", "1.0.0\n")], "x");
  assert!(plan.starts_with("app : minor\n"), "{}", plan);
  sb.commit("whatever: x", &[("x", "again\n")]);
  assert!(sb.versio(&["-l", "local", "plan"]).starts_with("app : fail\n"));
}

/// The message that `git revert` writes is a "revert", not a type that no config expects.
#[test]
fn git_revert_is_released_as_a_patch() {
  let config = solo("").replace("  use_angular: true\n", "  use_angular: true\n  fail: [\"*\"]\n");
  let (sb, _) = plan_of(&config, &[("VERSION", "1.0.0\n"), ("x", "x\n")], "x");
  sb.versio(&["-l", "local", "release"]);
  sb.git(&["revert", "--no-edit", "HEAD~1"]);
  sb.versio(&["-l", "local", "release"]);
  assert_eq!(sb.read("VERSION"), "1.1.1\n");
}

/// `get --prev` needs a name only where `get` does.
#[test]
fn get_prev_of_the_only_project() {
  let (sb, _) = plan_of(&solo(""), &[("VERSION", "1.0.0\n")], "x");
  sb.commit("chore: raise", &[("VERSION", "2.0.0\n")]);
  assert_eq!(sb.versio(&["-l", "local", "get", "-v"]), "2.0.0\n");
  assert_eq!(sb.versio(&["-l", "local", "get", "-v", "--prev"]), "1.0.0\n");
}

#[test]
fn plan_of_an_unknown_id_fails() {
  let sb = monorepo();
  let out = sb.run(&["-l", "local", "plan", "--id", "99"]);
  assert!(!out.status.success());
  assert!(String::from_utf8_lossy(&out.stderr).contains("No such project 99."));
}

/// The dependencies of a changelog are in the order of their ids: 2 comes before 10.
#[test]
fn dependencies_are_in_numeric_order() {
  let project = |id: u32, depends: &str| {
    format!("  - name: p{id}\n    id: {id}\n    root: p{id}\n{depends}    version:\n      file: V\n")
  };
  let config = format!(
    "projects:\n{}{}{}sizes:\n  use_angular: true\n",
    project(1, "    depends:\n      10: {}\n      2: {}\n"),
    project(2, ""),
    project(10, "")
  );
  let sb = Sandbox::local();
  sb.write(".versio.yaml", &config);
  sb.commit("chore: seed", &[("p1/V", "1.0.0\n"), ("p2/V", "1.0.0\n"), ("p10/V", "1.0.0\n")]);
  sb.git(&["tag", "-a", "-m", r#"{"versions":{}}"#, "versio-prev"]);
  sb.commit("feat: both", &[("p2/x", "x\n"), ("p10/x", "x\n")]);
  let plan = sb.versio(&["-l", "local", "plan", "--id", "1"]);
  assert!(plan.contains("  Depends on: p2 (2)\n  Depends on: p10 (10)\n"), "{}", plan);
}

/// The logs go to the standard error: the standard output is what the command printed, for a machine to read.
#[test]
fn logs_leave_the_output_alone() {
  let sb = monorepo();
  let quiet = sb.versio(&["-l", "local", "info", "--all", "-N", "-V"]);
  let logged = sb.run_with(&["-l", "local", "info", "--all", "-N", "-V"], &[("RUST_LOG", "versio=trace")]);
  assert!(logged.status.success());
  assert_eq!(String::from_utf8(logged.stdout).unwrap(), quiet);
  assert!(String::from_utf8_lossy(&logged.stderr).contains("TRACE"), "the logs are written");
}

/// A plan through a template prints only what the template makes: the JSON one stays JSON, even with a commit that
/// applies to no project.
#[test]
fn plan_template_prints_only_the_template() {
  let sb = Sandbox::local();
  seed(&sb);
  sb.commit("docs: unrelated readme", &[("README.md", "hello\n")]);
  assert!(sb.versio(&["-l", "local", "plan"]).contains("Unapplied"), "a commit applies to no project");
  let out = sb.versio(&["-l", "local", "plan", "-i", "1", "-t", "builtin:json"]);
  let parsed: Result<serde_json::Value, _> = serde_json::from_str(&out);
  assert!(parsed.is_ok(), "{:?}: {}", parsed.err(), out);
}
