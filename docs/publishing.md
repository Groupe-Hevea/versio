# Publishing

Versio decides the new versions, writes them, and commits, tags and
pushes the release. It doesn't publish your software: there is no
command for that. Your CI does it, from what `versio release` leaves.

## From the tags

The simplest way is to publish when a version tag arrives. Give your
project a `tag_prefix`, and have your CI run on the tags that it makes:
for a prefix of `web`, those are `web-v1.2.3`.

```yaml
on:
  push:
    tags: ["web-v*"]
```

On GitHub Actions, a tag pushed with the workflow's own `GITHUB_TOKEN`
doesn't start another workflow: push the release with a deploy key or
the token of an app, or publish in the workflow that releases, as below.

By default, a release also moves the tag of a project whose changes don't
raise its version. Use `versio release --lock-tags` if each version is
only published once, or if your tags are immutable: see [Version
Tags](./version_tags.md).

## In the workflow that releases

Compare the version from before and after the release, and publish if it
changed. For the project of ID 1:

```bash
before=$(versio -l local get -v -i 1)
versio release --lock-tags
after=$(versio -l local get -v -i 1)
if [ "$after" != "$before" ]; then
  npm publish ./web
fi
```

In a monorepo, `versio info` gives the versions as JSON, and picks the
projects by their label. These are the NPM projects, each with its
directory:

```bash
versio -l local info --label npm --show-name --show-root --show-version
```

## Before the release is pushed

What you publish may have to be built from the released files before
anybody sees the release. `versio release --pause commit` writes the
files and stops there. Build and check, then run `versio release
--resume` to commit, tag and push, or `versio release --abort` to give
up. A `post_write` hook does the same for a command whose files belong in
the release commit, such as an update of a lock file. See the
[Reference](./reference.md).
