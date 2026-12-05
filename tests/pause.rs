//! Releases paused before the commit, then resumed or aborted: the `.versio-paused` file is a contract between the two
//! runs, possibly of different versio builds.

mod common;

use common::Sandbox;
use common::monorepo::{feature_work, seed, snapshot_files};

fn paused() -> Sandbox {
  let sb = Sandbox::local();
  seed(&sb);
  feature_work(&sb);
  insta::assert_snapshot!("pause_output", sb.versio(&["-l", "local", "release", "--pause", "commit"]));
  sb
}

#[test]
fn pause_then_resume() {
  let sb = paused();
  // The oids are those of the fixture commits, so they are stable; the filter keeps the snapshot readable.
  insta::with_settings!({ filters => vec![(r"[0-9a-f]{40}", "[oid]")] }, {
    insta::assert_snapshot!("paused_state", sb.read(".versio-paused"));
  });
  insta::assert_snapshot!("paused_status", sb.git(&["status", "--porcelain"]));
  assert!(!sb.run(&["-l", "local", "show"]).status.success(), "commands are refused while paused");

  insta::assert_snapshot!("resume_output", sb.versio(&["-l", "local", "release", "--resume"]));
  assert!(!sb.work.join(".versio-paused").exists());
  assert_eq!(sb.git(&["status", "--porcelain"]), "", "resume must leave a clean tree");

  // A paused then resumed release ends like a direct one.
  let direct = Sandbox::local();
  seed(&direct);
  feature_work(&direct);
  direct.versio(&["-l", "local", "release"]);
  assert_eq!(sb.tags(), direct.tags());
  assert_eq!(sb.log(), direct.log());
  assert_eq!(snapshot_files(&sb), snapshot_files(&direct));
}

#[test]
fn pause_then_abort() {
  let sb = paused();
  let tags = sb.tags();
  let log = sb.log();

  insta::assert_snapshot!("abort_output", sb.versio(&["-l", "local", "release", "--abort"]));
  assert!(!sb.work.join(".versio-paused").exists());
  assert_eq!((sb.tags(), sb.log()), (tags.clone(), log), "nothing is committed nor tagged");
  // The written files stay, as the abort message warns.
  insta::assert_snapshot!("aborted_status", sb.git(&["status", "--porcelain"]));

  sb.git(&["checkout", "--", "."]);
  sb.git(&["clean", "-fdq"]);
  sb.versio(&["-l", "local", "release"]);
  assert_ne!(sb.tags(), tags, "a new release can run");
}
