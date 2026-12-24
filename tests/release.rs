//! End-to-end release scenarios, modelled on how allopneus-ci drives versio.

mod common;

use common::Sandbox;
use common::monorepo::{CONFIG, feature_work, seed, snapshot_files};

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
  sb.push_from_elsewhere("feat: beta remote feature", &[("actions/beta/index.js", "console.log('remote feature');\n")]);

  sb.versio(&["-l", "remote", "release"]);
  insta::assert_snapshot!("remote_pull_tags", sb.remote_tags());
}

/// Local commits not pushed yet: the release builds on them, up to the local HEAD, and publishes them with its own.
#[test]
fn remote_release_from_a_branch_ahead() {
  let sb = Sandbox::with_remote();
  seed(&sb);
  sb.git(&["push", "-q", "origin", "main", "--tags"]);
  // Not pushed: beta raised by hand, then a commit that touches no project.
  sb.commit(
    "feat: beta grows",
    &[("actions/beta/package.json", "{\n  \"name\": \"beta\",\n  \"version\": \"0.4.0\"\n}\n")]
  );
  sb.commit("docs: unrelated readme", &[("README.md", "hello\n")]);

  sb.versio(&["-l", "remote", "release"]);

  assert!(sb.tags().contains("beta/v0.4.0 -> feat: beta grows\n"), "tagged on its latest commit: {}", sb.tags());
  assert_eq!(sb.git(&["rev-parse", "HEAD"]), sb.remote_git(&["rev-parse", "main"]), "the local commits are pushed");
  assert_eq!(sb.tags(), sb.remote_tags(), "tags pushed");
}

/// A release at the local level tags only here: a release at the remote level then publishes those tags, even those it
/// puts back where they are.
#[test]
fn remote_release_publishes_the_tags_of_a_local_release() {
  let sb = Sandbox::with_remote();
  seed(&sb);
  feature_work(&sb);
  sb.git(&["push", "-q", "origin", "main", "--tags"]);
  sb.versio(&["-l", "local", "release"]);
  assert!(sb.tags().contains("alpha/v0.2.0"), "{}", sb.tags());

  let out = sb.versio(&["-l", "remote", "release"]);
  assert!(out.ends_with("Release complete.\n"), "{}", out);
  assert_eq!(sb.git(&["rev-parse", "HEAD"]), sb.remote_git(&["rev-parse", "main"]), "branch pushed");
  assert_eq!(sb.tags(), sb.remote_tags(), "tags pushed");
}

/// A floating tag that a local release made, which the remote lacks, moves with the next release at the remote level.
#[test]
fn remote_release_moves_a_tag_only_made_here() {
  let sb = Sandbox::with_remote();
  let config =
    CONFIG.replace("    tag_prefix: \"alpha\"\n", "    tag_prefix: \"alpha\"\n    floating_tags: [major, minor]\n");
  seed(&sb);
  sb.commit("chore: floating tags", &[(".versio.yaml", &config)]);
  feature_work(&sb);
  sb.git(&["push", "-q", "origin", "main", "--tags"]);
  sb.versio(&["-l", "local", "release"]);
  assert!(sb.tags().contains("alpha/v0 -> "), "{}", sb.tags());
  // The remote gets the release, but not its tags.
  sb.git(&["push", "-q", "origin", "main", "+versio-prev"]);

  sb.commit("fix: alpha edge case", &[("actions/alpha/action.sh", "echo alpha fixed\n")]);
  sb.versio(&["-l", "remote", "release"]);
  let second = sb.git(&["rev-parse", "alpha/v0.2.1^{commit}"]);
  for floating in ["alpha/v0", "alpha/v0.2"] {
    let published = sb.remote_git(&["rev-parse", &format!("{}^{{commit}}", floating)]);
    assert_eq!(published, second, "{} is published", floating);
  }
}

/// A release at the remote level brings the branch up to the remote before it reads the config: a change of the config
/// made on the remote applies.
#[test]
fn remote_release_reads_the_config_of_the_remote() {
  let sb = Sandbox::with_remote();
  seed(&sb);
  feature_work(&sb);
  sb.git(&["push", "-q", "origin", "main", "--tags"]);
  let config = CONFIG.replace("chore(versio): generate release", "chore(release): from the remote config");
  assert_ne!(config, CONFIG);
  sb.push_from_elsewhere("chore: another release message", &[(".versio.yaml", &config)]);

  sb.versio(&["-l", "remote", "release"]);
  assert_eq!(sb.git(&["log", "-1", "--format=%s"]), "chore(release): from the remote config\n");
}

/// A branch that has diverged from the remote is refused before anything changes, here or there.
#[test]
fn remote_release_refuses_a_diverged_branch() {
  let sb = Sandbox::with_remote();
  seed(&sb);
  feature_work(&sb);
  sb.git(&["push", "-q", "origin", "main", "--tags"]);
  sb.push_from_elsewhere("feat: beta remote feature", &[("actions/beta/index.js", "console.log('remote feature');\n")]);
  sb.commit("fix: alpha local fix", &[("actions/alpha/action.sh", "echo alpha local\n")]);
  let local = || (sb.git(&["rev-parse", "HEAD"]), sb.tags(), sb.git(&["status", "--porcelain"]));
  let remote = || (sb.remote_git(&["rev-parse", "main"]), sb.remote_tags());
  let (local_before, remote_before) = (local(), remote());

  let out = sb.run(&["-l", "remote", "release"]);
  assert!(!out.status.success(), "the release must fail");
  let stderr = String::from_utf8_lossy(&out.stderr);
  assert!(stderr.contains("Branch \"main\" has diverged from origin"), "{}", stderr);
  assert_eq!(local(), local_before, "nothing changes here");
  assert_eq!(remote(), remote_before, "nothing is published");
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
  sb.refuse_on_remote(Some("refs/tags/versio-prev"));

  let out = sb.run(&["-l", "remote", "release"]);
  assert!(!out.status.success(), "the release must fail");
  let stderr = String::from_utf8_lossy(&out.stderr);
  // Why, as git tells it for each ref.
  assert!(
    stderr.contains("refs/tags/versio-prev:refs/tags/versio-prev\t[remote rejected] (hook declined)"),
    "{}",
    stderr
  );
  assert_eq!(sb.remote_git(&["rev-parse", "main"]), remote_head, "branch must not move");
  assert_eq!(sb.remote_tags(), remote_tags, "no tag must be published");
}

/// Someone else moves versio-prev on the remote while the release runs, after it fetched the tags: the lease on
/// versio-prev makes the remote reject the push, nothing is published, and the repository is left as it was.
#[test]
fn concurrent_move_of_the_prev_tag_rejects_the_push() {
  let sb = Sandbox::with_remote();
  seed(&sb);
  let remote = sb.remote.as_ref().unwrap().to_str().unwrap().to_string();
  // The hook runs between the fetch and the push: it moves versio-prev on the remote, as a concurrent release would.
  let hook = format!(
    "    root: \"actions/beta\"\n    hooks:\n      post_write: \"git -C {} tag -f versio-prev main\"\n",
    remote
  );
  let config = CONFIG.replace("    root: \"actions/beta\"\n", &hook);
  sb.commit("chore: add a hook", &[(".versio.yaml", &config)]);
  feature_work(&sb);
  sb.git(&["push", "-q", "origin", "main", "--tags"]);
  let remote_head = sb.remote_git(&["rev-parse", "main"]);
  let local = || (sb.git(&["rev-parse", "HEAD"]), sb.tags(), sb.git(&["status", "--porcelain"]));
  let before = local();

  let out = sb.run(&["-l", "remote", "release"]);
  assert!(!out.status.success(), "the release must fail");
  let stderr = String::from_utf8_lossy(&out.stderr);
  assert!(stderr.contains("refs/tags/versio-prev:refs/tags/versio-prev\t[rejected] (stale info)"), "{}", stderr);
  assert_eq!(sb.remote_git(&["rev-parse", "main"]), remote_head, "branch must not move");
  assert_eq!(sb.remote_git(&["rev-parse", "versio-prev"]), remote_head, "versio-prev stays where the other moved it");
  assert_eq!(sb.remote_git(&["tag", "--list", "beta/*"]), "beta/v0.3.0\n", "no new tag must be published");
  assert_eq!(local(), before, "the failed release leaves the repository as it was");
}

/// At the remote level, set commits the new version and pushes it, with the tag of the project.
#[test]
fn remote_set_commits_and_pushes() {
  let sb = Sandbox::with_remote();
  seed(&sb);
  sb.git(&["push", "-q", "origin", "main", "--tags"]);

  sb.versio(&["-l", "remote", "set", "-i", "2", "-v", "0.4.0"]);

  assert_eq!(sb.git(&["status", "--porcelain"]), "", "the change is committed");
  assert_eq!(sb.remote_git(&["rev-parse", "main"]), sb.git(&["rev-parse", "HEAD"]), "and pushed");
  let package = sb.remote_git(&["show", "main:actions/beta/package.json"]);
  assert!(package.contains("\"version\": \"0.4.0\""), "{}", package);
  assert_eq!(sb.remote_tags(), sb.tags(), "tags pushed");
  assert!(sb.remote_tags().contains("beta/v0.4.0 -> chore(versio): generate release\n"), "{}", sb.remote_tags());
}

/// With git configured to sign with an SSH key, the release commit and the annotated prev tag are signed.
#[test]
fn release_signs_as_git_is_configured() {
  let sb = Sandbox::local();
  let key = sb.home.join("signing_key");
  let keygen = std::process::Command::new("ssh-keygen")
    .args(["-q", "-t", "ed25519", "-N", "", "-C", "versio-test", "-f"])
    .arg(&key)
    .output();
  if !keygen.is_ok_and(|out| out.status.success()) {
    eprintln!("ssh-keygen is not available: skipping");
    return;
  }
  let public = std::fs::read_to_string(key.with_extension("pub")).unwrap();
  let signers = sb.home.join("allowed_signers");
  std::fs::write(&signers, format!("noreply@versio.invalid {}", public)).unwrap();
  seed(&sb);
  feature_work(&sb);
  for (name, value) in [
    ("gpg.format", "ssh"),
    ("user.signingKey", key.to_str().unwrap()),
    ("commit.gpgSign", "true"),
    ("tag.gpgSign", "true"),
    ("gpg.ssh.allowedSignersFile", signers.to_str().unwrap())
  ] {
    sb.git(&["config", name, value]);
  }

  sb.versio(&["-l", "local", "release"]);

  assert!(sb.git(&["cat-file", "commit", "HEAD"]).contains("-----BEGIN SSH SIGNATURE-----"), "commit signed");
  assert_eq!(sb.git(&["cat-file", "-t", "versio-prev"]), "tag\n", "the prev tag is annotated");
  assert!(sb.git(&["cat-file", "tag", "versio-prev"]).contains("-----BEGIN SSH SIGNATURE-----"), "tag signed");
  // Both signatures verify against the key.
  sb.git(&["verify-commit", "HEAD"]);
  sb.git(&["verify-tag", "versio-prev"]);
}

/// A release whose push is rejected leaves the repository as it found it, so that it can simply run again.
#[test]
fn rejected_push_can_run_again() {
  let remote_release = || {
    let sb = Sandbox::with_remote();
    seed(&sb);
    feature_work(&sb);
    sb.git(&["push", "-q", "origin", "main", "--tags"]);
    sb
  };
  let sb = remote_release();
  let local = || (sb.git(&["rev-parse", "HEAD"]), sb.tags(), sb.git(&["status", "--porcelain"]));
  let before = local();

  sb.refuse_on_remote(Some("refs/tags/versio-prev"));
  assert!(!sb.run(&["-l", "remote", "release"]).status.success(), "the release must fail");
  assert_eq!(local(), before, "the failed release leaves the repository as it was");

  sb.refuse_on_remote(None);
  sb.versio(&["-l", "remote", "release"]);
  assert_eq!(sb.git(&["rev-parse", "HEAD"]), sb.remote_git(&["rev-parse", "main"]), "branch pushed");
  assert_eq!(sb.tags(), sb.remote_tags(), "tags pushed");

  // It ends like a release that went through at once.
  let direct = remote_release();
  direct.versio(&["-l", "remote", "release"]);
  assert_eq!((sb.remote_tags(), snapshot_files(&sb)), (direct.remote_tags(), snapshot_files(&direct)));
}

/// A release commits every change it leaves in the working tree, new files included, as a hook makes them, but those
/// that git ignores.
#[test]
fn release_commits_all_but_ignored_files() {
  let sb = Sandbox::local();
  let config = CONFIG.replace(
    "    root: \"actions/beta\"\n",
    "    root: \"actions/beta\"\n    hooks:\n      post_write: \"echo lock > beta.lock && echo artifact > \
     build.log\"\n"
  );
  seed(&sb);
  sb.commit("chore: add a hook", &[(".versio.yaml", &config), (".gitignore", "*.log\n")]);
  feature_work(&sb);

  sb.versio(&["-l", "local", "release"]);

  assert_eq!(sb.git(&["status", "--porcelain"]), "", "release must leave a clean tree");
  let committed = sb.git(&["show", "--name-only", "--format=", "HEAD"]);
  assert!(committed.contains("actions/beta/package.json"), "{}", committed);
  assert!(committed.contains("actions/beta/beta.lock"), "what the hook made is committed: {}", committed);
  assert!(!committed.contains("build.log"), "an ignored file is not: {}", committed);
  assert!(sb.work.join("actions/beta/build.log").exists());
}

/// A file that versio writes, but that git ignores, is written and left out of the commit.
#[test]
fn release_leaves_ignored_written_files_out() {
  let sb = Sandbox::local();
  let config = CONFIG.replace(
    "        pattern: 'uses: acme/ci/actions/alpha@alpha/v(\\d+\\.\\d+\\.\\d+)'\n",
    "        pattern: 'uses: acme/ci/actions/alpha@alpha/v(\\d+\\.\\d+\\.\\d+)'\n      - file: \"dist/VERSION\"\n"
  );
  assert_ne!(config, CONFIG);
  seed(&sb);
  sb.commit("chore: an ignored version file", &[(".versio.yaml", &config), (".gitignore", "dist/\n")]);
  sb.write("actions/alpha/dist/VERSION", "0.1.0\n");
  feature_work(&sb);

  sb.versio(&["-l", "local", "release"]);

  assert_eq!(sb.read("actions/alpha/dist/VERSION"), "0.2.0\n");
  assert_eq!(sb.git(&["status", "--porcelain"]), "");
  assert!(!sb.git(&["show", "--name-only", "--format=", "HEAD"]).contains("dist/VERSION"));
}

/// Two projects, the second depending on the first with the format of docs/chains.md: it writes `^1.0` for 1.0.0.
const CHAINED_FORMAT: &str = r#"options:
  prev_tag: "versio-prev"
projects:
  - name: proj_1
    id: 1
    root: "proj_1"
    tag_prefix: "proj_1"
    version:
      file: "package.json"
      json: "version"
  - name: proj_2
    id: 2
    root: "proj_2"
    tag_prefix: "proj_2"
    depends:
      1:
        size: patch
        files:
          - file: "package.json"
            json: 'dependencies.@myorg/core'
            format: '{% assign a = v | split: "." %}^{{a[0]}}.{{a[1]}}'
    version:
      file: "package.json"
      json: "version"
sizes:
  use_angular: true
"#;

/// A location with a format holds the version as the format writes it, not as a bare version: a release replaces it
/// release after release.
#[test]
fn chain_with_a_format_releases_twice() {
  let sb = Sandbox::local();
  let proj_2 = |dep: &str, version: &str| {
    format!("{{\n  \"version\": \"{}\",\n  \"dependencies\": {{\"@myorg/core\": \"{}\"}}\n}}\n", version, dep)
  };
  sb.commit(
    "chore: seed",
    &[
      (".versio.yaml", CHAINED_FORMAT),
      ("proj_1/package.json", "{\"version\": \"1.0.0\"}\n"),
      ("proj_2/package.json", &proj_2("^1.0", "1.0.0"))
    ]
  );
  sb.git(&["tag", "-a", "-m", r#"{"versions":{}}"#, "versio-prev"]);
  sb.git(&["tag", "proj_1-v1.0.0"]);
  sb.git(&["tag", "proj_2-v1.0.0"]);

  sb.commit("feat: core grows", &[("proj_1/index.js", "1\n")]);
  sb.versio(&["-l", "local", "release"]);
  assert_eq!(sb.read("proj_1/package.json"), "{\"version\": \"1.1.0\"}\n");
  assert_eq!(sb.read("proj_2/package.json"), proj_2("^1.1", "1.0.1"));

  sb.commit("feat: core grows again", &[("proj_1/index.js", "2\n")]);
  sb.versio(&["-l", "local", "release"]);
  assert_eq!(sb.read("proj_1/package.json"), "{\"version\": \"1.2.0\"}\n");
  assert_eq!(sb.read("proj_2/package.json"), proj_2("^1.2", "1.0.2"));
  assert_eq!(sb.git(&["status", "--porcelain"]), "");
}

/// A chart whose `appVersion` follows its version with a `v` in front, through a format.
#[test]
fn also_with_a_format_releases_twice() {
  let sb = Sandbox::local();
  let config = r#"options:
  prev_tag: "versio-prev"
projects:
  - name: chart
    id: 1
    tag_prefix: "chart"
    version:
      file: "Chart.yaml"
      yaml: "version"
    also:
      - file: "Chart.yaml"
        yaml: "appVersion"
        format: "v{{v}}"
sizes:
  use_angular: true
"#;
  let chart = |version: &str| format!("name: app\nversion: {0}\nappVersion: \"v{0}\"\n", version);
  sb.commit("chore: seed", &[(".versio.yaml", config), ("Chart.yaml", &chart("0.1.0"))]);
  sb.git(&["tag", "-a", "-m", r#"{"versions":{}}"#, "versio-prev"]);
  sb.git(&["tag", "chart-v0.1.0"]);

  sb.commit("feat: deploy more", &[("templates/a.yaml", "a\n")]);
  sb.versio(&["-l", "local", "release"]);
  assert_eq!(sb.read("Chart.yaml"), chart("0.2.0"));

  sb.commit("fix: deploy better", &[("templates/a.yaml", "b\n")]);
  sb.versio(&["-l", "local", "release"]);
  assert_eq!(sb.read("Chart.yaml"), chart("0.2.1"));
}

/// A release whose post-write hook fails leaves the repository as it found it, so that it can run again.
#[test]
fn failed_hook_leaves_a_clean_tree() {
  let sb = Sandbox::local();
  let config = CONFIG.replace(
    "    root: \"actions/beta\"\n",
    "    root: \"actions/beta\"\n    hooks:\n      post_write: \"echo partial > made.txt && test -n \
     \\\"$HOOK_OK\\\"\"\n"
  );
  seed(&sb);
  sb.commit("chore: add a hook", &[(".versio.yaml", &config)]);
  feature_work(&sb);
  let before = (sb.git(&["rev-parse", "HEAD"]), sb.tags());

  assert!(!sb.run(&["-l", "local", "release"]).status.success(), "the hook fails");
  assert_eq!(sb.git(&["status", "--porcelain"]), "", "the failed release leaves a clean tree");
  assert_eq!((sb.git(&["rev-parse", "HEAD"]), sb.tags()), before);

  sb.versio_with(&["-l", "local", "release"], &[("HOOK_OK", "1")]);
  assert!(sb.tags().contains("beta/v0.3.1"), "{}", sb.tags());
}

/// A release whose setter fails leaves the repository as it found it, so that it can run again.
#[test]
fn failed_setter_leaves_a_clean_tree() {
  let sb = Sandbox::local();
  let config = r#"options:
  prev_tag: "versio-prev"
projects:
  - name: tool
    id: 1
    tag_prefix: "tool"
    changelog:
      file: "CHANGELOG.md"
      template: "builtin:html"
    version:
      get: "cat ver.txt"
      set: "echo junk > made.txt && test -n \"$SET_OK\" && printf '%s'"
sizes:
  use_angular: true
"#;
  sb.commit("chore: seed", &[(".versio.yaml", config), ("ver.txt", "0.1.0")]);
  sb.git(&["tag", "-a", "-m", r#"{"versions":{}}"#, "versio-prev"]);
  sb.commit("feat: something", &[("src.txt", "x\n")]);
  let before = (sb.git(&["rev-parse", "HEAD"]), sb.tags());

  assert!(!sb.run(&["-l", "local", "release"]).status.success(), "the setter fails");
  assert_eq!(sb.git(&["status", "--porcelain"]), "", "the failed release leaves a clean tree");
  assert_eq!((sb.git(&["rev-parse", "HEAD"]), sb.tags()), before);

  sb.versio_with(&["-l", "local", "release"], &[("SET_OK", "1")]);
  assert!(sb.tags().contains("tool-v0.2.0"), "{}", sb.tags());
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

/// The push takes the credentials of `GITHUB_USER` / `GITHUB_TOKEN` as the fetch does: for GitHub over https only. A
/// remote reached by path or over ssh keeps git's own configuration.
#[test]
fn push_keeps_env_credentials_for_github() {
  for sb in [Sandbox::with_remote(), Sandbox::with_ssh_remote()] {
    seed(&sb);
    feature_work(&sb);
    sb.git(&["push", "-q", "origin", "main", "--tags"]);

    let env = [("GITHUB_USER", "u"), ("GITHUB_TOKEN", "t"), ("RUST_LOG", "versio=trace")];
    let out = sb.run_with(&["-l", "remote", "release"], &env);
    let logs = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{}", logs);
    assert!(!logs.contains("credential.helper="), "{}", logs);
    assert_eq!(sb.tags(), sb.remote_tags(), "tags pushed");
  }
}

/// Changes that don't raise the version, as those of a week of dependency updates: with `--lock-tags`, as the releases
/// of versio itself run, nothing but versio-prev moves. An immutable release refuses that its tag moves.
#[test]
fn release_that_keeps_the_version() {
  for lock in [true, false] {
    let sb = Sandbox::with_remote();
    seed(&sb);
    sb.commit("feat: alpha learns a trick", &[("actions/alpha/action.sh", "echo alpha trick\n")]);
    sb.git(&["push", "-q", "origin", "main", "--tags"]);
    sb.versio(&["-l", "remote", "release"]);
    let changelog = sb.read("actions/alpha/CHANGELOG.md");
    assert!(changelog.contains("alpha learns a trick"), "{}", changelog);
    let tag = || sb.remote_git(&["rev-parse", "alpha/v0.2.0^{commit}"]);
    let released = tag();

    sb.commit("docs: alpha", &[("actions/alpha/doc.txt", "doc\n")]);
    sb.git(&["push", "-q", "origin", "main"]);
    let args = ["-l", "remote", "release", "--lock-tags"];
    let out = sb.versio(&args[.. if lock { 4 } else { 3 }]);

    assert!(!out.contains("changelog"), "{}", out);
    assert_eq!(sb.read("actions/alpha/CHANGELOG.md"), changelog, "no second entry for the same version");
    assert_eq!(tag() == released, lock);
    let head = sb.git(&["rev-parse", "HEAD"]);
    assert_eq!(sb.remote_git(&["rev-parse", "versio-prev^{commit}"]), head);
  }
}

/// A commit message about the markers of the changelog doesn't cut the older entries off.
#[test]
fn changelog_survives_a_marker_in_a_message() {
  let sb = Sandbox::local();
  let config = "projects:\n  - name: app\n    id: 1\n    changelog: LOG.html\n    version:\n      file: VERSION\n";
  sb.commit("chore: seed", &[(".versio.yaml", config), ("VERSION", "1.0.0\n")]);
  sb.git(&["tag", "-a", "-m", r#"{"versions":{}}"#, "versio-prev"]);
  for message in
    ["feat: the oldest", "fix: end\n\n### VERSIO END CONTENT ###\n### VERSIO BEGIN CONTENT ###", "fix: last"]
  {
    sb.commit(message, &[("x", message)]);
    sb.versio(&["-l", "local", "release"]);
  }
  let log = sb.read("LOG.html");
  for release in ["Release 1.1.0", "Release 1.1.1", "Release 1.1.2"] {
    assert_eq!(log.matches(release).count(), 1, "{}: {}", release, log);
  }
}

#[test]
fn crlf_breaking_change_is_major() {
  let sb = Sandbox::local();
  seed(&sb);
  sb.write("actions/alpha/action.sh", "echo new\n");
  sb.write("../message", "fix: alpha\r\n\r\nBREAKING CHANGE: all of it\r\n");
  sb.git(&["commit", "-q", "-a", "--cleanup=verbatim", "-F", "../message"]);
  let plan = sb.versio(&["-l", "local", "plan"]);
  assert!(plan.contains("alpha : major\n"), "{}", plan);
}
