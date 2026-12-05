//! A small monorepo, as allopneus-ci uses versio: a workflows project that depends on action alpha, and action beta.

use super::Sandbox;

pub const CONFIG: &str = include_str!("../fixtures/monorepo.versio.yaml");
pub const CHANGELOG_TMPL: &str = include_str!("../fixtures/changelog.liquid");

/// The initial state of the monorepo, with its projects tagged at their current versions.
pub fn seed(sb: &Sandbox) {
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
}

pub fn feature_work(sb: &Sandbox) {
  sb.commit("feat: alpha learns a trick", &[("actions/alpha/action.sh", "echo alpha trick\n")]);
  sb.commit("fix: beta stops crashing", &[("actions/beta/index.js", "console.log('beta fixed');\n")]);
  sb.commit("docs: unrelated readme", &[("README.md", "hello\n")]);
}

pub fn snapshot_files(sb: &Sandbox) -> String {
  [
    "Version.toml",
    "wf/main.yml",
    "CHANGELOG.md",
    "actions/alpha/Version.toml",
    "actions/alpha/README.md",
    "actions/alpha/CHANGELOG.md",
    "actions/beta/package.json"
  ]
  .iter()
  .map(|f| format!("=== {}\n{}", f, std::fs::read_to_string(sb.work.join(f)).unwrap_or_else(|_| "<absent>\n".into())))
  .collect()
}
