# Changelog

## [Unreleased]

### Added

- `INFRAHUB_CONNECT_TIMEOUT` sets the limit of the connect in seconds, as in the SDK. The default is 10.
- `INFRAHUB_PRIORITY` sets the `X-Priority` header of the query, as in the SDK. The value is `high`, `medium` or `low`, in any case. A blank value counts as unset. Other values stop the helper with `Invalid value '<value>' for INFRAHUB_PRIORITY: expected high, medium or low.`

### Changed

- The default of `INFRAHUB_TIMEOUT` is 60 seconds, as in the SDK. Before, it was 30 seconds. The connect stops after `INFRAHUB_CONNECT_TIMEOUT`, or after `INFRAHUB_TIMEOUT` if it is shorter. With an `https://` address, this limit covers TCP, the answer of an HTTP proxy to `CONNECT` and the TLS handshake together. The SDK applies it to TCP and to TLS separately, and not to the answer of the proxy. If the helper fails with `timeout: connect`, set a longer `INFRAHUB_CONNECT_TIMEOUT`.
- If `INFRAHUB_TIMEOUT` or `INFRAHUB_CONNECT_TIMEOUT` is not a whole number of seconds, 1 or more, the helper stops with `Invalid value '<value>' for <variable>: expected a whole number of seconds, 1 or more.` The SDK also refuses a value such as `30s` or `2.5`. Before, with such a value in `INFRAHUB_TIMEOUT`, the helper used the default and did not show a message. A blank value still gives the default. The helper now reads `3.0`, `1_000` and spaces around the number, as the SDK does.
- If Infrahub answers HTTP 429, the helper sends the login or the query again, up to 10 times, as the SDK does. Before each retry, it waits for the `Retry-After` seconds (1 second without a number, 60 at most) and prints `Rate limited (HTTP 429) on <url>, retry <n> in <seconds>s` to stderr. If the address holds `user:password@`, the line does not show it. Before, the helper stopped at once with `http status: 429`.
- If there is no token and only one of `INFRAHUB_USERNAME` and `INFRAHUB_PASSWORD` has a value, the helper stops with `INFRAHUB_USERNAME and INFRAHUB_PASSWORD must both have a value`. The SDK also refuses this. Before, if the other variable was not set, the helper sent the query without a login and did not show a message.

### Fixed

- A blank `INFRAHUB_INTERNAL_ADDRESS` counts as unset, so the helper uses `[main].internal_address` from the config file. Before, an empty value failed with `bad uri: /graphql/main is missing scheme`.
- An empty or blank `INFRAHUB_API_TOKEN` counts as unset, so the helper logs in with `INFRAHUB_USERNAME` and `INFRAHUB_PASSWORD`. Before, it sent an empty `X-INFRAHUB-KEY` header and did not log in.
- A blank `INFRAHUB_USERNAME` or an empty `INFRAHUB_PASSWORD` counts as unset. If both are unset and there is no token, the helper sends the query without a login. Before, if `INFRAHUB_API_TOKEN` was not set, it sent a login with these values.
- The helper removes the spaces around the address. Before, a space after the address failed with `http: invalid uri character`.
- If the address does not start with `http://` or `https://`, the helper stops with `The Infrahub address must start with http:// or https://`. Before, `infrahub:8000` failed with `http: invalid format`, and the error for `//user:password@host` showed the password.

## [0.3.5] - 2026-12-04

### Fixed

- A config file that exists but cannot be read (a directory, no read permission on the file, not UTF-8) is an error, as in Infrahub. Before, the helper used the defaults. A missing file still gives the defaults. A path that cannot be checked counts as missing, like `Path.exists()` in Python 3.14. Examples: a path through a file, a symlink loop, or a parent directory without access. The read and parse errors of the config file now show its path.
- If the response has GraphQL errors, the helper stops with `GraphQL error: <message>`, also when the response has data. Before, it showed `No data in API response`, or it returned the credential from the data. Errors with HTTP 401 or 403 still show `http status: <code>`.

## [0.3.4] - 2026-12-04

### Fixed

- Proxy variables: the helper selects the proxy by the scheme of the Infrahub address, like httpx. `HTTPS_PROXY` no longer applies to an `http://` address, and `HTTP_PROXY` no longer applies to an `https://` address. The lowercase names win over the uppercase names. The helper trims the spaces around `NO_PROXY` entries.
- An empty or blank `INFRAHUB_TLS_CA_FILE`, `INFRAHUB_TLS_INSECURE` or `INFRAHUB_PROXY` counts as unset. Before, an empty `INFRAHUB_TLS_CA_FILE` stopped every request with `Failed to read CA file`.
- `INFRAHUB_TLS_INSECURE` accepts the same booleans as `INFRAHUB_HTTP_TLS_INSECURE`. An invalid value is an error. Before, every value other than `true`, `1` and `yes` counted as false.

## [0.3.3] - 2026-12-03

### Fixed

- Release workflow: build the binary archives on `macos-latest`. The v0.3.2 release has no binary archives, because the macOS binaries failed to link on Linux.

## [0.3.2] - 2026-12-03

### Added

- TLS settings that Infrahub uses for its own HTTP clients, in the same order: `INFRAHUB_HTTP_TLS_INSECURE` / `[http].tls_insecure`, `INFRAHUB_HTTP_TLS_CA_BUNDLE` / `[http].tls_ca_bundle`, then `INFRAHUB_TLS_CA_BUNDLE` / `[tls].ca_bundle`. A CA value is a file path or the PEM text itself.
- `INFRAHUB_DEFAULT_BRANCH` selects the branch for the GraphQL query (default `main`).

### Changed

- Without a CA setting, the helper trusts the system trust store (with `SSL_CERT_FILE` and `SSL_CERT_DIR` on Linux), not the Mozilla roots in the binary. If the system store is empty, TLS requests fail.
- `INFRAHUB_TLS_INSECURE` and `INFRAHUB_TLS_CA_FILE` apply only when no Infrahub TLS setting is set.
- The helper reads the TOML file also when `INFRAHUB_INTERNAL_ADDRESS` is set. A file that is not valid TOML is then an error.

### Fixed

- A CA file with more than one certificate: the helper trusts all of them, not only the first one.
- `infrahub-git-credential get --config-file <path>` works. The option was accepted only before the subcommand.

## [0.3.1] - 2026-12-03

### Fixed

- Release workflow: build the Intel macOS wheel on `macos-latest`, because GitHub retired the `macos-13` runner. The v0.3.0 wheels never reached PyPI, so v0.3.1 is the first release on PyPI.

## [0.3.0] - 2026-12-03

### Added

- Python wheel distribution via [maturin](https://www.maturin.rs/): both binaries are now installable with `pip` / `uv` / `poetry` (`infrahub-git-credential-helper`) and land on `PATH`, the same model as `ruff`/`ty`. Wheels are published to PyPI on release for Linux and macOS (`amd64`/`arm64`). See `dev/PACKAGING.md`.

### Changed

- Updated dependencies in `Cargo.lock`

## [0.2.0] - 2026-04-13

### Added

- Password authentication via `INFRAHUB_USERNAME` / `INFRAHUB_PASSWORD` (logs in via `/api/auth/login` to obtain a bearer token)
- Proxy support via `INFRAHUB_PROXY`
- TLS configuration: `INFRAHUB_TLS_INSECURE` and `INFRAHUB_TLS_CA_FILE`
- Configurable HTTP timeout via `INFRAHUB_TIMEOUT`
- `X-Infrahub-Tracker` header (`infrahub-git-credential-helper`) on GraphQL requests

## [0.1.2] - 2026-04-07

### Fixed

- GoReleaser: removed universal binaries in favor of per-architecture archives for consistent Linux/macOS parity

## [0.1.1] - 2026-04-07

### Fixed

- GoReleaser config: unique IDs for universal binary entries
- Release workflow: `grep -c` exit code handling for non-prerelease versions

## [0.1.0] - 2026-04-07

### Added

- `infrahub-git-credential` binary implementing the git credential helper protocol (`get`, `store`, `erase`)
- `infrahub-git-askpass` binary implementing the GIT_ASKPASS protocol
- Configuration via environment variables (`INFRAHUB_INTERNAL_ADDRESS`, `INFRAHUB_API_TOKEN`) with TOML file fallback
- GraphQL string escaping to prevent injection
- GraphQL type name validation
- Multi-arch Dockerfile producing statically linked musl binaries (`amd64`, `arm64`)
- CI workflow with formatting, linting, testing, and Docker build validation
- Release workflow with Docker image publishing and binary distribution via GoReleaser
