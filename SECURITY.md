# Security policy

## Supported versions

Only the latest release of this fork gets security fixes: upgrade to it before
reporting a problem.

## Reporting a vulnerability

Please report vulnerabilities privately, through GitHub: open the
[Security tab](https://github.com/Groupe-Hevea/versio/security) of the
repository and choose "Report a vulnerability". Don't open a public issue or
pull request for a vulnerability.

Include what you found, how to reproduce it, the versio version and the
platform. We'll acknowledge the report, keep you informed of the fix, and credit
you in the advisory unless you'd rather not be.

## What versio runs

versio runs commands taken from the `.versio.yaml` of the repository it works
on, with the rights of its user and the environment of the job:

- the `get` and `set` commands of a `version` location: `get` runs as soon
  as a command reads the version of the project, so read-only commands such as
  `check`, `show`, `get`, `info` or `plan` run it too, while `set`
  runs when a release (or `versio set`) writes the new version;
- the hooks of a project (`post_write`), when a release writes its files.

A `.versio.yaml` is therefore code. **Never run versio, whatever the
command, on a checkout you don't trust while secrets are in reach**: for
example in a `pull_request_target` workflow on a pull request from a fork,
or in a job that holds a deploy key or a write token. Run read-only checks of
outside contributions in a job with no secrets and a read-only token.

versio also reaches the network:

- at the `remote` and `smart` VCS levels, it fetches from and pushes to the
  git remote, with the credentials of git (credential helpers, ssh agent), or
  with `GITHUB_USER` and `GITHUB_TOKEN` when both are set;
- at the `smart` level, it reads the GitHub GraphQL API with `GITHUB_TOKEN`:
  a read-only token is enough;
- a changelog template given as an `https:` URL is downloaded; plain `http:`
  is refused.

## Verifying a release binary

Each release publishes the binaries with a `SHA256SUMS` file, and GitHub
build provenance attestations signed through Sigstore.

Check that a binary was built by the release workflow of this repository:

```sh
gh attestation verify versio__x86_64-unknown-linux-musl --repo Groupe-Hevea/versio
```

Check its checksum against the release's `SHA256SUMS`:

```sh
gh release download <tag> --repo Groupe-Hevea/versio --pattern SHA256SUMS
sha256sum --check --ignore-missing SHA256SUMS
```
