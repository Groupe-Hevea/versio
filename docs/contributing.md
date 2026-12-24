# Contributing to Versio

This page is for developers that want to contribute to the Versio
application. It assumes that you already have basic familiarity with
building Rust programs.

See ex. [the book](https://doc.rust-lang.org/book/index.html), or
elsewhere on the internet for help getting started with rust.

Also, make sure you've read the project [README](../README.md) and
[Installation page](./installing.md) so that you have an idea of how
Versio must be installed.

## Project structure

Here is the structure of "versio":

```
versio
├─ README.md
├─ docs
│  ├─ contributing.md  . . . . . . . .  this document
│  └─ ...
├─ Cargo.toml, Cargo.lock  . . . . . .  project file, deps locking
├─ Taskfile.yml  . . . . . . . . . . .  dev tasks (`task ci`, builds)
├─ aqua/  . . . . . . . . . . . . .  pinned tools (one file per tool in aqua/imports/)
├─ rust-toolchain.toml . . . . . .  pinned Rust toolchain
├─ rustfmt.toml, deny.toml . . . . . .  format and dependency policies
├─ src
│  ├─ main.rs, cli.rs  . . . . . . . .  entry point, command-line options
│  ├─ commands.rs  . . . . . . . . . .  one function per subcommand
│  ├─ mono.rs  . . . . . . . . . . . .  the monorepo: repository, current
│  │                                    snapshot and staged release
│  ├─ config/  . . . . . . . . . . . .  `.versio.yaml`: reading, validation,
│  │                                    projects, locations, sizes, hooks
│  ├─ snapshot/  . . . . . . . . . . .  the projects now or at the previous
│  │                                    release: files, tags, versio-prev
│  ├─ plan/  . . . . . . . . . . . . .  the plan of a release: sizes,
│  │                                    dependencies, changelogs, decisions
│  ├─ release/ . . . . . . . . . . . .  staging, committing and tagging a
│  │                                    release; the `.versio-paused` file
│  ├─ version.rs . . . . . . . . . . .  versions and sizes
│  ├─ output.rs  . . . . . . . . . . .  what each command prints
│  ├─ template.rs, tmpl/ . . . . . . .  changelog templates
│  ├─ mark.rs, scan/ . . . . . . . . .  finding a version in a file (JSON,
│  │                                    YAML, TOML, XML, pattern)
│  ├─ git/ . . . . . . . . . . . . . .  git: gix for reads, the git command
│  │                                    for commits, tags and pushes
│  ├─ github.rs  . . . . . . . . . . .  pull requests from the GitHub API
│  ├─ vcs.rs . . . . . . . . . . . . .  VCS levels (none, local, remote...)
│  ├─ analyze.rs . . . . . . . . . . .  the analysis of the `diff` command
│  ├─ init.rs  . . . . . . . . . . . .  the `init` command
│  ├─ prefs.rs, shell.rs, errors.rs  .  user preferences, shell commands,
│  │                                    errors
│  └─ lib.rs
├─ bench/ . . . . . . . . . . . . . .  the benchmarks (see performance.md)
├─ fuzz/  . . . . . . . . . . . . . .  fuzz targets and their corpus
│                                       (a cargo workspace of its own)
├─ tests
│  ├─ common/  . . . . . . . . . . . .  end-to-end test harness (Sandbox)
│  ├─ fixtures/  . . . . . . . . . . .  configs and files of the scenarios
│  ├─ snapshots/ . . . . . . . . . . .  insta snapshots
│  └─ *.rs . . . . . . . . . . . . . .  end-to-end scenarios
└─ .github
   └─ ...  . . . . . . . . . . . . . .  GitHub Actions
```

## Running

The `versio` app is very simple with minimal runtime dependencies; you
can run it locally as described in the [use cases doc](./use_cases.md).

## Dev Guidelines

[dev guidelines]: #dev-guidelines

Here are the development guidelines for Versio. The project's tools are
pinned in `aqua/` (one file per tool in `aqua/imports/`) and `rust-toolchain.toml`; with
[aqua](https://aquaproj.github.io/) and rustup installed:

```
$ aqua policy allow aqua/aqua-policy.yaml   # once: trust this repository's aqua registry
$ aqua install
$ rustup toolchain install nightly --component rustfmt   # for rustfmt.toml
$ task ci                                                # what the CI checks
```

### Warnings

Unless there's a very good reason, you should never commit code that
compiles with warnings. In fact, it is suggested that you set the
`RUSTFLAGS='-D warnings'` before building, which treats all warnings as
errors. Most rust warnings have reasonable work-arounds; use them.

For example, "unused variable" warnings can be suppressed by starting
the variable name with an underscore (`_thing`). Of course, it's always
better to re-factor the code so that the variable doesn't exist, where
possible.

### Style

We generally adhere to the principles of "Clean Code", as described in
the first half of [Clean
Code](https://www.amazon.com/Clean-Code-Handbook-Software-Craftsmanship-ebook-dp-B001GSTOAM/dp/B001GSTOAM/ref=mt_kindle?_encoding=UTF8&me=&qid=1541523061).
This means well-chosen names; small, concise functions; limited, well
written comments; and clear boundaries of abstraction.

We also follow best Rust and Cargo practices: using references,
iterators, functional techniques, and idiomatic use of `Option`,
`Result`, `?` operator, and the type system in general. Most of this is
shown clearly in the [the
book](https://www.amazon.com/Clean-Code-Handbook-Software-Craftsmanship-ebook-dp-B001GSTOAM/dp/B001GSTOAM/ref=mt_kindle?_encoding=UTF8&me=&qid=1541523061)

### Documentation

You should keep all technical documentation--including the top-level
README, code comments, and this document--up-to-date as you make changes
to tests and code.

### Coding Format

**Always format your code!** You should format your (compiling, tested)
code before submitting a pull request, or the PR will be rejected.

We use the nightly [rust
formatter](https://github.com/rust-lang-nursery/rustfmt), and have a
`rustfmt.toml` file already committed for its use. Run `cargo +nightly
fmt -- --check` to preview changes, and `cargo +nightly fmt` to apply
them.

### Linting

**Always lint your code!** You should lint your code before submitting a
pull request, or the PR will be rejected.

[Clippy](https://github.com/rust-lang/rust-clippy) is the standard cargo
linter. Run `cargo clippy` to run all lint checks.

### Security/Dependency Auditing

**Always audit your dependencies!** If you don't, your PR will be
rejected.

We use [cargo deny](https://embarkstudios.github.io/cargo-deny/),
configured in `deny.toml`: run `task deny` to check advisories,
licenses, banned crates and sources.

### Testing

**Always run tests!** Obviously, if your code fails any unit or service
test, then your PR will be rejected.

Any new modules created should have their own set of unit tests.
Additions to modules should also expand that module's unit tests. New
functionality should expand the application's integration tests.

Run `task test` to run all unit and end-to-end tests. The end-to-end
tests (`tests/*.rs`) build throwaway git repositories, run the
`versio` binary in them and compare the outcome with the snapshots in
`tests/snapshots` ([insta](https://insta.rs/)): review any snapshot
change carefully before accepting it.

`task coverage` runs them with [cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov),
and fails when they cover less than 95% of the lines or 89% of the
regions: dependency updates merge themselves once CI is green, so the
tests must reach the code an update could break. Raise the thresholds
when the coverage goes up; `task coverage -- --html` shows what the
tests miss. On `main`, CI writes the share of lines covered to
`coverage.json` on the `badges` branch, which the README badge reads.

### Fuzzing

The `fuzz/` directory holds [cargo-fuzz](https://rust-fuzz.github.io/book/cargo-fuzz.html)
targets: the four scanners (`scan_json`, `scan_yaml`, `scan_toml`,
`scan_xml`: a path, a newline, then the file), `.versio.yaml` reading
(`config`), versions (`version`), conventional commit types
(`commit_kind`), GitHub remote URLs (`github_remote`), the annotation of
the previous release tag (`prev_annotation`), the paths and patterns of
the projects (`paths`) and the builtin changelog templates (`changelog`). Besides not panicking, each checks invariants:
a scanner's release replaces exactly the value it found, a bumped
version is greater, and so on. They reach versio through the
`fuzzing` feature, which is not part of its API.

cargo-fuzz comes from aqua; it needs the nightly toolchain:

```
$ rustup toolchain install nightly
$ task fuzz TARGET=scan_yaml SECONDS=600
```

A crash is saved in `fuzz/artifacts/<target>/`. Shrink it with
`cargo +nightly fuzz tmin <target> <file>` (in `fuzz/`, with the
`--target` that `task fuzz` uses), add it as a unit test next to the
code it breaks, then fix it. A run adds what it finds to
`fuzz/corpus/<target>/`: shrink the corpus with `cargo +nightly fuzz cmin`
before committing it, and keep it small. The `fuzz` workflow runs every
target each week, and uploads its crashes. The targets also build on
stable, without the sanitizers: `task lint` runs clippy on them, so a
pull request that breaks them fails at once.

### Benchmarks

`task bench:stress` and `task bench:smart` time a release build on generated
monorepos, and tell whether two builds print the same: see
[Performance](./performance.md), which records the numbers.

## Continuous integration

Every pull request runs `task ci` (format, clippy, workflow linters
including [zizmor](https://docs.zizmor.sh/), tests and their coverage, `cargo deny`),
builds every published target, runs the tests on macOS and smoke-tests
each binary, arm64 included. The `ci-ok` job sums this up: it's the
check required to merge into `main`.

`main` only takes pull requests (squash or rebase, linear history), and
only the release workflow creates, moves or deletes tags.

### Security of the build

- Workflows start with no permissions; each job asks for the ones it
  needs, with a comment saying why. Actions are pinned by commit SHA
  (Renovate keeps them up to date), checkouts don't keep their
  credentials, and `task lint:workflows` (actionlint, ghalint, zizmor
  `--pedantic`) checks all of this.
- The tools come from [aqua](https://aquaproj.github.io/), which checks
  every download against `aqua/aqua-checksums.json` and refuses one with no
  checksum. After changing a tool's version in `aqua/imports/` or the
  version of the aqua registry, run `aqua update-checksum` and commit
  the result, or CI fails. On Renovate's pull requests, the `aqua
  checksums` workflow does it, then runs CI again.
- Renovate types its updates of the cargo dependencies and of the Rust
  toolchain, and its vulnerability alerts, as `fix`, as these reach the
  binaries: the release workflow then publishes a
  release with them. The updates of the tools (aqua, GitHub Actions)
  stay `build`, as they don't change the binaries.
- Updates merge themselves, once `ci-ok` is green, and only a week
  after their release: a malicious or broken version is usually yanked
  by then. Security fixes don't wait. Major versions, and minor
  versions of crates before 1.0, wait together in one `breaking
  updates` pull request, which never merges itself: adapt the code to
  them there.
- `cargo deny` checks advisories, licenses and sources of the
  dependencies; the code itself forbids `unsafe`.
- The `scorecard` workflow runs the [OpenSSF
  Scorecard](https://scorecard.dev/) on `main` and every week, and
  reports its findings in code scanning.
- Vulnerabilities are reported privately: see
  [SECURITY.md](../SECURITY.md).

## Releasing

The `release` workflow (every Monday, or run manually from GitHub
Actions, on `main` only) uses Versio itself, built from the current commit, to bump the
version and write the changelog. It pushes with a deploy key, the only
identity allowed to push to `main` and to write tags; the key lives in
the `release` environment, which only serves `main`. The workflow then
builds the binaries without any cache, attests their provenance and
publishes them, with their `SHA256SUMS`, on an immutable GitHub
release. [SECURITY.md](../SECURITY.md) explains how to verify them.

If a build fails after the version was pushed, re-run the failed jobs:
they build from the release tag.

### First release

A release starts from the `versio-prev` tag, which records the version
of each project at the previous release. The fork has none yet, and
only the deploy key may create tags: an admin creates it once, by hand.
It goes on the last release of upstream, 0.8.5, so that the commits made
since (the last upstream fix and the fork's work) make the first
release.

1. Let the admins create tags for a moment: add the repository admin
   role (id 5) as bypass actor of the `release tags` ruleset, next to
   the deploy key.

   ```
   $ ruleset=$(gh api repos/Groupe-Hevea/versio/rulesets --jq '.[] | select(.name == "release tags") | .id')
   $ gh api -X PUT "repos/Groupe-Hevea/versio/rulesets/$ruleset" --input - <<'EOF'
   {"bypass_actors": [
     {"actor_id": null, "actor_type": "DeployKey", "bypass_mode": "always"},
     {"actor_id": 5, "actor_type": "RepositoryRole", "bypass_mode": "always"}
   ]}
   EOF
   ```

2. Create the annotated tag on the last upstream release commit
   (`build(deploy): Versio update versions`, version 0.8.5; `0` is the
   id of the project in `.versio.yaml`), and push it:

   ```
   $ git fetch origin
   $ git tag --annotate --message '{"versions":{"0":"0.8.5"}}' versio-prev 8279243
   $ git push origin refs/tags/versio-prev
   ```

   `versio -l local release --dry-run` then plans the first release:
   0.8.5 -> 1.0.0, as the fork has breaking changes.

3. Remove the bypass at once:

   ```
   $ gh api -X PUT "repos/Groupe-Hevea/versio/rulesets/$ruleset" --input - <<'EOF'
   {"bypass_actors": [{"actor_id": null, "actor_type": "DeployKey", "bypass_mode": "always"}]}
   EOF
   $ gh api "repos/Groupe-Hevea/versio/rulesets/$ruleset" --jq .bypass_actors
   ```

Then run the `release` workflow: from now on it moves `versio-prev`
itself.

To build the release binaries locally:

```
$ task build:musl                                 # static Linux x86_64 and arm64
$ task build:target TARGET=aarch64-apple-darwin   # on macOS
```
