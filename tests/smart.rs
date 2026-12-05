//! The smart VCS level: commits grouped by pull request, squash merges "unsquashed", through the GitHub API.

mod common;

use common::Sandbox;
use common::github_api::{FakeApi, Pr};
use std::collections::HashMap;

const CONFIG: &str = include_str!("fixtures/monorepo.versio.yaml");
const CHANGELOG_TMPL: &str = include_str!("fixtures/changelog.liquid");

#[test]
fn squash_merge_is_unsquashed() {
  let sb = Sandbox::with_github_remote();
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
  let base = sb.git(&["rev-parse", "HEAD"]).trim().to_string();

  // Pull request #7: a fix then a feature on alpha, squash-merged as a mere "fix".
  sb.git(&["checkout", "-q", "-b", "feature"]);
  sb.commit("fix: alpha small fix", &[("actions/alpha/action.sh", "echo alpha fixed\n")]);
  sb.commit("feat: alpha new trick", &[("actions/alpha/action.sh", "echo alpha trick\n")]);
  let feature: Vec<String> = sb.git(&["rev-list", "main..feature"]).lines().map(String::from).collect();
  sb.git(&["checkout", "-q", "main"]);
  sb.git(&["merge", "-q", "--squash", "feature"]);
  sb.git(&["commit", "-q", "-m", "fix: alpha work (#7)"]);
  let squash = sb.git(&["rev-parse", "HEAD"]).trim().to_string();
  // Later commits push the squash commit to the API's second page of history.
  sb.commit("docs: readme", &[("README.md", "hello\n")]);
  sb.commit("docs: more readme", &[("README.md", "hello again\n")]);
  sb.git(&["push", "-q", "origin", "main", "feature", "--tags"]);

  let pr = Pr { number: 7, title: "Alpha work".into(), head_ref: "feature".into(), base_oid: base };
  let prs: HashMap<_, _> = feature.into_iter().chain([squash]).map(|oid| (oid, pr.clone())).collect();
  let api = FakeApi::start(sb.remote.clone().unwrap(), prs);
  let env = [("GITHUB_GRAPHQL_URL", api.url.as_str()), ("GITHUB_TOKEN", "fake")];

  // Commit by commit, alpha only gets a patch; pull request by pull request, the feature inside shows.
  insta::assert_snapshot!("remote_plan", sb.versio_with(&["-l", "remote", "plan"], &env));
  insta::assert_snapshot!("smart_plan", sb.versio_with(&["-l", "smart", "plan"], &env));
}
