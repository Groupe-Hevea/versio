//! Fetching at the remote levels: what versio fetches, and what it leaves alone.

mod common;

use common::Sandbox;
use common::monorepo::{feature_work, seed};

/// The commands that only read, each at the remote level.
const READS: &[&[&str]] = &[
  &["-l", "remote", "check"],
  &["-l", "remote", "show"],
  &["-l", "remote", "get", "-i", "1"],
  &["-l", "remote", "diff"],
  &["-l", "remote", "files"],
  &["-l", "remote", "changes"],
  &["-l", "remote", "plan"],
  &["-l", "remote", "info", "-a", "-N", "-V"]
];

/// A remote with main and the given other branches pushed, whose remote-tracking branches are then forgotten.
fn remote_with_branches(branches: &[&str]) -> Sandbox {
  let sb = Sandbox::with_remote();
  seed(&sb);
  feature_work(&sb);
  sb.git(&["push", "-q", "origin", "main", "--tags"]);
  for branch in branches {
    sb.git(&["push", "-q", "origin", &format!("main:refs/heads/{}", branch)]);
    sb.git(&["update-ref", "-d", &format!("refs/remotes/origin/{}", branch)]);
  }
  sb
}

fn has_ref(sb: &Sandbox, name: &str) -> bool { sb.git(&["for-each-ref", "--format=%(refname)", name]).trim() == name }

/// A fetch takes exactly what versio asks for, not every branch that the remote's configuration maps.
#[test]
fn fetches_only_what_it_needs() {
  let sb = remote_with_branches(&["side"]);
  sb.versio(&["-l", "remote", "plan"]);
  assert!(has_ref(&sb, "refs/remotes/origin/main"), "the current branch is fetched");
  assert!(!has_ref(&sb, "refs/remotes/origin/side"), "another branch is not");
}

/// The tags and the current branch, with what they point at.
fn local_refs(sb: &Sandbox) -> String {
  sb.git(&["for-each-ref", "--format=%(refname) %(objectname)", "refs/tags", "refs/heads"])
}

/// A release made elsewhere moved versio-prev on the remote to its main: there is nothing left to release.
fn released_elsewhere(sb: &Sandbox) {
  let annotation = r#"{"versions":{"1":"0.2.0","2":"0.3.1","3":"1.1.0"}}"#;
  sb.remote_git(&["tag", "-f", "-a", "-m", annotation, "versio-prev", "main"]);
}

/// Reading at the remote levels looks at the remote's tags without touching the local ones.
#[test]
fn reads_leave_local_tags_alone() {
  let sb = remote_with_branches(&[]);
  released_elsewhere(&sb);
  // A local tag that the remote has elsewhere.
  sb.git(&["tag", "-f", "alpha/v0.1.0", "HEAD~1"]);
  let before = local_refs(&sb);

  for args in READS {
    sb.versio(args);
    assert_eq!(local_refs(&sb), before, "{:?} changed local refs", args);
  }
  // The plan starts from the remote's versio-prev: there's nothing since.
  let plan = sb.versio(&["-l", "remote", "plan"]);
  assert!(!plan.contains("commit"), "{}", plan);
}

/// A release, which publishes tags, takes the remote's tags as they are, to lease what it moves from there.
#[test]
fn release_takes_the_remote_tags() {
  let sb = remote_with_branches(&[]);
  released_elsewhere(&sb);

  sb.versio(&["-l", "remote", "release"]);
  let at = |sb: &Sandbox, git: fn(&Sandbox, &[&str]) -> String| git(sb, &["rev-parse", "versio-prev"]);
  assert_eq!(at(&sb, Sandbox::git), at(&sb, Sandbox::remote_git), "the local versio-prev is the remote's");
  assert_eq!(sb.tags(), sb.remote_tags());
}

/// A release that only shows what it would do, or only writes the changelogs, commits nothing: like the commands that
/// only read, it moves neither the local tags nor the branch.
#[test]
fn dry_releases_leave_local_refs_alone() {
  for engagement in ["--dry-run", "--changelog-only"] {
    let sb = remote_with_branches(&[]);
    // A local tag that the remote has elsewhere, and a branch behind the remote.
    sb.git(&["tag", "-f", "alpha/v0.1.0", "HEAD~1"]);
    sb.git(&["reset", "-q", "--hard", "HEAD~1"]);
    let before = local_refs(&sb);

    let out = sb.versio(&["-l", "remote", "release", engagement]);
    assert!(out.contains("alpha"), "{}: {}", engagement, out);
    assert_eq!(local_refs(&sb), before, "{} changed local refs", engagement);
  }
}

/// Reading at the remote levels reads the remote branch, but leaves the local branch and working tree where they are.
#[test]
fn reads_leave_the_branch_alone() {
  let sb = remote_with_branches(&[]);
  // Behind the remote by the last two commits.
  sb.git(&["reset", "-q", "--hard", "HEAD~2"]);
  let head = sb.git(&["rev-parse", "HEAD"]);

  for args in READS {
    sb.versio(args);
    assert_eq!(sb.git(&["rev-parse", "HEAD"]), head, "{:?} moved the branch", args);
    assert_eq!(sb.git(&["status", "--porcelain"]), "", "{:?} changed the working tree", args);
  }
  let plan = sb.versio(&["-l", "remote", "plan"]);
  assert!(plan.contains("fix: beta stops crashing"), "the plan reads the remote branch: {}", plan);

  // Nothing moves, so a read can ignore local changes, as at the local level.
  sb.write("actions/alpha/action.sh", "local change\n");
  assert!(!sb.run(&["-l", "remote", "plan"]).status.success(), "the working tree must be current");
  sb.versio(&["-c", "-l", "remote", "plan"]);
}

/// From a branch ahead of the remote, a read goes up to the local HEAD, as a release does: the plan shows what the
/// release would release. A branch that has diverged from the remote is refused, as by a release. Nothing moves.
#[test]
fn reads_from_a_branch_ahead_or_diverged() {
  let sb = remote_with_branches(&[]);
  sb.commit("fix: alpha local fix", &[("actions/alpha/action.sh", "echo alpha local\n")]);
  let before = local_refs(&sb);

  let plan = sb.versio(&["-l", "remote", "plan"]);
  assert!(plan.contains("fix: alpha local fix"), "the plan reads the local commits: {}", plan);
  assert_eq!(local_refs(&sb), before);

  sb.push_from_elsewhere("feat: beta remote feature", &[("actions/beta/index.js", "console.log('remote feature');\n")]);
  let out = sb.run(&["-l", "remote", "plan"]);
  assert!(!out.status.success(), "a diverged branch is refused");
  let stderr = String::from_utf8_lossy(&out.stderr);
  assert!(stderr.contains("Branch \"main\" has diverged from origin"), "{}", stderr);
  assert_eq!(local_refs(&sb), before);
}
