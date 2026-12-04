# Packaging & Distribution

The helpers are distributed as a **Python wheel built by [maturin](https://www.maturin.rs/)**
(`bindings = "bin"` in `pyproject.toml`), the same model `ruff` and `ty` use.
Installing the package with `pip`/`uv`/`poetry` drops both binaries on `PATH`
(in `<env>/bin`) like a Python console script — no runtime download or
`docker COPY`. Build locally with `make wheel`.

Two things worth knowing that aren't obvious from `pyproject.toml`:

- Both binaries ship in **one** wheel — maturin supports multiple `[[bin]]`
  targets since v0.12.20 ([PR #948](https://github.com/PyO3/maturin/pull/948)).
- The version comes from `Cargo.toml` (`dynamic = ["version"]`), so the
  `Cargo.toml`-vs-tag check of the release workflow also covers the wheel:
  every build and publish job waits for it.

## CI / release flow

- **`ci.yml`** — a `wheel` job runs `maturin build` on every PR, so a packaging
  regression fails fast.
- **`release.yml`** — on `release: published`, builds wheels (Linux + macOS,
  `amd64` + `arm64`) and an sdist, then publishes to PyPI. Runs alongside the
  Docker and GoReleaser jobs.

### PyPI trusted publishing

`publish-pypi` uses OIDC trusted publishing (no API token). The PyPI project
`infrahub-git-credential-helper` has a GitHub Actions trusted publisher with
owner `opsmill`, repo `infrahub-git-credential-helper`, workflow `release.yml`.

If the repo or the workflow file gets a new name, update the publisher on PyPI
(under *Publishing*). Else `publish-pypi` fails, and the other release jobs
still succeed. To use an API token instead, drop the `id-token` permission and pass
`password: ${{ secrets.PYPI_API_TOKEN }}` to the publish action.

## How Infrahub consumes this (Option A — chosen)

Infrahub ships its Python helpers as console entry points; `uv sync` installs
them into `/.venv/bin` and the Docker stage points git at them
(`credential.helper "/usr/bin/env infrahub-git-credential"`).
[opsmill/infrahub#11875](https://github.com/opsmill/infrahub/pull/11875) (draft)
replaces them with the Rust binaries:

1. **Add the dependency** `infrahub-git-credential-helper` to Infrahub's
   `[project.dependencies]`. `uv sync` then installs the wheel into the same
   `/.venv/bin` — no Dockerfile change needed.

2. **Remove the Python helper**: `backend/infrahub/git_credential/`, its tests,
   and its `infrahub-git-credential` and `infrahub-git-askpass` console scripts.
   The names then resolve only to the Rust binaries, so the git config keeps
   working.

## Option B — vendor the Rust crate into the Infrahub monorepo (not chosen)

Move the crate into Infrahub (e.g. `backend/git_credential_rs/`) as a
[uv workspace](https://docs.astral.sh/uv/concepts/projects/workspaces/) member
with the maturin backend, and have `uv sync` build it from source.

- ➕ Single source of truth; Rust and Python change atomically; no separate
  release to coordinate.
- ➖ `uv sync` compiles Rust, so the **server build image needs a Rust toolchain**
  and pays cargo/LTO build time on every build.
- ➖ You still need cross-platform wheels for non-developer installs, so you
  often end up doing Option A anyway.
- ➖ A Rust compile error blocks the whole Infrahub build.

**Why A:** it keeps the helper independently versioned, needs no Rust toolchain
in Infrahub's build, and reuses the exact mechanism Python already uses. Option
B's monorepo atomicity doesn't outweigh adding a Rust build to the server image.
