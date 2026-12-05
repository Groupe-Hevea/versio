//! Golden tests for the parsing of `.versio.yaml`: a config using every feature, and the errors of invalid ones.

use super::ConfigFile;
use crate::version::Size;
use std::collections::BTreeMap;

const FULL: &str = r#"
options:
  prev_tag: "release-prev"
  branch: "main"

commit:
  message: "chore(release): bump"
  author: "Release Bot"
  email: "bot@example.com"

projects:
  - name: "web"
    id: 1
    root: "web"
    includes: ["src/**/*", "package.json"]
    excludes: ["src/generated/**/*"]
    labels: "frontend"
    tag_prefix: "web"
    changelog: "CHANGELOG.md"
    version:
      file: "package.json"
      json: "version"
    also:
      - file: "chart.yaml"
        yaml: "appVersion"
        format: "v{{v}}"
      - file: "README.md"
        pattern: 'web@(\d+\.\d+\.\d+)'
        optional: true
      - file: "VERSION"
    depends:
      2:
        size: "match"
        files:
          - file: "deps.toml"
            toml: ["dependencies", "api", "version"]
      3:
        size: "minor"
    hooks:
      post_write: "npm install --package-lock-only"

  - name: "api"
    id: 2
    root: "api"
    labels: ["backend", "service"]
    tag_prefix: "api"
    tag_prefix_separator: "/"
    floating_tags: [major, minor]
    changelog:
      file: "CHANGES.md"
      template: "builtin:json"
    version:
      file: "pom.xml"
      xml: "project.version"
    depends:
      3:
        size: "none"

  - name: "lib"
    id: 3
    root: "lib"
    tag_prefix: "lib"
    subs:
      dirs: "v<>"
      tops: [0, 1]
    version:
      tags:
        majors: [0, 1]

  - name: "tool"
    id: "4"
    tag_prefix: ""
    version:
      tags:
        default: "0.1.0"

  - name: "script"
    id: 5
    version:
      get: "  cat ver.txt  "
      set: " tee ver.txt "

  - name: "docs"
    id: 6
    root: "docs"
    version:
      file: "versions.yml"
      yaml: "docs.0.version"

sizes:
  use_angular: true
  major: [breaking, "!"]
  minor: [Feature]
  patch: [fix, "-"]
  none: [docs]
  empty: [wip]
  fail: ["*"]
"#;

/// The Debug output of `file`, with its hash maps sorted: their iteration order changes from one run to the next.
/// The sizes and the hooks are moved out of `file` and printed after it, so they show up empty inside it.
fn stable_debug(mut file: ConfigFile) -> String {
  let sizes: BTreeMap<String, Size> = std::mem::take(&mut file.sizes).into_iter().collect();
  let hooks: BTreeMap<_, BTreeMap<_, _>> = file
    .projects
    .iter_mut()
    .map(|p| (p.id.to_string(), std::mem::take(&mut p.hooks.hooks).into_iter().collect()))
    .filter(|(_, hooks): &(_, BTreeMap<_, _>)| !hooks.is_empty())
    .collect();
  format!("{:#?}\nsizes: {:#?}\nhooks: {:#?}\n", file, sizes, hooks)
}

#[test]
fn full_config() {
  insta::assert_snapshot!("full_config", stable_debug(ConfigFile::read(FULL).unwrap()));
}

#[test]
fn empty_config() {
  insta::assert_snapshot!("empty_config", stable_debug(ConfigFile::read("{}").unwrap()));
}

/// What versio uses when there is no `.versio.yaml`: unlike an empty file, it knows the conventional commit types.
#[test]
fn missing_config() {
  insta::assert_snapshot!("missing_config", stable_debug(ConfigFile::default()));
}

#[test]
fn unknown_project_keys_are_refused() {
  let config = "projects:\n  - name: p\n    id: 1\n    colour: blue\n    version: { file: f }\n";
  assert!(ConfigFile::read(config).is_err());
}

/// YAML scalars that aren't strings (`1`, `true`) are read as strings where a string is expected, even in lists.
#[test]
fn scalars_are_read_as_strings() {
  let config = r#"
projects:
  - name: p
    id: 1
    labels: [1, true]
    changelog: { file: 1, template: true }
    hooks: { post_write: 1 }
    version: { get: 1, set: true }
    also:
      - { file: 2, json: [a, 0] }
sizes:
  major: [1, true]
"#;
  let config = ConfigFile::read(config).unwrap();
  let project = &config.projects[0];
  assert_eq!(project.labels, ["1", "true"]);
  assert_eq!(
    (project.changelog.as_ref().unwrap().file(), project.changelog.as_ref().unwrap().template()),
    ("1", "true")
  );
  assert_eq!(project.hooks.hooks["post_write"].cmd, "1");
  assert_eq!(format!("{:?}", project.version), r#"Cmd(Getter { cmd: "1" }, Setter { cmd: "true" })"#);
  assert_eq!(project.also[0].picker().picker_type(), "json");
  assert_eq!((config.sizes["1"], config.sizes["true"]), (Size::Major, Size::Major));
}

/// A minimal valid project, with `VERSION` replaced by the given location.
const ONE_PROJECT: &str = "projects:\n  - name: p\n    id: 1\n    tag_prefix: p\n    version: VERSION\n";

#[test]
fn invalid_configs() {
  let location = |loc: &str| ONE_PROJECT.replace("VERSION", loc);
  let cases: Vec<(&str, String)> = vec![
    ("unknown location key", location("{ file: f, colour: blue }")),
    ("file and tags", location("{ file: f, tags: { default: 1.0.0 } }")),
    ("file and get", location("{ file: f, get: cat f, set: tee f }")),
    ("tags and set", location("{ tags: { default: 1.0.0 }, get: cat f, set: tee f }")),
    ("tags and format", location("{ tags: { default: 1.0.0 }, format: x }")),
    ("get without set", location("{ get: cat f }")),
    ("set without get", location("{ set: tee f }")),
    ("no location", location("{ format: x }")),
    ("pattern and parts", location("{ file: f, pattern: x, json: version }")),
    ("several formats", location("{ file: f, json: a, toml: b }")),
    ("optional tags", location("{ tags: { default: 1.0.0 }, optional: true }")),
    ("optional false on tags", location("{ tags: { default: 1.0.0 }, optional: false }")),
    ("optional false on get/set", location("{ get: cat f, set: tee f, optional: false }")),
    ("optional version", location("{ file: f, optional: true }")),
    ("unknown tags spec", location("{ tags: { latest: true } }")),
    ("bad changelog", ONE_PROJECT.replace("VERSION", "{ file: f }\n    changelog: [a]")),
    ("bad labels", ONE_PROJECT.replace("VERSION", "{ file: f }\n    labels: { a: b }")),
    ("bad relative size", ONE_PROJECT.replace("VERSION", "{ file: f }\n    depends: { 2: { size: huge } }")),
    ("bad floating tag", ONE_PROJECT.replace("VERSION", "{ file: f }\n    floating_tags: [patch]")),
    (
      "floating tags without prefix",
      location("{ file: f }").replace("    tag_prefix: p\n", "    floating_tags: [major]\n")
    ),
    ("negative id", location("{ file: f }").replace("id: 1", "id: -1")),
    ("malformed id", location("{ file: f }").replace("id: 1", "id: \"1 [2\"")),
    ("missing name", location("{ file: f }").replace("  - name: p\n    id", "  - id")),
    ("missing version", ONE_PROJECT.replace("    version: VERSION\n", "")),
    ("illegal tag prefix", location("{ file: f }").replace("tag_prefix: p", "tag_prefix: \"a*b\"")),
    ("duplicate id", format!("{}{}", location("{ file: f }"), "  - name: q\n    id: 1\n    version: { file: g }\n")),
    ("duplicate name", format!("{}{}", location("{ file: f }"), "  - name: p\n    id: 2\n    version: { file: g }\n")),
    (
      "duplicate tag prefix",
      format!("{}{}", location("{ file: f }"), "  - name: q\n    id: 2\n    tag_prefix: p\n    version: { file: g }\n")
    ),
    ("duplicate kind", "sizes:\n  major: [feat]\n  minor: [FEAT]\n".to_string()),
    ("unknown sizes key", "sizes:\n  huge: [feat]\n".to_string()),
    ("unknown size", "sizes:\n  minor: feat\n".to_string()),
    ("bad commit", "commit: \"message\"\n".to_string()),
    ("unknown top-level key", format!("{}{}", location("{ file: f }"), "colour: blue\n")),
    ("unknown project key", location("{ file: f }\n    colour: blue")),
    ("unknown changelog key", location("{ file: f }\n    changelog: { file: c, colour: blue }")),
    ("unknown options key", format!("{}{}", location("{ file: f }"), "options: { brnach: main }\n")),
    ("unknown commit key", format!("{}{}", location("{ file: f }"), "commit: { mesage: x }\n")),
    ("unknown depends key", location("{ file: f }\n    depends: { 2: { sizes: minor } }")),
    ("unknown subs key", location("{ tags: { majors: [0] } }\n    subs: { dir: v<> }")),
    ("subs dirs without placeholder", location("{ tags: { default: 1.0.0 } }\n    subs: { dirs: v }")),
    ("subs dirs with two placeholders", location("{ tags: { default: 1.0.0 } }\n    subs: { dirs: v<>-<> }")),
    ("subs of a sub id", location("{ tags: { default: 1.0.0 } }\n    subs: {}").replace("id: 1", "id: \"1 [2]\"")),
    ("unknown default tags key", location("{ tags: { default: 1.0.0, colour: blue } }")),
    ("tags and pattern", location("{ tags: { default: 1.0.0 }, pattern: x }")),
    ("tags and parts", location("{ tags: { default: 1.0.0 }, json: version }")),
    ("get/set and pattern", location("{ get: cat f, set: tee f, pattern: x }")),
    ("get/set and parts", location("{ get: cat f, set: tee f, toml: version }")),
    ("get/set and format", location("{ get: cat f, set: tee f, format: x }")),
    ("unknown hook", location("{ file: f }\n    hooks: { pre_tag: echo }")),
    ("negative index", location("{ file: f, json: [a, -1] }")),
    ("fractional index", location("{ file: f, json: [a, 1.5] }")),
    ("empty json parts", location("{ file: f, json: [] }")),
    ("empty toml parts", location("{ file: f, toml: [] }")),
    ("bad pattern", location("{ file: f, pattern: \"v(\" }")),
    ("pattern without a group", location("{ file: f, pattern: \"v[0-9.]+\" }")),
  ];

  let report: String = cases
    .iter()
    .map(|(name, config)| match ConfigFile::read(config) {
      Ok(_) => panic!("{} should be refused:\n{}", name, config),
      Err(e) => format!("{}:\n  {:#}\n", name, e)
    })
    .collect();
  insta::assert_snapshot!("invalid_configs", report);
}
