# Docker & Multi-arch Builds

## Dockerfile

Two-stage musl build:

1. **Dependency layer**: copies `Cargo.toml` and `Cargo.lock`, writes stub `src/` files, then runs `cargo build --release`. The stub `src/lib.rs` is empty, so the `graphql-client` derive does not run and the build does not need the schema.
2. **Source layer**: copies `schema/` and the real `src/`, then rebuilds just this crate. A schema update rebuilds only this layer.

`TARGETARCH` selects between `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`. The final stage is `FROM scratch` — binaries are fully static (musl + rustls, no libc, no OpenSSL).

## Release multi-arch pipeline

`.github/workflows/ci-docker-image.yml` is a reusable workflow that builds each platform on a native runner:

- `linux/amd64` → `ubuntu-24.04`
- `linux/arm64` → `ubuntu-24.04-arm`

When `publish` is true (the release workflow), each job pushes an image digest, and a final `merge` job combines them into a multi-arch manifest via `docker buildx imagetools create`. No QEMU.

## GoReleaser binary distribution

`.goreleaser.yml` uses `cargo-zigbuild` to cross-compile four targets (linux amd64/arm64, darwin amd64/arm64). The `publish-binaries` job of `release.yml` runs it on one `macos-latest` runner. Zig is used purely as a cross-linker for C deps (e.g. `ring`); the Rust compiler is still `rustc`.

The `binaries` job of `ci.yml` runs the same config with `goreleaser build --snapshot --clean --parallelism 1` on every PR and every push to `main`. It does not upload the binaries.

Both jobs run the builds one at a time with `--parallelism 1`. `cargo-zigbuild` creates its `ar` and `lib` symlinks without a lock, so two builds that start together can fail with `File exists`. Cargo locks the build directory, so the builds wait for each other anyway.

`setup-zig` keeps its cache in `.zig-cache/` in the repository. `.gitignore` lists it, because `goreleaser release` stops when the git tree has untracked files. A restored cache, for example in a job that runs again, adds these files.
