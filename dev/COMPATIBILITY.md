# Drop-in Replacement Constraints

This project replaces a Python credential helper that ships inside Infrahub. Behavioral fidelity with the Python original is a **hard requirement**.

## Do not "fix" these

The following quirks are intentional and must be preserved. They match the Python original exactly so that existing deployments keep working without reconfiguration.

### `credential.usehttppath` is required

The credential helper errors out if the git credential input does not include `path=`. Users must set `git config --global credential.usehttppath true`. This is by design — the Python helper has the same requirement.

### `split('=').nth(1)` for key=value parsing

When parsing git credential input, a line like `path=foo=bar` yields `path` → `foo` (value is truncated at the second `=`). This matches Python's `line.split("=")[1]`. Do **not** change it to `splitn(2, '=')` even though that would preserve the full value.

## Stdout vs stderr

- `infrahub-git-credential` writes errors to **stdout** and exits 1 (matches Python's `print()` + `typer.Exit(1)`).
- `infrahub-git-askpass` writes errors to **stderr** and exits 1 (matches Python's `typer.Exit("message")` which calls `sys.exit("message")`).

Do not unify these channels.

## Env var names

Env vars must match the Python SDK's names (`INFRAHUB_*` prefix, snake_case fields). The address comes only from `INFRAHUB_INTERNAL_ADDRESS` or `[main].internal_address`, as in the Python helper. The helper does not read the SDK's `INFRAHUB_ADDRESS`.

The helper removes the spaces around the address. The SDK accepts a space after the address, but refuses a space before it.

`INFRAHUB_PRIORITY` sets the `X-Priority` header of the query, as in the SDK. The value is `high`, `medium` or `low`, in any case, and the helper sends it in lowercase. The login does not send the header. Known difference: a blank value counts as unset. The SDK rejects a blank value, so the Python helper fails.

Empty values:

- A blank `INFRAHUB_INTERNAL_ADDRESS` counts as unset, so the helper uses `[main].internal_address`.
- A blank `INFRAHUB_API_TOKEN` counts as unset. Known difference: the SDK skips only an empty token. It keeps a token made only of spaces, and then the Python helper stops with an error.
- A blank `INFRAHUB_USERNAME` or an empty `INFRAHUB_PASSWORD` counts as unset. If both are unset and there is no token, the helper sends the query without a login. A password made only of spaces is a real value. Known difference: the SDK refuses empty values with `String should have at least 1 character`, so the Python helper stops. The SDK sends a login with a username made only of spaces.

If there is no token and only one of `INFRAHUB_USERNAME` and `INFRAHUB_PASSWORD` has a value, the helper stops before it sends a request, as the SDK does.

## TLS settings

The Python helper builds its TLS context from Infrahub's settings (`backend/infrahub/git_credential/client.py` and `backend/infrahub/tls/context_builder.py` in `opsmill/infrahub`). The helper uses the same order. The first rule that applies wins:

1. `http.tls_insecure` is true: no verification.
2. `http.tls_ca_bundle`.
3. `tls.ca_bundle`.
4. `INFRAHUB_TLS_INSECURE`, then `INFRAHUB_TLS_CA_FILE`.
5. The system trust store.

Rules that match Infrahub:

- A CA value is a file path or the PEM text itself. A value that contains `-----BEGIN ` is PEM text. PEM text on one line with a literal `\n` is accepted.
- A blank CA value counts as unset.
- A CA bundle replaces the system trust store. The helper loads every certificate in the bundle.
- Booleans accept the pydantic values: `1`, `0`, `true`, `false`, `t`, `f`, `yes`, `no`, `y`, `n`, `on`, `off`, in any case. Other values are an error.

Intentional differences:

- **Env wins over TOML.** In Infrahub, a key in `infrahub.toml` wins over its env var, because the file values go to the settings constructor. The helper reads env first for every setting, as it already does for the address.
  - Example: the [`docker-compose.yml`](https://github.com/opsmill/infrahub/blob/develop/docker-compose.yml) of Infrahub always sets `INFRAHUB_HTTP_TLS_INSECURE` (default `false`). In that deployment, `[http] tls_insecure = true` in `infrahub.toml` has no effect on the helper. Set the env var instead.
- **SDK variables are a fallback.** Infrahub ignores `INFRAHUB_TLS_INSECURE` and `INFRAHUB_TLS_CA_FILE` for its own clients. The helper keeps them as rule 4, because earlier releases documented them. Keep them until a major release.

Known difference: rustls refuses a server certificate that has `CA:TRUE`, also when the CA bundle is the same file. Python's `ssl.create_default_context(cafile=...)` accepts it. The helper fails with this error:

```
io: invalid peer certificate: Other(OtherError(CaUsedAsEndEntity))
```

With the default OpenSSL config, `openssl req -x509` adds the `v3_ca` extensions, which set `CA:TRUE`. To make a self-signed certificate that the helper and Python both accept, add `basicConstraints=critical,CA:FALSE`:

```sh
openssl req -x509 -newkey rsa:2048 -nodes -keyout key.pem -out cert.pem -days 365 -subj "/CN=localhost" -addext "subjectAltName=DNS:localhost" -addext "basicConstraints=critical,CA:FALSE"
```

## System trust store

Without a CA setting, the helper uses `ureq`'s `RootCerts::PlatformVerifier` (`rustls-platform-verifier`). Python's `ssl.create_default_context()` also uses the system store.

- **Linux.** `rustls-native-certs` finds the store at the usual OpenSSL locations. If `SSL_CERT_FILE` or `SSL_CERT_DIR` is set, the helper loads certificates only from those locations.
- **macOS.** The helper uses the Keychain. `SSL_CERT_FILE` has no effect.
- **Empty store.** TLS requests fail with `No CA certificates were loaded from the system`. Plain `http://` addresses still work. The helper does not fall back to the Mozilla roots in the binary:
  - The Python helper also fails with an empty store.
  - A silent fallback would trust CAs that the operator did not install.

The scratch Docker image has no trust store. It only carries the binaries for `COPY --from`. The image that receives the binaries must have a trust store (the `ca-certificates` package), or a CA setting, or `SSL_CERT_FILE`.

## Proxy selection

The Python helper uses httpx, which selects the proxy by the scheme of the target. The helper uses the same rule:

1. `INFRAHUB_PROXY`, for every request. `NO_PROXY` does not apply to it, as in httpx.
2. For an `https://` address: `HTTPS_PROXY`, else `ALL_PROXY`.
3. For an `http://` address: `HTTP_PROXY`, else `ALL_PROXY`.

Rules that match Python:

- The lowercase name wins over the uppercase name, as in `urllib.request.getproxies`. An empty lowercase value turns off the uppercase one.
- An empty value counts as unset.
- `NO_PROXY` (or `no_proxy`) applies to the proxies from rules 2 and 3. The helper trims the spaces around each entry.

The helper does not read `INFRAHUB_PROXY_MOUNTS_HTTP` and `INFRAHUB_PROXY_MOUNTS_HTTPS`. In the SDK, they set one proxy for each scheme when `INFRAHUB_PROXY` is unset, and if only one is set, the other scheme connects directly. The helper sends all its requests to the one Infrahub address, so use `INFRAHUB_PROXY` instead, and remove the two `INFRAHUB_PROXY_MOUNTS_*` variables. If both kinds are set, the SDK refuses its config with `'proxy' and 'proxy_mounts' are mutually exclusive`, also in the Infrahub worker.

Known difference: `ureq` matches `NO_PROXY` entries in its own way. `example.com` matches only `example.com`. In httpx, it also matches `sub.example.com`. To match the subdomains in both, use `.example.com`.

## Proxy with an `http://` address

For every target, `ureq` 3 sends `CONNECT host:port` to an HTTP proxy. It cannot send a forwarded request with the full URL (`POST http://host:port/graphql/main`), which is what httpx sends for an `http://` target. The request line comes from `ureq-proto` (`AmendedRequest::prelude`), which writes only the authority form (for `CONNECT`) or the origin form.

Some proxies refuse `CONNECT` to ports other than 443, for example Squid with its default `SSL_ports` rule. If the address is `http://` and the proxy refuses the request, do one of these:

- Let the proxy accept `CONNECT` to the Infrahub port.
- If Infrahub is reachable without the proxy, do not set `INFRAHUB_PROXY`, and add the Infrahub host to `NO_PROXY`.
- Use an `https://` address.

## Relative config path

Without `INFRAHUB_CONFIG` or `--config-file`, the helper reads `infrahub.toml` from the current folder, as the Python helper does. For a fetch or a push, git starts the helper inside the clone of the repository. For the first clone, git starts it in the folder of the worker (`Repo.clone_from` in `backend/infrahub/git/base.py`). When Infrahub lists the branches of a remote without a clone, git starts it in the temporary folder, for example `/tmp` (`list_remote_refs` in `backend/infrahub/git/remote_refs.py`).

So a person who can push an `infrahub.toml` to a synced branch, or write one in the temporary folder, can set `[main].internal_address`, `[http].tls_insecure`, `[http].tls_ca_bundle` and `[tls].ca_bundle` when their env vars are unset or blank. The first TLS rule that applies wins, so a file value of an earlier rule also wins over the env var of a later rule. For example, `[http].tls_insecure = true` in the file wins over `INFRAHUB_TLS_CA_BUNDLE` in the env.

- With `internal_address`, the helper sends the API token, or the username and the password, to the server of that person. That person does not have to intercept the traffic.
- With the TLS settings, an `https://` address and a way to intercept the traffic, that person can get the API token.

In the Python helper, the file wins over env, so the file can change these settings also when their env vars are set.

Set `INFRAHUB_CONFIG` in the environment of the Infrahub worker to the absolute path of the file that the worker reads. The git processes and the helper inherit it. Infrahub also reads this variable for its own settings (`ConfiguredSettings.initialize` in `backend/infrahub/config.py`), so do not set it to a different file. With a different file, the worker reads that file and not its own. If that file does not exist, Infrahub uses the env vars and its defaults, and shows no error. If the worker has no config file, the path can be a file that does not exist: the helper then uses the env vars and the defaults.

## Default branch

The helper sends the query to `/graphql/<INFRAHUB_DEFAULT_BRANCH>` (default `main`). It encodes the branch name like the SDK, which uses Python's `quote(branch, safe="")`. An empty value sends the query to `/graphql`, as the SDK does. The helper does not support `INFRAHUB_DEFAULT_BRANCH_FROM_GIT`.

## Timeout

`INFRAHUB_TIMEOUT` has the default of the SDK, 60 seconds. The SDK applies it to each phase of a request (read, write and the wait for a free connection), and connects with `INFRAHUB_CONNECT_TIMEOUT` (default 10 seconds, at most `INFRAHUB_TIMEOUT`). The helper applies `INFRAHUB_TIMEOUT` to the whole request, from the connect to the end of the response. It also stops the connect after `INFRAHUB_CONNECT_TIMEOUT`, with the default and the maximum of the SDK.

Both values are a whole number of seconds, 1 or more. As in the SDK, `3.0`, `1_000` and spaces around the number are valid. With a value such as `30s` or `2.5`, the helper stops before it sends a request, as the SDK does.

Known differences:

- A blank value counts as unset. The SDK refuses it.
- The helper refuses `0` and negative values. The SDK accepts them for `INFRAHUB_TIMEOUT`, but then its requests fail.
- With an `https://` address, the helper applies the connect limit to three steps together: TCP, the answer of an HTTP proxy to `CONNECT`, and the TLS handshake. With an `http://` address and a proxy, each step and each part of the proxy answer has the full limit. The limit also covers the DNS lookup of the proxy host. The SDK applies the full limit to TCP and again to TLS, and waits for the answer of the proxy up to `INFRAHUB_TIMEOUT`. If the host name has several addresses, the helper shares the limit between them, and the SDK applies the full limit to each address. So a slow proxy, a slow TLS handshake or an address that does not answer can work in the SDK and fail in the helper with `timeout: connect`. To fix this, set a longer `INFRAHUB_CONNECT_TIMEOUT`.

## Errors from the config file and from GraphQL

- **Config file.** Infrahub reads the file only when `Path.exists()` is true (`load` in `backend/infrahub/config.py`). In Python 3.14, `Path.exists()` is false for a path that cannot be checked, for example a path through a file, a symlink loop or a parent directory without access. The helper uses the same check (`Path::exists` in Rust), so these paths give the defaults. If the file exists but the read fails, for example a directory, no read permission on the file or text that is not UTF-8, the helper stops with `Failed to read config file <path>: <reason>`.
- **GraphQL errors.** Infrahub sends execution errors with HTTP 200. The SDK raises `GraphQLError` when the response has `errors`, also when it has `data`. The helper stops with `GraphQL error: <message>`, and joins several messages with ` | `.
- **HTTP 429.** When Infrahub is busy, it answers some requests with HTTP 429 and a `Retry-After` header (`api.backpressure_enabled`, on by default). The helper sends the login or the query again, up to 10 times, as the SDK does (`rate_limit_max_retries`). Before each retry, it waits for the `Retry-After` seconds, at most 60 (`rate_limit_backoff_max`). Before each wait, it prints the line of the SDK to stderr: `Rate limited (HTTP 429) on <url>, retry <n> in <seconds>s`. After the last retry, it stops with `http status: 429`, or with `Authentication failed: http status: 429` for the login.
  - Known difference: if `Retry-After` is missing or is not a whole number of seconds, the helper waits 1 second. The SDK also reads an HTTP date. If it has no value that it can read, it waits a random time from 0 to `0.5 * 2**n` seconds, at most 60, where `n` is the number of retries before this one. Infrahub always sends a number of seconds.
  - Known difference: the helper does not read the SDK settings `INFRAHUB_RATE_LIMIT_RETRY_ENABLED`, `INFRAHUB_RATE_LIMIT_MAX_RETRIES`, `INFRAHUB_RATE_LIMIT_BACKOFF_BASE` and `INFRAHUB_RATE_LIMIT_BACKOFF_MAX`.
  - Known difference: if the address holds `user:password@`, the helper removes it from the line on stderr. The SDK prints it.
- **Other HTTP status of 400 or higher.** The helper does not read the body of the response, and shows `http status: <code>`. For 401 and 403, the SDK raises `AuthenticationError` with the server messages.
  - Known difference: the helper does not read `INFRAHUB_RETRY_ON_FAILURE`, which is off by default in the SDK. If it is on, the SDK sends the request again after a connection error, a timeout or HTTP 500, 502, 503 or 504, for 300 seconds by default (`max_retry_duration`). The helper stops at the first of these errors.

The Python helper does not catch these exceptions, so it prints a traceback to stderr. The helper prints one line instead, on the same channel as its other errors: stdout for `infrahub-git-credential` and stderr for `infrahub-git-askpass` (see "Stdout vs stderr"). The exit code is 1 in both cases.
