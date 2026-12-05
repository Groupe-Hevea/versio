# VCS Signing

Versio reads signed commits and tags, and can sign the commits and tags
it creates.

## Reading signed work

Versio reads commits and tags that carry a signature without any
configuration.

> Versio does not _verify_ signatures: the
> [Git Documentation](https://git-scm.com/book/en/v2/Git-Tools-Signing-Your-Work)
> explains how to do that.

## Signing your work

Versio creates its release commit and tags with the `git` command, so
signing works as it does for `git commit` and `git tag`: any signing
method git supports works, GPG, SSH or X.509 alike.

The identity is the exception: Versio sets the author and committer of
the commit, and the tagger of the annotated tag, from the `commit`
config (`author` and `email`, `Versio <noreply@versio.invalid>` by
default), never from `user.name` and `user.email`. To sign:

- set `commit.author` and `commit.email` in `.versio.yaml` to the
  identity of the key: GitHub shows a signed commit as verified only if
  its email is a verified email of the key's owner;
- set `user.signingKey`: without it, git picks the key from the
  committer, the identity of the `commit` config, which may have none.

Then the git settings:

- `commit.gpgSign`: set to `true` to sign the release commit.
- `tag.gpgSign` (or `tag.forceSignAnnotated`): set to `true` to sign
  the "prev tag" (default: `versio-prev`), which is annotated. Project
  tags (from `tag_prefix`) are lightweight tags, never signed.
- `gpg.format` and `user.signingKey`: choose the signing method and
  key, as described in the
  [git-config documentation](https://git-scm.com/docs/git-config#Documentation/git-config.txt-gpgformat).

For example, to sign with an SSH key, which GitHub can verify:

```
git config --global gpg.format ssh
git config --global user.signingKey ~/.ssh/id_ed25519.pub
git config --global commit.gpgSign true
git config --global tag.gpgSign true
```

## Unattended signing

Versio usually runs in CI, where nobody can type a passphrase. The
signing program (`gpg`, `ssh-keygen`, ...) must be able to sign without
prompting: use an agent loaded with the key (`ssh-agent`, `gpg-agent`),
or a key without a passphrase provided through the CI's secret storage.

Upgrading from Versio 0.8 or earlier: the `versio.keypath` setting and
OpenPGP key files are no longer used; configure git as above instead.
