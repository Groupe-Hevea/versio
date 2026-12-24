# Versio

[![CI](https://github.com/Groupe-Hevea/versio/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/Groupe-Hevea/versio/actions/workflows/ci.yml?query=branch%3Amain)
[![Release](https://img.shields.io/github/v/release/Groupe-Hevea/versio?sort=semver)](https://github.com/Groupe-Hevea/versio/releases/latest)
[![OpenSSF Scorecard](https://api.scorecard.dev/projects/github.com/Groupe-Hevea/versio/badge)](https://scorecard.dev/viewer/?uri=github.com/Groupe-Hevea/versio)
[![Coverage](https://img.shields.io/endpoint?url=https%3A%2F%2Fraw.githubusercontent.com%2FGroupe-Hevea%2Fversio%2Fbadges%2Fcoverage.json)](./docs/contributing.md#testing)
[![Fuzzing](https://github.com/Groupe-Hevea/versio/actions/workflows/fuzz.yml/badge.svg?branch=main)](https://github.com/Groupe-Hevea/versio/actions/workflows/fuzz.yml)
[![Rust 1.100+](https://img.shields.io/badge/rust-1.100%2B-orange?logo=rust)](https://www.rust-lang.org/)
[![Renovate](https://img.shields.io/badge/renovate-enabled-brightgreen?logo=renovatebot)](https://github.com/Groupe-Hevea/versio/issues?q=is%3Aissue+author%3Aapp%2Frenovate)

Versio (pronounced _vir_-zhee-oh) manages the versions of your projects.
It bumps [semantic version numbers](https://semver.org/) from
[conventional commits](https://www.conventionalcommits.org/), writes
changelogs, tags and pushes releases. It shines on
[monorepos](https://en.wikipedia.org/wiki/Monorepo): each project gets
its own version, and a change in one bumps the projects that depend on
it.

## Quick start

Download the binary for your platform from the
[latest release](https://github.com/Groupe-Hevea/versio/releases/latest) and check its
provenance (see [Installing](./docs/installing.md) for the other ways):

```
$ gh release download --repo Groupe-Hevea/versio --pattern versio__x86_64-unknown-linux-musl
$ gh attestation verify versio__x86_64-unknown-linux-musl --repo Groupe-Hevea/versio
$ install -m 755 versio__x86_64-unknown-linux-musl ~/.local/bin/versio
```

Then, in your repository:

```
$ versio init             # writes .versio.yaml
$ git add .versio.yaml .gitignore
$ git commit -m "build: add versio management"
$ git push
$ versio release --dry-run  # what the release would do
$ versio release
```

The [use cases](./docs/use_cases.md) show how to fit Versio into your
flow and your CI.

## How it works

1. `.versio.yaml` lists your projects and where each keeps its version:
   a manifest (`package.json`, `Cargo.toml`, `pom.xml`, any JSON, YAML,
   TOML or XML file) or a git tag, as Go and Terraform modules do.
2. Versio reads the versions recorded at the previous release, in the
   `versio-prev` tag, and the conventional commits made since, on the
   paths of each project.
3. It bumps each version accordingly, writes the changelogs, then
   commits, tags and pushes the release in a single atomic push.

## Features

| Feature | |
| --- | --- |
| [Pull request scanning](./docs/pr_scanning.md) | Groups commits by GitHub pull request in the changelog, and "unsquashes" squashed ones. |
| [Version tags](./docs/version_tags.md) | Keeps a version in git tags instead of a file. |
| [Major subdirectories](./docs/subs.md) | Handles `v2/`, `v3/`… subdirectories as separate majors. |
| [Changelogs](./docs/changelog.md) | Builtin or [liquid](https://shopify.github.io/liquid/) templates, or JSON for your own pipeline. |
| [Version chains](./docs/chains.md) | Bumps the projects that depend on a changed one. |
| [VCS levels](./docs/vcs_levels.md) | Works with no repository, locally, or with the remote. |
| [Signing](./docs/signing.md) | Signs the release commit and tags as your git configuration says. |
| [Large monorepos](./docs/performance.md) | Plans thousands of projects over hundreds of thousands of commits. |

The [reference](./docs/reference.md) covers every command and option, and
the format of `.versio.yaml`.

## About this fork

This is Groupe Hévéa's maintained fork of
[chaaz/versio](https://github.com/chaaz/versio), which is no longer
maintained. Compared with upstream 0.8.5, it:

- reads repositories with [gitoxide](https://github.com/GitoxideLabs/gitoxide)
  and leaves commits, tags and pushes to the `git` command, so your git
  configuration (signing, credentials) applies; the release commit and
  tag are made by the identity of the `commit` config, not git's;
- publishes a release in a single atomic push: the branch only moves
  forward, and a tag only moves if nobody else moved it (with
  `--lock-tags`, the version tags never move);
- when a release fails, from writing its files (setters and `post_write`
  hooks included) to its push, puts the working tree, the branch and the
  tags back where they were (but the files that git ignores), so that it
  can simply run again; nothing is pushed unless all of it succeeded;
- ships static Linux binaries (x86_64 and arm64) that run on any
  distribution, with no OpenSSL, libgit2 or GnuPG dependency;
- produces deterministic output (projects and hooks in id order);
- refuses changelog templates fetched over plain http.

## Quality and security

- Every pull request is linted, tested on Linux and macOS with at least
  95% of the lines covered, audited with `cargo deny`, and builds every
  published binary. The parsers and templates are fuzzed every week.
- Releases are built from the sources alone, with no cache, and published
  on immutable GitHub releases with `SHA256SUMS`, a build provenance
  attestation and a CycloneDX SBOM; the binaries embed their dependency
  list for `cargo audit bin`.
- Dependencies are updated by Renovate, a week after their release;
  security fixes at once.
- Report vulnerabilities privately: see [SECURITY.md](./SECURITY.md).

## Troubleshooting

See [Troubleshooting](./docs/troubleshooting.md). Most of the time, it
comes down to running Versio with logs and backtraces:

```
RUST_LOG=versio=trace RUST_BACKTRACE=1 versio <command>
```

## Contributing

Issues and pull requests are welcome. Versio is written in Rust; the
[contributing guide](./docs/contributing.md) explains how to build, test
and release it. Versio releases itself.

## License

See [LICENSE.txt](./LICENSE.txt).
