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

/// Sorts the indented lines under each heading: `diff` walks a hash map, so their order changes from one run to the next.
fn sort_sections(out: &str) -> String {
  let mut sections: Vec<(&str, Vec<&str>)> = Vec::new();
  for line in out.lines() {
    match sections.last_mut() {
      Some((_, items)) if line.starts_with("  ") => items.push(line),
      _ => sections.push((line, Vec::new()))
    }
  }
  sections
    .into_iter()
    .map(|(heading, mut items)| {
      items.sort_unstable();
      std::iter::once(heading).chain(items).map(|l| format!("{}\n", l)).collect::<String>()
    })
    .collect()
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
  insta::assert_snapshot!("diff_unchanged", sort_sections(&sb.versio(&["-l", "local", "diff"])));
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
  insta::assert_snapshot!("diff", sort_sections(&sb.versio(&["-l", "local", "diff"])));
}

#[test]
fn set_writes_the_version() {
  let sb = monorepo();
  insta::assert_snapshot!("set_output", sb.versio(&["set", "-i", "2", "-v", "9.9.9"]));
  insta::assert_snapshot!("set_status", sb.git(&["status", "--porcelain"]));
  insta::assert_snapshot!("set_files", snapshot_files(&sb));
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
