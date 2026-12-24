//! The smart VCS level: commits grouped by pull request, squash merges "unsquashed", through the GitHub API.

mod common;

use common::Sandbox;
use common::github_api::{FakeApi, Landing, Pr, pull_request};
use common::monorepo::{CONFIG, seed};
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

  let api = FakeApi::start(&sb, prs);
  let env = [("GITHUB_GRAPHQL_URL", api.url.as_str()), ("GITHUB_TOKEN", "fake")];

  // Commit by commit, alpha only gets a patch; pull request by pull request, the feature inside shows.
  insta::assert_snapshot!("remote_plan", sb.versio_with(&["-l", "remote", "plan"], &env));
  insta::assert_snapshot!("smart_plan", sb.versio_with(&["-l", "smart", "plan"], &env));
}

/// Pull request #12 lands with its branch, #13 without: its branch is gone from the remote, but a stale
/// remote-tracking branch is left at a commit outside any pull request. Returns the pull requests of the commits.
fn missing_branch(sb: &Sandbox) -> HashMap<String, Pr> {
  seed(sb);

  let alpha = pull_request(
    sb,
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
    sb,
    13,
    "Beta fix",
    "beta-fix",
    &[("fix: beta stops crashing", &[("actions/beta/index.js", "console.log('beta fixed');\n")])],
    Landing::Squash("fix: beta (#13)")
  );
  // The branch of #13 is gone from the remote, but a stale remote-tracking branch is left, here at the stray commit:
  // it must not stand for the head of #13, which falls back to a best guess. GitHub has lost track of its head too.
  sb.git(&["update-ref", "refs/remotes/origin/beta-fix", stray.trim()]);
  let beta = beta.into_iter().map(|(oid, pr)| (oid, Pr { head_oid: None, ..pr }));
  alpha.into_iter().chain(beta).collect()
}

#[test]
fn missing_branch_with_a_stale_tracking_branch() {
  let sb = Sandbox::with_github_remote();
  let prs = missing_branch(&sb);
  sb.git(&["push", "-q", "origin", "main", "alpha-trick", "--tags"]);

  let api = FakeApi::start(&sb, prs);
  let env = [("GITHUB_GRAPHQL_URL", api.url.as_str()), ("GITHUB_TOKEN", "fake")];

  let plan = sb.versio_with(&["-l", "smart", "plan"], &env);
  assert!(!plan.contains("beta strays"), "{}", plan);
  assert!(plan.contains("  PR 13 (branch gone): best guess\n"), "{}", plan);
  insta::assert_snapshot!("missing_branch_plan", plan);
  insta::assert_snapshot!("missing_branch_changes", sb.versio_with(&["-l", "smart", "changes"], &env));
}

/// The heads of the pull requests met at once are fetched together: one the remote lacks isn't asked for again.
#[test]
fn pull_heads_are_fetched_once() {
  let sb = Sandbox::with_github_remote();
  let prs = missing_branch(&sb);
  sb.git(&["push", "-q", "origin", "main", "--tags"]);

  let api = FakeApi::start(&sb, prs);
  let env = [("GITHUB_GRAPHQL_URL", api.url.as_str()), ("GITHUB_TOKEN", "fake"), ("RUST_LOG", "versio=info")];
  let out = sb.run_with(&["-l", "smart", "plan"], &env);
  let logs = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
  assert!(out.status.success(), "{}", logs);
  for head in ["refs/pull/12/head:", "refs/pull/13/head:"] {
    let fetches = logs.lines().filter(|l| l.contains("Fetching") && l.contains(head));
    assert_eq!(fetches.count(), 1, "{}: {}", head, logs);
  }
}

/// The commits of a best guess are placeholders, which apply to no project: they are not failed conventional commits.
#[test]
fn best_guess_commits_are_not_sized() {
  let sb = Sandbox::with_github_remote();
  let prs = missing_branch(&sb);
  // A commit with no conventional type: alpha can't be sized.
  sb.commit("alpha without a type", &[("actions/alpha/action.sh", "echo alpha untyped\n")]);
  let untyped = sb.git(&["rev-parse", "--short=7", "HEAD"]);
  sb.git(&["push", "-q", "origin", "main", "alpha-trick", "--tags"]);

  let api = FakeApi::start(&sb, prs);
  let env = [("GITHUB_GRAPHQL_URL", api.url.as_str()), ("GITHUB_TOKEN", "fake")];
  let plan = sb.versio_with(&["-l", "smart", "plan"], &env);
  let failed = format!("  ! Non-parseable conventional commits: {}\n", untyped.trim());
  assert!(plan.contains(&failed), "only the untyped commit failed: {}", plan);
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

  let api = FakeApi::start(&sb, prs);
  let env = [("GITHUB_GRAPHQL_URL", api.url.as_str()), ("GITHUB_TOKEN", "fake")];

  // The pull requests of a project, the files of all pull requests, then the groups, their excluded commits and all
  // commits.
  // Each run lists them in the same order: the order they were found in.
  for command in ["plan", "files", "changes"] {
    let first = sb.versio_with(&["-l", "smart", command], &env);
    for _ in 0 .. 3 {
      assert_eq!(sb.versio_with(&["-l", "smart", command], &env), first, "{} changed between runs", command);
    }
  }
  let plan = sb.versio_with(&["-l", "smart", "plan"], &env);
  assert!(plan.contains("  Unapplied PR 10\n"), "the pull request that touches no project shows: {}", plan);
  insta::assert_snapshot!("several_plan", plan);
  insta::assert_snapshot!("several_files", sb.versio_with(&["-l", "smart", "files"], &env));
  let changes = sb.versio_with(&["-l", "smart", "changes"], &env);
  // The commit of the previous release, and those before it, are not changes.
  let prev = sb.git(&["rev-parse", "versio-prev^{commit}"]);
  let (_, commits) = changes.split_once("\ncommits:\n").unwrap();
  assert!(!commits.contains(prev.trim()), "{}", changes);
  insta::assert_snapshot!("several_changes", changes);
}

/// The placeholders of a best guess get no size: the config needs none for their kind, `-`.
#[test]
fn best_guess_needs_no_size_for_its_placeholders() {
  let sb = Sandbox::with_github_remote();
  let prs = missing_branch(&sb);
  let config = CONFIG.replace("  none: [\"*\"]\n  fail: [\"-\"]\n", "");
  assert_ne!(config, CONFIG);
  sb.commit("chore: size the conventional kinds only", &[(".versio.yaml", &config)]);
  sb.git(&["push", "-q", "origin", "main", "alpha-trick", "--tags"]);

  let api = FakeApi::start(&sb, prs);
  let env = [("GITHUB_GRAPHQL_URL", api.url.as_str()), ("GITHUB_TOKEN", "fake")];
  let plan = sb.versio_with(&["-l", "smart", "plan"], &env);
  assert!(plan.contains("  PR 13 (branch gone): best guess\n"), "{}", plan);
}

/// Local commits not pushed yet, at the smart level: GitHub doesn't know them, so the history it reports starts from
/// the remote's head, and they count as commits outside any pull request. The release publishes them with its own.
#[test]
fn smart_release_from_a_branch_ahead() {
  let sb = Sandbox::with_github_remote();
  seed(&sb);
  let prs: HashMap<_, _> = pull_request(
    &sb,
    5,
    "Alpha trick",
    "alpha-trick",
    &[("feat: alpha learns a trick", &[("actions/alpha/action.sh", "echo alpha trick\n")])],
    Landing::Squash("fix: alpha trick (#5)")
  )
  .into_iter()
  .collect();
  sb.git(&["push", "-q", "origin", "main", "alpha-trick", "--tags"]);
  // Not pushed: beta raised by hand, then a commit that touches no project.
  sb.commit(
    "feat: beta grows",
    &[("actions/beta/package.json", "{\n  \"name\": \"beta\",\n  \"version\": \"0.4.0\"\n}\n")]
  );
  sb.commit("docs: unrelated readme", &[("README.md", "hello\n")]);

  let api = FakeApi::start(&sb, prs);
  let env = [("GITHUB_GRAPHQL_URL", api.url.as_str()), ("GITHUB_TOKEN", "fake")];
  sb.versio_with(&["-l", "smart", "release"], &env);

  assert!(sb.tags().contains("alpha/v0.2.0 -> "), "the pull request is unsquashed: {}", sb.tags());
  assert!(sb.tags().contains("beta/v0.4.0 -> feat: beta grows\n"), "tagged on its latest commit: {}", sb.tags());
  assert_eq!(sb.git(&["rev-parse", "HEAD"]), sb.remote_git(&["rev-parse", "main"]), "the local commits are pushed");
  assert_eq!(sb.tags(), sb.remote_tags(), "tags pushed");
}

/// A pull request from a fork, whose branch is named `main` there: its head is the one GitHub reports, not the `main`
/// branch of the remote.
#[test]
fn pull_request_from_a_fork() {
  let sb = Sandbox::with_github_remote();
  seed(&sb);
  let prs: HashMap<_, _> = pull_request(
    &sb,
    20,
    "Alpha trick from a fork",
    "fork-main",
    &[("feat: alpha learns a trick", &[("actions/alpha/action.sh", "echo alpha trick\n")])],
    Landing::Squash("fix: alpha trick (#20)")
  )
  .into_iter()
  .map(|(oid, pr)| (oid, Pr { head_ref: "main".into(), ..pr }))
  .collect();
  sb.git(&["branch", "-q", "-D", "fork-main"]);
  sb.git(&["push", "-q", "origin", "main", "--tags"]);

  let api = FakeApi::start(&sb, prs);
  let env = [("GITHUB_GRAPHQL_URL", api.url.as_str()), ("GITHUB_TOKEN", "fake")];
  let plan = sb.versio_with(&["-l", "smart", "plan"], &env);
  assert!(plan.contains("alpha : minor\n"), "the feature of the pull request shows: {}", plan);
  assert!(plan.contains("feat: alpha learns a trick"), "{}", plan);
}

/// GitHub Enterprise Server, as its Actions name it: its pull requests are grouped, the links go to it, and its API gets
/// the token, whatever its host.
#[test]
fn enterprise_server() {
  let sb = Sandbox::with_github_remote();
  sb.git(&["remote", "set-url", "origin", "git@ghe.example.com:acme/ci.git"]);
  let prs = missing_branch(&sb);
  sb.git(&["push", "-q", "origin", "main", "alpha-trick", "--tags"]);
  let api = FakeApi::start(&sb, prs);
  let env = [
    ("GITHUB_SERVER_URL", "https://ghe.example.com"),
    ("GITHUB_GRAPHQL_URL", api.url.as_str()),
    ("GITHUB_TOKEN", "secret")
  ];

  let json = sb.versio_with(&["plan", "--id", "1", "--template", "builtin:json"], &env);
  assert!(json.contains("https://ghe.example.com/acme/ci/pull/12"), "{}", json);
  assert!(!json.contains("github.com"), "{}", json);
  let tokens = api.tokens.lock().unwrap();
  assert!(!tokens.is_empty() && tokens.iter().all(|t| t.as_deref() == Some("Bearer secret")), "{:?}", tokens);
}

/// An empty `GITHUB_TOKEN`, as a workflow sets for a secret that doesn't exist, leaves the token of the preferences.
#[test]
fn empty_token_leaves_the_one_of_the_preferences() {
  let sb = Sandbox::with_github_remote();
  let prs = missing_branch(&sb);
  sb.git(&["push", "-q", "origin", "main", "alpha-trick", "--tags"]);
  sb.write("../home/.versio/prefs.toml", "[auth]\ngithub_token = \"mine\"\n");
  let api = FakeApi::start(&sb, prs);

  sb.versio_with(&["plan"], &[("GITHUB_GRAPHQL_URL", api.url.as_str()), ("GITHUB_TOKEN", "")]);
  let tokens = api.tokens.lock().unwrap();
  assert!(!tokens.is_empty() && tokens.iter().all(|t| t.as_deref() == Some("Bearer mine")), "{:?}", tokens);
}
