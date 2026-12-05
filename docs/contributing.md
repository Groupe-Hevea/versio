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
├─ LICENSE.md
├─ README.md
├─ docs
│  ├─ contributing.md  . . . . . .  this document
│  └─ ...
├─ Cargo.toml  . . . . . . . . . .  project file
├─ Cargo.lock  . . . . . . . . . .  deps locking
├─ rustfmt.toml  . . . . . . . . .  format config
├─ src
│  └─ ...          . . . . . . . .  src and unit tests
├─ tests
│  └─ ...          . . . . . . . .  integration tests
└─ .github
   └─ ...          . . . . . . . .  GitHub Actions
```

<!--
TODO: Further work:

└─ builds
   ├─ deploy
   │  ├─ build-app.sh  . . . . . .  deploy build script
   │  └─ ...       . . . . . . . .  deploy support
   └─ test
      ├─ service-tests.sh  . . . .  test run script
      └─ docker-compose.yml  . . .  test run config
-->

## Running

The `versio` app is very simple with minimal runtime dependencies; you
can run it locally as described in the [use cases doc](./use_cases.md).

## Dev Guidelines

[dev guidelines]: #dev-guidelines

Here are the development guidelines for Versio. The project's tools are
pinned in `aqua.yaml` and `rust-toolchain.toml`; with
[aqua](https://aquaproj.github.io/) and rustup installed:

```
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
tests (`tests/release.rs`) build throwaway git repositories, run the
`versio` binary in them and compare the outcome with the snapshots in
`tests/snapshots` ([insta](https://insta.rs/)): review any snapshot
change carefully before accepting it.

## Continuous integration

Every pull request runs `task ci` (format, clippy, workflow linters
including [zizmor](https://docs.zizmor.sh/), tests, `cargo deny`),
builds every published target, runs the tests on macOS and smoke-tests
each binary, arm64 included. The `ci-ok` job sums this up: it's the
check required to merge into `main`.

`main` only takes pull requests (squash or rebase, linear history), and
only the release workflow creates, moves or deletes tags.

## Releasing

The `release` workflow (run manually from GitHub Actions, on `main`
only) uses Versio itself, built from the current commit, to bump the
version and write the changelog. It pushes with a deploy key, the only
identity allowed to push to `main` and to write tags; the key lives in
the `release` environment, which only serves `main`. The workflow then
builds the binaries without any cache, attests their provenance and
publishes them, with their `SHA256SUMS`, on an immutable GitHub
release.

If a build fails after the version was pushed, re-run the failed jobs:
they build from the release tag.

To build the release binaries locally:

```
$ task build:musl                                 # static Linux x86_64 and arm64
$ task build:target TARGET=aarch64-apple-darwin   # on macOS
```
