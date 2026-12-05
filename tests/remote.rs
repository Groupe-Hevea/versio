//! Fetching at the remote levels: what versio fetches, and what it leaves alone.

mod common;

use common::Sandbox;
use common::monorepo::{feature_work, seed};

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
