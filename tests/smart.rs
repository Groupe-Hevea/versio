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
