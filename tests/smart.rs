//! The smart VCS level: commits grouped by pull request, squash merges "unsquashed", through the GitHub API.

mod common;

use common::Sandbox;
use common::github_api::{FakeApi, Landing, pull_request};
use common::monorepo::seed;
use std::collections::HashMap;

#[test]
fn squash_merge_is_unsquashed() {
  let sb = Sandbox::with_github_remote();
  seed(&sb);

  // Pull request #7: a fix then a feature on alpha, squash-merged as a mere "fix".
  let prs: HashMap<_, _> = pull_request(
    &sb,
    7,
    "Alpha work",
    "feature",
    &[
      ("fix: alpha small fix", &[("actions/alpha/action.sh", "echo alpha fixed\n")]),
      ("feat: alpha new trick", &[("actions/alpha/action.sh", "echo alpha trick\n")])
    ],
    Landing::Squash("fix: alpha work (#7)")
  )
  .into_iter()
  .collect();
  // Later commits push the squash commit to the API's second page of history.
  sb.commit("docs: readme", &[("README.md", "hello\n")]);
  sb.commit("docs: more readme", &[("README.md", "hello again\n")]);
  sb.git(&["push", "-q", "origin", "main", "feature", "--tags"]);

  let api = FakeApi::start(sb.remote.clone().unwrap(), prs);
  let env = [("GITHUB_GRAPHQL_URL", api.url.as_str()), ("GITHUB_TOKEN", "fake")];

  // Commit by commit, alpha only gets a patch; pull request by pull request, the feature inside shows.
  insta::assert_snapshot!("remote_plan", sb.versio_with(&["-l", "remote", "plan"], &env));
  insta::assert_snapshot!("smart_plan", sb.versio_with(&["-l", "smart", "plan"], &env));
}

/// `out` with each run of sibling blocks indented by `indent` spaces sorted, a block being a line and the more indented
/// lines under it. Until the order of pull requests stops depending on a `HashMap` (step B1 of the restructuring),
/// the commands list them, and what they hold, in an order that varies between runs.
fn sort_blocks(out: &str, indent: usize) -> String {
  fn flush(sorted: &mut String, run: &mut Vec<String>) {
    run.sort_unstable();
    sorted.extend(run.drain(..));
  }

  let mut sorted = String::new();
  let mut run: Vec<String> = Vec::new();
  for line in out.lines() {
    let depth = line.len() - line.trim_start().len();
    let blank = line.trim().is_empty();
    if !blank && depth > indent && !run.is_empty() {
      let block = run.last_mut().unwrap();
      block.push_str(line);
      block.push('\n');
    } else if !blank && depth == indent {
      run.push(format!("{}\n", line));
    } else {
      flush(&mut sorted, &mut run);
      sorted.push_str(line);
      sorted.push('\n');
    }
  }
  flush(&mut sorted, &mut run);
  sorted
}

#[test]
fn missing_branch_with_a_stale_tracking_branch() {
  let sb = Sandbox::with_github_remote();
  seed(&sb);

  let alpha = pull_request(
    &sb,
    12,
    "Alpha trick",
    "alpha-trick",
    &[("feat: alpha learns a trick", &[("actions/alpha/action.sh", "echo alpha trick\n")])],
    Landing::Squash("fix: alpha trick (#12)")
  );
  // A commit on no pull request, from the base of #13.
  sb.git(&["checkout", "-q", "-b", "stray"]);
  sb.commit("feat: beta strays", &[("actions/beta/index.js", "console.log('beta strays');\n")]);
  let stray = sb.git(&["rev-parse", "HEAD"]);
  sb.git(&["checkout", "-q", "main"]);
  let beta = pull_request(
    &sb,
    13,
    "Beta fix",
    "beta-fix",
    &[("fix: beta stops crashing", &[("actions/beta/index.js", "console.log('beta fixed');\n")])],
    Landing::Squash("fix: beta (#13)")
  );
  let prs: HashMap<_, _> = alpha.into_iter().chain(beta).collect();
  // The branch of #13 is gone from the remote, but a stale remote-tracking branch is left, here at the stray commit.
  // Fetching the missing branch doesn't fail, so today the stale branch stands for the head of #13.
  sb.git(&["push", "-q", "origin", "main", "alpha-trick", "--tags"]);
  sb.git(&["update-ref", "refs/remotes/origin/beta-fix", stray.trim()]);

  let api = FakeApi::start(sb.remote.clone().unwrap(), prs);
  let env = [("GITHUB_GRAPHQL_URL", api.url.as_str()), ("GITHUB_TOKEN", "fake")];

  insta::assert_snapshot!("missing_branch_plan", sort_blocks(&sb.versio_with(&["-l", "smart", "plan"], &env), 2));
  let changes = sb.versio_with(&["-l", "smart", "changes"], &env);
  insta::assert_snapshot!("missing_branch_changes", sort_blocks(&sort_blocks(&changes, 6), 2));
}

#[test]
fn several_pull_requests() {
  let sb = Sandbox::with_github_remote();
  seed(&sb);

  let prs: HashMap<_, _> = [
    // Merged with a merge commit: the commits of the branch reach main as they are.
    pull_request(
      &sb,
      8,
      "Alpha trick",
      "alpha-trick",
      &[("feat: alpha learns a trick", &[("actions/alpha/action.sh", "echo alpha trick\n")])],
      Landing::MergeCommit
    ),
    // Squash-merged as a "chore", which hides a fix and its docs.
    pull_request(
      &sb,
      9,
      "Beta fix",
      "beta-fix",
      &[
        ("fix: beta stops crashing", &[("actions/beta/index.js", "console.log('beta fixed');\n")]),
        ("docs: beta notes", &[("actions/beta/NOTES.md", "notes\n")])
      ],
      Landing::Squash("chore: beta (#9)")
    ),
    // Touches no project.
    pull_request(
      &sb,
      10,
      "Readme",
      "readme",
      &[("docs: readme", &[("README.md", "hello\n")])],
      Landing::Squash("docs: readme (#10)")
    ),
    // A second pull request on alpha.
    pull_request(
      &sb,
      11,
      "Alpha edge case",
      "alpha-edge",
      &[("fix: alpha edge case", &[("actions/alpha/action.sh", "echo alpha trick fixed\n")])],
      Landing::Squash("fix: alpha edge case (#11)")
    )
  ]
  .into_iter()
  .flatten()
  .collect();
  // A commit outside any pull request.
  sb.commit("fix: beta typo", &[("actions/beta/index.js", "console.log('beta fixed!');\n")]);
  sb.git(&["push", "-q", "origin", "main", "alpha-trick", "beta-fix", "readme", "alpha-edge", "--tags"]);

  let api = FakeApi::start(sb.remote.clone().unwrap(), prs);
  let env = [("GITHUB_GRAPHQL_URL", api.url.as_str()), ("GITHUB_TOKEN", "fake")];

  // The pull requests of a project, the files of all pull requests, then the groups, their excluded commits and all
  // commits.
  insta::assert_snapshot!("several_plan", sort_blocks(&sb.versio_with(&["-l", "smart", "plan"], &env), 2));
  insta::assert_snapshot!("several_files", sort_blocks(&sb.versio_with(&["-l", "smart", "files"], &env), 0));
  let changes = sb.versio_with(&["-l", "smart", "changes"], &env);
  // The commit of the previous release, and those before it, are not changes.
  let prev = sb.git(&["rev-parse", "versio-prev^{commit}"]);
  let (_, commits) = changes.split_once("\ncommits:\n").unwrap();
  assert!(!commits.contains(prev.trim()), "{}", changes);
  insta::assert_snapshot!("several_changes", sort_blocks(&sort_blocks(&changes, 6), 2));
}
