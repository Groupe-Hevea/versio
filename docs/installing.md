# Installing

Versio is a single static binary.

## Requirements

- `git` in the `PATH`, for releases and at the `remote` and `smart` VCS
  levels: Versio reads repositories by itself, but commits, tags and
  pushes with the `git` command, so that your git configuration
  (signing, credentials) applies. The identity of the release commit and
  tag comes from the `commit` config (see [the reference](./reference.md)),
  not from `user.name` and `user.email`.
- `bash`, if your configuration uses hooks or `get`/`set` commands.

## Versio itself

Download the binary for your platform from the
[Releases page](https://github.com/Groupe-Hevea/versio/releases), and
check it against the `SHA256SUMS` file published alongside:

| Platform                 | Asset                                  |
| ------------------------ | -------------------------------------- |
| Linux x86_64 (static)    | `versio__x86_64-unknown-linux-musl`    |
| Linux arm64 (static)     | `versio__aarch64-unknown-linux-musl`   |
| macOS Apple Silicon      | `versio__aarch64-apple-darwin`         |
| macOS Intel              | `versio__x86_64-apple-darwin`          |

Each binary also carries a build provenance attestation, which proves it
was built by this repository's release workflow:

```
gh attestation verify versio__x86_64-unknown-linux-musl --repo Groupe-Hevea/versio
```

The Linux binaries are statically linked: they don't depend on the
system's libc, and run on any distribution.

```
curl -fsSL -o ~/.local/bin/versio \
  https://github.com/Groupe-Hevea/versio/releases/download/<version>/versio__x86_64-unknown-linux-musl
chmod +x ~/.local/bin/versio
```

The first time you run the binary on macOS, you may need to allow it to
run.

## From source

With the [Rust](https://www.rust-lang.org/tools/install) toolchain:

```
cargo install --locked --git https://github.com/Groupe-Hevea/versio
```

See the [contributing guide](./contributing.md) to build the release
binaries yourself.
