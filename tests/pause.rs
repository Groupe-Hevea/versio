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

/// Files made while the release is paused are committed with it, but those that git ignores.
#[test]
fn resume_commits_the_files_made_during_the_pause() {
  let sb = paused();
  sb.write("NOTES.md", "released\n");
  sb.write(".gitignore", "*.log\n");
  sb.write("pause.log", "ignored\n");

  sb.versio(&["-l", "local", "release", "--resume"]);
  assert_eq!(sb.git(&["status", "--porcelain"]), "", "resume must leave a clean tree");
  let committed = sb.git(&["show", "--name-only", "--format=", "HEAD"]);
  assert!(committed.contains("NOTES.md") && committed.contains(".gitignore"), "{}", committed);
  assert!(!committed.contains("pause.log") && !committed.contains(".versio-paused"), "{}", committed);
}

/// Resuming puts each tag on HEAD when its project changed, on the project's latest commit when it didn't, and on HEAD
/// when that commit is unknown; then it records the versions in the previous release tag.
#[test]
fn resume_applies_the_tags() {
  let sb = Sandbox::local();
  sb.commit("feat: first", &[("a.txt", "1")]);
  let first = sb.git(&["rev-parse", "HEAD"]).trim().to_string();
  sb.commit("feat: second", &[("a.txt", "2")]);
  let head = sb.git(&["rev-parse", "HEAD"]).trim().to_string();
  let paused = r#"{"write":{"writes":[],"proj_writes":[0],"commands":[],"proj_commands":[3],"tag_head":[],"tag_commit":{},"tag_head_or_last":[["a-v1.0.0",0],["b-v2.0.0",1],["c-v3.0.0",2],["d-v4.0.0",3]],"new_tags":{"0":"1.0.0","1":"2.0.0"}},"did_write":false,"prev_tag":"versio-prev","last_commits":{"1":"FIRST","3":"FIRST"},"old_tags":{"2":"0.9.0"},"advance_prev":true,"commit_config":{"message":"chore(versio): generate release","author":"Versio","email":"noreply@versio.invalid"}}"#;
  sb.write(".versio-paused", &paused.replace("FIRST", &first));

  insta::assert_snapshot!("applied_resume_output", sb.versio(&["-l", "local", "release", "--resume"]));
  let at = |tag: &str| sb.git(&["rev-parse", &format!("{tag}^{{commit}}")]).trim().to_string();
  assert_eq!(at("a-v1.0.0"), head, "a project that wrote is tagged on HEAD");
  assert_eq!(at("b-v2.0.0"), first, "a project that didn't is tagged on its latest commit");
  assert_eq!(at("c-v3.0.0"), head, "with no latest commit, on HEAD");
  assert_eq!(at("d-v4.0.0"), head, "a project that ran a setter is tagged on HEAD");
  assert_eq!(at("versio-prev"), head);
  insta::assert_snapshot!("applied_prev_message", sb.git(&["tag", "-l", "--format=%(contents)", "versio-prev"]));
  assert_eq!(sb.git(&["rev-parse", "HEAD"]).trim(), head, "nothing to commit");
}

/// A paused file with tags to move to HEAD or to a commit is refused, and left in place for `--abort`.
#[test]
fn resume_refuses_tag_moves() {
  let sb = paused();
  let paused = sb.read(".versio-paused");
  sb.write(".versio-paused", &paused.replace(r#""tag_head":[]"#, r#""tag_head":["v9.9.9"]"#));
  let tags = sb.tags();

  let out = sb.run(&["-l", "local", "release", "--resume"]);
  assert!(!out.status.success());
  let stderr = String::from_utf8_lossy(&out.stderr);
  assert!(stderr.contains("tags to move (`tag_head` or `tag_commit`)"), "{stderr}");
  assert!(sb.work.join(".versio-paused").exists());
  assert_eq!(sb.tags(), tags, "nothing is tagged");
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

/// A release paused at the remote level, whose resume has its push rejected: the resume leaves the release paused, and
/// the repository as it was, so it can be retried or aborted. Returns what the paused repository looks like.
fn rejected_resume(sb: &Sandbox) -> (String, String, String) {
  seed(sb);
  feature_work(sb);
  sb.git(&["push", "-q", "origin", "main", "--tags"]);
  sb.versio(&["-l", "remote", "release", "--pause", "commit"]);
  let state = || (sb.git(&["rev-parse", "HEAD"]), sb.tags(), sb.git(&["status", "--porcelain"]));
  let paused = state();

  sb.refuse_on_remote(Some("refs/tags/versio-prev"));
  let out = sb.run(&["-l", "remote", "release", "--resume"]);
  assert!(!out.status.success(), "the push must be rejected");
  let stderr = String::from_utf8_lossy(&out.stderr);
  assert!(stderr.starts_with("Error: The release is still paused\n"), "{}", stderr);
  assert!(sb.work.join(".versio-paused").exists(), "the release stays paused");
  assert_eq!(state(), paused, "the failed resume leaves the repository as it was paused");
  sb.refuse_on_remote(None);
  paused
}

#[test]
fn rejected_resume_can_be_retried() {
  let sb = Sandbox::with_remote();
  rejected_resume(&sb);

  insta::assert_snapshot!("retried_resume_output", sb.versio(&["-l", "remote", "release", "--resume"]));
  assert!(!sb.work.join(".versio-paused").exists());
  assert_eq!(sb.git(&["status", "--porcelain"]), "", "resume must leave a clean tree");
  assert_eq!(sb.git(&["rev-parse", "HEAD"]), sb.remote_git(&["rev-parse", "main"]), "branch pushed");
  assert_eq!(sb.tags(), sb.remote_tags(), "tags pushed");
  let committed = sb.git(&["show", "--name-only", "--format=", "HEAD"]);
  assert!(!committed.contains(".versio-paused"), "{}", committed);
}

#[test]
fn rejected_resume_can_be_aborted() {
  let sb = Sandbox::with_remote();
  let (head, tags, _) = rejected_resume(&sb);

  sb.versio(&["-l", "remote", "release", "--abort"]);
  assert!(!sb.work.join(".versio-paused").exists());
  assert_eq!((sb.git(&["rev-parse", "HEAD"]), sb.tags()), (head, tags), "nothing is committed nor tagged");
}

/// A release paused on a branch ahead of the remote, whose resume commits nothing (the release files were committed by
/// hand): the branch is still pushed with the tags, so that they never point at commits the remote lacks.
#[test]
fn resume_pushes_a_branch_ahead_without_committing() {
  let sb = Sandbox::with_remote();
  seed(&sb);
  sb.git(&["push", "-q", "origin", "main", "--tags"]);
  feature_work(&sb);
  sb.versio(&["-l", "remote", "release", "--pause", "commit"]);
  sb.git(&["add", "-A"]);
  sb.git(&["reset", "-q", ".versio-paused"]);
  sb.git(&["commit", "-qm", "chore: release by hand"]);
  let head = sb.git(&["rev-parse", "HEAD"]);

  let out = sb.versio(&["-l", "remote", "release", "--resume"]);
  assert!(!out.contains("Changes committed."), "{}", out);
  assert_eq!(sb.git(&["rev-parse", "HEAD"]), head, "nothing to commit");
  assert_eq!(sb.remote_git(&["rev-parse", "main"]), head, "branch pushed");
  assert_eq!(sb.tags(), sb.remote_tags(), "tags pushed");
}

/// From a subdirectory, resume and abort find the paused file at the root of the repository.
#[test]
fn resume_and_abort_from_a_subdirectory() {
  for command in ["--resume", "--abort"] {
    let sb = paused();
    let out = sb.run_in("actions/alpha", &["-l", "local", "release", command], &[]);
    assert!(out.status.success(), "{}: {}", command, String::from_utf8_lossy(&out.stderr));
    assert!(!sb.work.join(".versio-paused").exists(), "{}", command);
  }
}
