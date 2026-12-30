# Infrahub Git Credential Helper

Git credential helpers for [Infrahub](https://github.com/opsmill/infrahub). These tools allow git processes to authenticate against repositories managed by Infrahub by fetching credentials from the Infrahub GraphQL API.

## Binaries

### `infrahub-git-credential`

A [git credential helper](https://git-scm.com/docs/gitcredentials) that implements the `get`, `store`, and `erase` subcommands. When git needs credentials for a remote, this helper queries Infrahub for the repository's stored credentials. `store` and `erase` are no-ops: the helper never writes to or deletes from Infrahub.

Requires `credential.useHttpPath` to be enabled:

```sh
git config --global credential.useHttpPath true
```

### `infrahub-git-askpass`

A [GIT_ASKPASS](https://git-scm.com/docs/gitcredentials#_requesting_credentials) helper. When git needs a username or password, it calls this program with a prompt string and reads the response from stdout.

## Configuration

Configuration is resolved in the following order:

| Setting | Environment Variable | TOML Config | Default |
|---------|---------------------|-------------|---------|
| Server address | `INFRAHUB_INTERNAL_ADDRESS` | `[main].internal_address` | - |
| API token | `INFRAHUB_API_TOKEN` | - | None |
| Config file path | `INFRAHUB_CONFIG` | - | `infrahub.toml` |
| Username | `INFRAHUB_USERNAME` | - | None |
| Password | `INFRAHUB_PASSWORD` | - | None |
| Timeout (seconds) | `INFRAHUB_TIMEOUT` | - | `60` |
| Connect timeout (seconds) | `INFRAHUB_CONNECT_TIMEOUT` | - | `10` |
| Proxy | `INFRAHUB_PROXY` | - | None |
| Default branch | `INFRAHUB_DEFAULT_BRANCH` | - | `main` |
| Request priority (`high`, `medium` or `low`) | `INFRAHUB_PRIORITY` | - | None |
| Skip TLS verification | `INFRAHUB_HTTP_TLS_INSECURE` | `[http].tls_insecure` | `false` |
| CA bundle (file path or PEM text) | `INFRAHUB_HTTP_TLS_CA_BUNDLE` | `[http].tls_ca_bundle` | None |
| Global CA bundle (file path or PEM text) | `INFRAHUB_TLS_CA_BUNDLE` | `[tls].ca_bundle` | None |
| Skip TLS verification (SDK, fallback) | `INFRAHUB_TLS_INSECURE` | - | `false` |
| Custom CA certificate (SDK, fallback) | `INFRAHUB_TLS_CA_FILE` | - | None |

`INFRAHUB_TIMEOUT` applies to each request. If Infrahub answers HTTP 429, the helper waits and sends the request again, up to 10 times. These waits are not part of the timeout. See `dev/COMPATIBILITY.md`.

Set `INFRAHUB_CONFIG` in the environment of the Infrahub worker to the absolute path of the file that the worker reads. Without it, the helper reads `infrahub.toml` from the folder that git starts it in. Infrahub also reads `INFRAHUB_CONFIG`: see `dev/COMPATIBILITY.md` before you set it.

TLS verification uses the first rule that applies:

1. If `http.tls_insecure` is true, the helper does not verify certificates.
2. `http.tls_ca_bundle`.
3. `tls.ca_bundle`.
4. The SDK variables `INFRAHUB_TLS_INSECURE` and `INFRAHUB_TLS_CA_FILE`. Infrahub does not use them. The helper keeps them for existing setups.
5. The system trust store. On Linux, `SSL_CERT_FILE` and `SSL_CERT_DIR` replace the default locations. If the store is empty, TLS requests fail.

These are the settings that Infrahub uses for its own HTTP clients. A CA bundle replaces the system trust store. A value that contains `-----BEGIN ` is PEM text, else it is a file path. Booleans accept `true`/`false`, `1`/`0`, `yes`/`no` and `on`/`off`, in any case.

The helper refuses a server certificate that has `CA:TRUE`, also when the CA bundle is the same file. Python accepts it. See `dev/COMPATIBILITY.md` for the error and an `openssl` command that makes a certificate that both accept.

`INFRAHUB_PROXY` applies to every request. Without it, the helper selects the proxy by the scheme of the Infrahub address, like httpx:

- For an `https://` address: `HTTPS_PROXY`, else `ALL_PROXY`.
- For an `http://` address: `HTTP_PROXY`, else `ALL_PROXY`.

The lowercase names also work and win over the uppercase names. `NO_PROXY` applies to these variables, but not to `INFRAHUB_PROXY`.

With an `http://` Infrahub address and a proxy, the helper sends `CONNECT` to the proxy. Some proxies refuse `CONNECT` to ports other than 443, for example Squid with its default configuration. See `dev/COMPATIBILITY.md`.

Authentication supports two methods:
- **Token auth**: set `INFRAHUB_API_TOKEN` — sent as `X-INFRAHUB-KEY` header
- **Password auth**: set `INFRAHUB_USERNAME` and `INFRAHUB_PASSWORD` — logs in via `/api/auth/login` to obtain a bearer token

Both binaries also accept `--config-file <path>` to override the config file path.

Environment variables take precedence over TOML values.

## Installation

The binaries are published to PyPI as a [maturin](https://www.maturin.rs/)-built
wheel (the same distribution model as `ruff` and `ty`). Installing the package
places both `infrahub-git-credential` and `infrahub-git-askpass` on your `PATH`,
so any Python project manager works:

```sh
uv add infrahub-git-credential-helper
# or
pip install infrahub-git-credential-helper
# or
poetry add infrahub-git-credential-helper
```

This is the recommended way to bundle the helpers into a Python application
(such as the Infrahub server): add it as a dependency and the binaries are
installed into the environment's `bin/` directory alongside any console
scripts. Wheels are provided for Linux and macOS on both `amd64` and `arm64`;
they are independent of the Python version. See `dev/PACKAGING.md` for how this
is built and published.

## Building

```sh
cargo build --release
```

Binaries are output to `target/release/infrahub-git-credential` and `target/release/infrahub-git-askpass`.

## Docker

The project includes a multi-stage Dockerfile that produces statically linked binaries (musl) in a scratch-based image. Supports both `amd64` and `arm64` architectures.

```sh
docker build -t registry.opsmill.io/opsmill/infrahub-git-credential-helper .
```

Use in a downstream Dockerfile:

```dockerfile
COPY --from=registry.opsmill.io/opsmill/infrahub-git-credential-helper:latest /usr/bin/infrahub-git-credential /usr/bin/infrahub-git-credential
COPY --from=registry.opsmill.io/opsmill/infrahub-git-credential-helper:latest /usr/bin/infrahub-git-askpass /usr/bin/infrahub-git-askpass
```

## License

This project is licensed under the Apache License, Version 2.0. See [LICENSE.txt](LICENSE.txt) for details.
