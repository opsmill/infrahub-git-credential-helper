use std::env;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::Duration;

use graphql_client::GraphQLQuery;
use regex::Regex;
use serde::Deserialize;

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "schema/schema.graphql",
    query_path = "src/graphql/get_repo_credential.graphql",
    response_derives = "Debug"
)]
struct GetRepoCredential;

use get_repo_credential::GetRepoCredentialCoreGenericRepositoryEdgesNodeCredentialNodeOn as CredentialOn;

#[derive(Deserialize, Default)]
#[serde(default)]
struct TomlConfig {
    main: MainSection,
    http: HttpSection,
    tls: TlsSection,
}

#[derive(Deserialize, Default)]
struct MainSection {
    internal_address: Option<String>,
}

#[derive(Deserialize, Default)]
struct HttpSection {
    tls_insecure: Option<toml::Value>,
    tls_ca_bundle: Option<String>,
}

#[derive(Deserialize, Default)]
struct TlsSection {
    ca_bundle: Option<String>,
}

/// How the helper checks the TLS certificate of Infrahub.
#[derive(Debug, PartialEq)]
enum Tls {
    Insecure,
    /// A file path or the PEM text itself, like Infrahub's CA settings.
    CaBundle(String),
    System,
}

pub struct InfrahubConfig {
    address: String,
    api_token: Option<String>,
    username: Option<String>,
    password: Option<String>,
    timeout: u64,
    default_branch: String,
    /// The `X-Priority` header of the query: `high`, `medium` or `low`.
    priority: Option<String>,
    tls: Tls,
    proxy: Option<String>,
    /// The NO_PROXY list. It applies only to a proxy from the proxy variables, as in httpx.
    no_proxy: Option<String>,
}

impl InfrahubConfig {
    /// Load the configuration from env vars and the TOML file at `config_path`. Env vars win.
    ///
    /// Address: INFRAHUB_INTERNAL_ADDRESS env > `[main].internal_address` from TOML.
    /// Auth: INFRAHUB_API_TOKEN (token auth) or INFRAHUB_USERNAME + INFRAHUB_PASSWORD (password auth).
    /// TLS: `http.tls_insecure` > `http.tls_ca_bundle` > `tls.ca_bundle` > SDK variables > system store.
    /// Proxy: INFRAHUB_PROXY > the variable for the scheme of the address > ALL_PROXY, as in httpx.
    pub fn load(config_path: &str) -> Result<Self, String> {
        // Read the file even when the address comes from env: it can hold the TLS settings.
        // Infrahub reads the file only when `Path.exists()` is true.
        let file: TomlConfig = if Path::new(config_path).exists() {
            let content = fs::read_to_string(config_path)
                .map_err(|e| format!("Failed to read config file {config_path}: {e}"))?;
            toml::from_str(&content)
                .map_err(|e| format!("Failed to parse config file {config_path}: {e}"))?
        } else {
            TomlConfig::default()
        };

        let address = setting("INFRAHUB_INTERNAL_ADDRESS", file.main.internal_address)
            .ok_or(
                "No Infrahub server address configured. Set INFRAHUB_INTERNAL_ADDRESS or configure [main].internal_address in config file.",
            )?;
        let address = address.trim();
        // Without a scheme, the error of ureq can show the full address, which can hold a password.
        if !Regex::new("(?i)^https?://").unwrap().is_match(address) {
            return Err("The Infrahub address must start with http:// or https://".to_string());
        }

        let http_insecure = bool_setting(
            setting(
                "INFRAHUB_HTTP_TLS_INSECURE",
                file.http.tls_insecure.map(|v| match v {
                    toml::Value::String(s) => s,
                    other => other.to_string(),
                }),
            ),
            "INFRAHUB_HTTP_TLS_INSECURE or [http].tls_insecure",
        )?;
        let ca_bundle = setting("INFRAHUB_HTTP_TLS_CA_BUNDLE", file.http.tls_ca_bundle)
            .or_else(|| setting("INFRAHUB_TLS_CA_BUNDLE", file.tls.ca_bundle));

        // The first rule that applies wins. The SDK variables come last: Infrahub ignores them,
        // but the README documents them.
        let tls = if http_insecure == Some(true) {
            Tls::Insecure
        } else if let Some(bundle) = ca_bundle {
            Tls::CaBundle(bundle)
        } else if bool_setting(
            setting("INFRAHUB_TLS_INSECURE", None),
            "INFRAHUB_TLS_INSECURE",
        )? == Some(true)
        {
            Tls::Insecure
        } else if let Some(ca_file) = setting("INFRAHUB_TLS_CA_FILE", None) {
            Tls::CaBundle(ca_file)
        } else {
            Tls::System
        };

        let (proxy, no_proxy) = match setting("INFRAHUB_PROXY", None) {
            Some(url) => (Some(url), None),
            None => {
                let scheme_var = if address.to_ascii_lowercase().starts_with("https://") {
                    "https_proxy"
                } else {
                    "http_proxy"
                };
                let url = proxy_env(scheme_var).or_else(|| proxy_env("all_proxy"));
                (url, proxy_env("no_proxy"))
            }
        };

        let api_token = setting("INFRAHUB_API_TOKEN", None);
        let username = setting("INFRAHUB_USERNAME", None);
        // Do not use `setting` here: a password can be made of spaces.
        let password = env::var("INFRAHUB_PASSWORD").ok().filter(|v| !v.is_empty());
        if api_token.is_none() && username.is_some() != password.is_some() {
            return Err(
                "INFRAHUB_USERNAME and INFRAHUB_PASSWORD must both have a value".to_string(),
            );
        }

        // The SDK accepts these values in any case, and sends them in lowercase.
        let priority = setting("INFRAHUB_PRIORITY", None)
            .map(|v| match v.to_lowercase().as_str() {
                p @ ("high" | "medium" | "low") => Ok(p.to_string()),
                _ => Err(format!(
                    "Invalid value '{v}' for INFRAHUB_PRIORITY: expected high, medium or low."
                )),
            })
            .transpose()?;

        Ok(Self {
            address: address.to_string(),
            api_token,
            username,
            password,
            timeout: env::var("INFRAHUB_TIMEOUT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(60),
            default_branch: env::var("INFRAHUB_DEFAULT_BRANCH")
                .unwrap_or_else(|_| "main".to_string()),
            priority,
            tls,
            proxy,
            no_proxy,
        })
    }
}

/// Return the env value, else the file value. A blank value counts as unset, as in Infrahub.
fn setting(env_name: &str, file_value: Option<String>) -> Option<String> {
    [env::var(env_name).ok(), file_value]
        .into_iter()
        .flatten()
        .find(|v| !v.trim().is_empty())
}

/// Parse a boolean with the values pydantic accepts, so a value works the same in Infrahub.
fn parse_bool(value: &str) -> Option<bool> {
    match value.to_lowercase().as_str() {
        "1" | "on" | "t" | "true" | "y" | "yes" => Some(true),
        "0" | "off" | "f" | "false" | "n" | "no" => Some(false),
        _ => None,
    }
}

/// Parse an optional boolean setting. `name` identifies the setting in the error.
fn bool_setting(value: Option<String>, name: &str) -> Result<Option<bool>, String> {
    value
        .map(|v| {
            parse_bool(&v).ok_or(format!(
                "Invalid value '{v}' for {name}: expected a boolean."
            ))
        })
        .transpose()
}

/// Read a proxy variable like Python's `getproxies`: the lowercase name wins, and an empty
/// value counts as unset.
fn proxy_env(lowercase_name: &str) -> Option<String> {
    env::var(lowercase_name)
        .or_else(|_| env::var(lowercase_name.to_uppercase()))
        .ok()
        .filter(|v| !v.is_empty())
}

/// Load the certificates of a CA setting, which holds a file path or the PEM text itself.
fn load_ca_bundle(value: &str) -> Result<ureq::tls::RootCerts, String> {
    let pem = if value.contains("-----BEGIN ") {
        let text = value.trim();
        if text.contains('\n') {
            text.as_bytes().to_vec()
        } else {
            // Env files cannot always hold line breaks, so Infrahub also reads a literal "\n".
            text.replace("\\n", "\n").into_bytes()
        }
    } else {
        fs::read(value).map_err(|e| format!("Failed to read CA file: {e}"))?
    };

    let mut certs = Vec::new();
    for item in ureq::tls::parse_pem(&pem) {
        let item = item.map_err(|e| format!("Failed to parse CA certificate: {e}"))?;
        if let ureq::tls::PemItem::Certificate(cert) = item {
            certs.push(cert);
        }
    }
    if certs.is_empty() {
        return Err("Failed to parse CA certificate: no certificate found".to_string());
    }
    Ok(ureq::tls::RootCerts::new_with_certs(&certs))
}

/// Build the GraphQL URL. The SDK encodes the branch like Python's `quote(branch, safe="")`.
fn graphql_url(address: &str, branch: &str) -> String {
    let mut url = format!("{}/graphql", address.trim_end_matches('/'));
    if !branch.is_empty() {
        url.push('/');
        for byte in branch.bytes() {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                url.push(byte as char);
            } else {
                url.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    url
}

fn build_agent(config: &InfrahubConfig) -> Result<ureq::Agent, String> {
    let tls = ureq::tls::TlsConfig::builder();
    let tls = match &config.tls {
        Tls::Insecure => tls.disable_verification(true),
        // Trust only the bundle, as Infrahub does.
        Tls::CaBundle(bundle) => tls.root_certs(load_ca_bundle(bundle)?),
        Tls::System => tls.root_certs(ureq::tls::RootCerts::PlatformVerifier),
    };

    // Always set the proxy: the default config takes the first proxy variable for every scheme.
    Ok(ureq::config::Config::builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(config.timeout)))
        .tls_config(tls.build())
        .proxy(build_proxy(config)?)
        .build()
        .new_agent())
}

fn build_proxy(config: &InfrahubConfig) -> Result<Option<ureq::Proxy>, String> {
    let Some(url) = &config.proxy else {
        return Ok(None);
    };
    let invalid = |e: ureq::Error| format!("Invalid proxy URL: {e}");
    let proxy = ureq::Proxy::new(url).map_err(invalid)?;
    let Some(no_proxy) = &config.no_proxy else {
        return Ok(Some(proxy));
    };

    // Only the proxy builder takes a NO_PROXY list, so copy the parsed proxy into one.
    let mut builder = ureq::Proxy::builder(proxy.protocol())
        .host(proxy.host())
        .port(proxy.port());
    if let Some(username) = proxy.username() {
        builder = builder.username(username);
    }
    if let Some(password) = proxy.password() {
        builder = builder.password(password);
    }
    for entry in no_proxy.split(',') {
        builder = builder.no_proxy(entry.trim());
    }
    builder.build().map(Some).map_err(invalid)
}

/// The wait before a retry: `Retry-After` in whole seconds, at most 60, else 1 second.
fn retry_wait(retry_after: Option<&str>) -> Duration {
    let seconds = retry_after.and_then(|v| v.parse::<u64>().ok()).unwrap_or(1);
    Duration::from_secs(seconds.min(60))
}

/// Send the request from `send`, and send it again after an HTTP 429, as the SDK does.
/// Return `http status: <code>` for any other 4xx or 5xx status: the agent does not check it.
fn send_with_retry(
    url: &str,
    send: impl Fn() -> Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<ureq::http::Response<ureq::Body>, String> {
    // The address can hold `user:password@`, which must not go in the retry line.
    let url = Regex::new("://[^/]*@").unwrap().replace(url, "://");
    let mut retries = 0;
    loop {
        let resp = send().map_err(|e| e.to_string())?;
        let status = resp.status();
        if status == ureq::http::StatusCode::TOO_MANY_REQUESTS && retries < 10 {
            retries += 1;
            let retry_after = resp.headers().get(ureq::http::header::RETRY_AFTER);
            let wait = retry_wait(retry_after.and_then(|v| v.to_str().ok()));
            // The SDK logs the same line to stderr. Git reads only stdout.
            // `eprintln!` panics when nobody reads stderr.
            let _ = writeln!(
                std::io::stderr(),
                "Rate limited (HTTP 429) on {url}, retry {retries} in {:.2}s",
                wait.as_secs_f64()
            );
            std::thread::sleep(wait);
        } else if status.is_client_error() || status.is_server_error() {
            return Err(format!("http status: {}", status.as_u16()));
        } else {
            return Ok(resp);
        }
    }
}

/// Authenticate with Infrahub and return the auth header (name, value).
fn resolve_auth_header(
    agent: &ureq::Agent,
    config: &InfrahubConfig,
) -> Result<Option<(&'static str, String)>, String> {
    if let Some(token) = &config.api_token {
        return Ok(Some(("X-INFRAHUB-KEY", token.clone())));
    }

    if let (Some(username), Some(password)) = (&config.username, &config.password) {
        let url = format!("{}/api/auth/login", config.address.trim_end_matches('/'));
        let body = serde_json::json!({ "username": username, "password": password });
        let mut resp = send_with_retry(&url, || {
            agent
                .post(&url)
                .header("Content-Type", "application/json")
                .send_json(&body)
        })
        .map_err(|e| format!("Authentication failed: {e}"))?;
        let data: serde_json::Value = resp
            .body_mut()
            .read_json()
            .map_err(|e| format!("Failed to parse auth response: {e}"))?;
        let access_token = data["access_token"]
            .as_str()
            .ok_or("Authentication response missing access_token")?;
        return Ok(Some(("Authorization", format!("Bearer {access_token}"))));
    }

    Ok(None)
}

/// Fetch credentials for a git repository from the Infrahub GraphQL API.
pub fn fetch_credential(
    config: &InfrahubConfig,
    location: &str,
) -> Result<(String, String), String> {
    let agent = build_agent(config)?;
    let auth_header = resolve_auth_header(&agent, config)?;
    let url = graphql_url(&config.address, &config.default_branch);

    let variables = get_repo_credential::Variables {
        location: location.to_string(),
    };
    let request_body = GetRepoCredential::build_query(variables);

    let mut resp = send_with_retry(&url, || {
        let mut req = agent
            .post(&url)
            .header("Content-Type", "application/json")
            .header("X-Infrahub-Tracker", "infrahub-git-credential-helper");
        if let Some((name, value)) = &auth_header {
            req = req.header(*name, value);
        }
        // Only the query: the SDK sends the login with its own headers.
        if let Some(priority) = &config.priority {
            req = req.header("X-Priority", priority);
        }
        req.send_json(&request_body)
    })?;
    let response_body: graphql_client::Response<get_repo_credential::ResponseData> =
        resp.body_mut().read_json().map_err(|e| e.to_string())?;

    extract_credential(response_body)
}

fn extract_credential(
    response: graphql_client::Response<get_repo_credential::ResponseData>,
) -> Result<(String, String), String> {
    // Like the SDK, fail on GraphQL errors even when the response also has data.
    if let Some(errors) = response.errors {
        let messages: Vec<String> = errors.into_iter().map(|e| e.message).collect();
        return Err(format!("GraphQL error: {}", messages.join(" | ")));
    }
    let data = response.data.ok_or("No data in API response")?;

    let repository = data
        .core_generic_repository
        .edges
        .into_iter()
        .next()
        .and_then(|edge| edge.node)
        .ok_or("Repository not found in the database.")?;
    let credential = repository
        .credential
        .node
        .ok_or("Repository doesn't have credentials defined.")?;
    let CredentialOn::CorePasswordCredential(credential) = credential.on;

    let username = credential
        .username
        .and_then(|u| u.value)
        .ok_or("Failed to extract username from credentials.")?;
    let password = credential
        .password
        .and_then(|p| p.value)
        .ok_or("Failed to extract password from credentials.")?;
    Ok((username, password))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const CA1: &str = include_str!("../testdata/ca1.pem");
    const CA2: &str = include_str!("../testdata/ca2.pem");
    const NO_FILE: &str = "/nonexistent/infrahub.toml";
    const TOML_ADDRESS: &str = "[main]\ninternal_address = \"http://toml:9000\"\n";

    /// The env variables that `InfrahubConfig::load` reads.
    /// If `load` reads a new variable, add it to this list.
    const ENV_VARS: &[&str] = &[
        "INFRAHUB_INTERNAL_ADDRESS",
        "INFRAHUB_API_TOKEN",
        "INFRAHUB_USERNAME",
        "INFRAHUB_PASSWORD",
        "INFRAHUB_PROXY",
        "INFRAHUB_TIMEOUT",
        "INFRAHUB_DEFAULT_BRANCH",
        "INFRAHUB_PRIORITY",
        "INFRAHUB_HTTP_TLS_INSECURE",
        "INFRAHUB_HTTP_TLS_CA_BUNDLE",
        "INFRAHUB_TLS_CA_BUNDLE",
        "INFRAHUB_TLS_INSECURE",
        "INFRAHUB_TLS_CA_FILE",
        "HTTP_PROXY",
        "http_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
        "NO_PROXY",
        "no_proxy",
    ];

    /// Clear every variable in `ENV_VARS`, then set `vars`.
    fn set_env(vars: &[(&str, &str)]) {
        // SAFETY: the tests run with `--test-threads=1`, so no other thread reads the env.
        unsafe {
            for name in ENV_VARS {
                env::remove_var(name);
            }
            for (name, value) in vars {
                env::set_var(name, value);
            }
        }
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("infrahub-test-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Load the config with only `vars` set, from a TOML file that holds `toml`.
    fn load_config(vars: &[(&str, &str)], toml: &str) -> Result<InfrahubConfig, String> {
        set_env(vars);
        let dir = temp_dir("config");
        let path = dir.join("infrahub.toml");
        fs::write(&path, toml).unwrap();
        let result = InfrahubConfig::load(path.to_str().unwrap());
        fs::remove_dir_all(&dir).ok();
        result
    }

    fn test_config() -> InfrahubConfig {
        InfrahubConfig {
            address: "http://test:8000".to_string(),
            api_token: None,
            username: None,
            password: None,
            timeout: 60,
            default_branch: "main".to_string(),
            priority: None,
            tls: Tls::System,
            proxy: None,
            no_proxy: None,
        }
    }

    #[test]
    fn config_address_from_env_then_toml() {
        for address in ["HTTP://env:8000", " HTTP://env:8000\n"] {
            let vars = [("INFRAHUB_INTERNAL_ADDRESS", address)];
            let config = load_config(&vars, TOML_ADDRESS).unwrap();
            assert_eq!(config.address, "HTTP://env:8000");
        }
        for vars in [&[][..], &[("INFRAHUB_INTERNAL_ADDRESS", "  ")]] {
            let config = load_config(vars, TOML_ADDRESS).unwrap();
            assert_eq!(config.address, "http://toml:9000");
        }
        for address in ["infrahub:8000", "//bob:s3cret@infrahub", "xhttp://infrahub"] {
            let err = load_config(&[("INFRAHUB_INTERNAL_ADDRESS", address)], "").err();
            let expected = "The Infrahub address must start with http:// or https://";
            assert_eq!(err.as_deref(), Some(expected), "{address}");
        }

        set_env(&[]);
        for result in [InfrahubConfig::load(NO_FILE), load_config(&[], "[main]\n")] {
            let err = result.err().unwrap();
            assert!(
                err.starts_with("No Infrahub server address configured."),
                "{err}"
            );
        }
    }

    #[test]
    fn config_values_from_env() {
        let vars = [
            ("INFRAHUB_API_TOKEN", "secret123"),
            ("INFRAHUB_USERNAME", "admin"),
            ("INFRAHUB_PASSWORD", "infrahub"),
            ("INFRAHUB_TIMEOUT", "5"),
        ];
        let config = load_config(&vars, TOML_ADDRESS).unwrap();
        assert_eq!(config.api_token.as_deref(), Some("secret123"));
        assert_eq!(config.username.as_deref(), Some("admin"));
        assert_eq!(config.password.as_deref(), Some("infrahub"));
        assert_eq!(config.timeout, 5);
        let agent = build_agent(&config).unwrap();
        assert_eq!(
            agent.config().timeouts().global,
            Some(Duration::from_secs(5))
        );

        // A missing or invalid timeout gives the default.
        for vars in [&[][..], &[("INFRAHUB_TIMEOUT", "soon")]] {
            assert_eq!(load_config(vars, TOML_ADDRESS).unwrap().timeout, 60);
        }

        // A blank value counts as unset, but a password can be made of spaces.
        let vars = [
            ("INFRAHUB_API_TOKEN", ""),
            ("INFRAHUB_USERNAME", ""),
            ("INFRAHUB_PASSWORD", ""),
        ];
        let config = load_config(&vars, TOML_ADDRESS).unwrap();
        assert_eq!(config.api_token, None);
        assert_eq!(config.username, None);
        assert_eq!(config.password, None);
        let username = ("INFRAHUB_USERNAME", "admin");
        let vars = [
            ("INFRAHUB_API_TOKEN", "  "),
            username,
            ("INFRAHUB_PASSWORD", "  "),
        ];
        let config = load_config(&vars, TOML_ADDRESS).unwrap();
        assert_eq!(config.api_token, None);
        assert_eq!(config.password.as_deref(), Some("  "));

        // Half of a login is an error, unless there is a token.
        for vars in [
            &[username][..],
            &[username, ("INFRAHUB_PASSWORD", "")],
            &[("INFRAHUB_PASSWORD", "infrahub")],
            &[
                ("INFRAHUB_USERNAME", "  "),
                ("INFRAHUB_PASSWORD", "infrahub"),
            ],
        ] {
            let err = load_config(vars, TOML_ADDRESS).err();
            let expected = "INFRAHUB_USERNAME and INFRAHUB_PASSWORD must both have a value";
            assert_eq!(err.as_deref(), Some(expected), "{vars:?}");
        }
        let vars = [("INFRAHUB_API_TOKEN", "secret123"), username];
        assert!(load_config(&vars, TOML_ADDRESS).is_ok());
    }

    #[test]
    fn config_file_errors() {
        let dir = temp_dir("unreadable");
        let not_utf8 = dir.join("not-utf8.toml");
        fs::write(&not_utf8, b"\xff\xfe").unwrap();
        // These paths exist, so Infrahub also fails to read them.
        set_env(&[]);
        for path in [&dir, &not_utf8] {
            let path = path.to_str().unwrap();
            let err = InfrahubConfig::load(path).err().unwrap();
            assert!(
                err.starts_with(&format!("Failed to read config file {path}: ")),
                "{err}"
            );
        }

        // `Path.exists()` is false for a path through a file, so Infrahub uses the defaults.
        set_env(&[("INFRAHUB_INTERNAL_ADDRESS", "http://env:8000")]);
        let through_file = not_utf8.join("infrahub.toml");
        let config = InfrahubConfig::load(through_file.to_str().unwrap()).unwrap();
        assert_eq!(config.address, "http://env:8000");
        fs::remove_dir_all(&dir).ok();

        let err = load_config(&[], "[main").err().unwrap();
        assert!(err.starts_with("Failed to parse config file "), "{err}");
    }

    fn bundle(value: &str) -> Tls {
        Tls::CaBundle(value.to_string())
    }

    /// Check the TLS rule of the config with only `vars` set and `toml` in the file.
    fn assert_tls(vars: &[(&str, &str)], toml: &str, expected: Tls) {
        let config = load_config(vars, &format!("{TOML_ADDRESS}{toml}")).unwrap();
        assert_eq!(config.tls, expected, "{vars:?} {toml:?}");
    }

    #[test]
    fn config_priority_like_the_sdk() {
        for (value, expected) in [
            ("High", Some("high")),
            ("LOW", Some("low")),
            ("", None),
            ("  ", None),
        ] {
            let config = load_config(&[("INFRAHUB_PRIORITY", value)], TOML_ADDRESS).unwrap();
            assert_eq!(config.priority.as_deref(), expected, "{value:?}");
        }
        for value in ["urgent", " high"] {
            let err = load_config(&[("INFRAHUB_PRIORITY", value)], TOML_ADDRESS).err();
            let expected = format!(
                "Invalid value '{value}' for INFRAHUB_PRIORITY: expected high, medium or low."
            );
            assert_eq!(err, Some(expected));
        }
    }

    #[test]
    fn tls_first_rule_wins() {
        let http_bundle = ("INFRAHUB_HTTP_TLS_CA_BUNDLE", "/ca/http.pem");
        let global_bundle = ("INFRAHUB_TLS_CA_BUNDLE", "/ca/global.pem");
        let sdk_insecure = ("INFRAHUB_TLS_INSECURE", "true");
        let sdk_ca_file = ("INFRAHUB_TLS_CA_FILE", "/ca/sdk.pem");

        // 1. http.tls_insecure, from env or TOML.
        let vars = [("INFRAHUB_HTTP_TLS_INSECURE", "true"), http_bundle];
        assert_tls(&vars, "", Tls::Insecure);
        assert_tls(&[], "[http]\ntls_insecure = true\n", Tls::Insecure);
        // 2. http.tls_ca_bundle, then 3. tls.ca_bundle, also from TOML when the address is in env.
        assert_tls(&[http_bundle, global_bundle], "", bundle("/ca/http.pem"));
        let vars = [("INFRAHUB_INTERNAL_ADDRESS", "http://env:8000")];
        let toml = "[tls]\nca_bundle = \"/ca/global.pem\"\n";
        assert_tls(&vars, toml, bundle("/ca/global.pem"));
        // 4. The SDK variables, only when no Infrahub setting applies.
        let vars = [sdk_insecure, sdk_ca_file, global_bundle];
        assert_tls(&vars, "", bundle("/ca/global.pem"));
        assert_tls(&[sdk_insecure, sdk_ca_file], "", Tls::Insecure);
        assert_tls(&[sdk_ca_file], "", bundle("/ca/sdk.pem"));
        // 5. The system store.
        assert_tls(&[], "", Tls::System);
    }

    #[test]
    fn tls_env_wins_over_toml() {
        let vars = [
            ("INFRAHUB_HTTP_TLS_INSECURE", "false"),
            ("INFRAHUB_HTTP_TLS_CA_BUNDLE", "/ca/env.pem"),
        ];
        let toml = "[http]\ntls_insecure = true\ntls_ca_bundle = \"/ca/toml.pem\"\n";
        assert_tls(&vars, toml, bundle("/ca/env.pem"));
    }

    const INSECURE_VARS: [&str; 2] = ["INFRAHUB_HTTP_TLS_INSECURE", "INFRAHUB_TLS_INSECURE"];

    #[test]
    fn tls_insecure_accepts_pydantic_booleans() {
        for name in INSECURE_VARS {
            for (value, expected) in [
                ("true", true),
                ("TRUE", true),
                ("1", true),
                ("yes", true),
                ("On", true),
                ("t", true),
                ("Y", true),
                ("false", false),
                ("0", false),
                ("no", false),
                ("OFF", false),
                ("f", false),
                ("n", false),
            ] {
                let tls = if expected { Tls::Insecure } else { Tls::System };
                assert_tls(&[(name, value)], "", tls);
            }
        }
        // In TOML, the value can also be a string or an integer.
        assert_tls(&[], "[http]\ntls_insecure = \"yes\"\n", Tls::Insecure);
        assert_tls(&[], "[http]\ntls_insecure = 1\n", Tls::Insecure);
    }

    #[test]
    fn tls_insecure_rejects_invalid_boolean() {
        for name in INSECURE_VARS {
            let err = load_config(&[(name, "maybe")], TOML_ADDRESS).err().unwrap();
            assert!(err.contains(&format!("for {name}")), "{err}");
        }
    }

    #[test]
    fn tls_blank_values_count_as_unset() {
        for blank in ["", "  "] {
            let toml = "[tls]\nca_bundle = \"/ca/toml.pem\"\n";
            assert_tls(
                &[("INFRAHUB_TLS_CA_BUNDLE", blank)],
                toml,
                bundle("/ca/toml.pem"),
            );

            let vars = [
                ("INFRAHUB_TLS_CA_BUNDLE", blank),
                ("INFRAHUB_TLS_CA_FILE", blank),
                ("INFRAHUB_TLS_INSECURE", blank),
            ];
            assert_tls(&vars, "", Tls::System);
        }
    }

    #[test]
    fn tls_system_store_by_default() {
        let agent = build_agent(&test_config()).unwrap();
        let tls = agent.config().tls_config();
        assert!(matches!(
            tls.root_certs(),
            ureq::tls::RootCerts::PlatformVerifier
        ));
        assert!(!tls.disable_verification());
    }

    #[test]
    fn tls_insecure_disables_verification() {
        let agent = build_agent(&InfrahubConfig {
            tls: Tls::Insecure,
            ..test_config()
        })
        .unwrap();
        assert!(agent.config().tls_config().disable_verification());
    }

    /// Return the number of certificates that the agent trusts with `tls`.
    fn root_cert_count(tls: Tls) -> Result<usize, String> {
        let agent = build_agent(&InfrahubConfig {
            tls,
            ..test_config()
        })?;
        let tls = agent.config().tls_config();
        assert!(!tls.disable_verification());
        match tls.root_certs() {
            ureq::tls::RootCerts::Specific(certs) => Ok(certs.len()),
            other => panic!("expected specific root certs, got {other:?}"),
        }
    }

    #[test]
    fn tls_ca_bundle_accepts_pem_text_and_files() {
        let dir = temp_dir("bundle");
        let path = dir.join("bundle.pem");
        fs::write(&path, format!("{CA1}{CA2}")).unwrap();

        assert_eq!(root_cert_count(bundle(CA1)), Ok(1));
        let one_line = CA1.trim().replace('\n', "\\n");
        assert_eq!(root_cert_count(bundle(&one_line)), Ok(1));
        // The helper loads every certificate in the bundle.
        assert_eq!(root_cert_count(bundle(path.to_str().unwrap())), Ok(2));
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn tls_ca_bundle_errors() {
        let dir = temp_dir("no-cert");
        let path = dir.join("empty.pem");
        fs::write(&path, "not a certificate\n").unwrap();
        for (value, error) in [
            ("/nonexistent/ca.pem", "Failed to read CA file: "),
            (path.to_str().unwrap(), "Failed to parse CA certificate: "),
        ] {
            let err = root_cert_count(bundle(value)).unwrap_err();
            assert!(err.starts_with(error), "{err}");
        }
        fs::remove_dir_all(&dir).ok();
    }

    const HTTP_ADDRESS: &str = "http://infrahub:8000";
    const HTTPS_ADDRESS: &str = "https://infrahub:8443";

    /// Return the proxy of the agent for `address`, with only `vars` set.
    fn agent_proxy(address: &str, vars: &[(&str, &str)]) -> Option<ureq::Proxy> {
        let mut all = vec![("INFRAHUB_INTERNAL_ADDRESS", address)];
        all.extend_from_slice(vars);
        set_env(&all);
        let config = InfrahubConfig::load(NO_FILE).unwrap();
        build_agent(&config).unwrap().config().proxy().cloned()
    }

    /// Check the proxy port of the agent for the `http://` and the `https://` address.
    fn assert_proxy_ports(vars: &[(&str, &str)], http: Option<u16>, https: Option<u16>) {
        let port = |address| agent_proxy(address, vars).map(|p| p.port());
        let ports = (port(HTTP_ADDRESS), port(HTTPS_ADDRESS));
        assert_eq!(ports, (http, https), "{vars:?}");
    }

    #[test]
    fn proxy_selection_follows_httpx() {
        assert_proxy_ports(&[("HTTPS_PROXY", "proxy:3001")], None, Some(3001));
        assert_proxy_ports(&[("HTTP_PROXY", "proxy:3002")], Some(3002), None);
        assert_proxy_ports(&[("ALL_PROXY", "proxy:3003")], Some(3003), Some(3003));

        let vars = [("ALL_PROXY", "proxy:3003"), ("HTTPS_PROXY", "proxy:3001")];
        assert_proxy_ports(&vars, Some(3003), Some(3001));

        let vars = [
            ("INFRAHUB_PROXY", "http://proxy:3004"),
            ("HTTP_PROXY", "proxy:3002"),
            ("HTTPS_PROXY", "proxy:3001"),
        ];
        assert_proxy_ports(&vars, Some(3004), Some(3004));

        let vars = [("INFRAHUB_PROXY", ""), ("HTTP_PROXY", "proxy:3002")];
        assert_proxy_ports(&vars, Some(3002), None);

        let vars = [("HTTPS_PROXY", "proxy:3001"), ("https_proxy", "proxy:3005")];
        assert_proxy_ports(&vars, None, Some(3005));

        // An empty lowercase value turns off the uppercase one, as in `getproxies`.
        let vars = [("HTTPS_PROXY", "proxy:3001"), ("https_proxy", "")];
        assert_proxy_ports(&vars, None, None);
    }

    #[test]
    fn proxy_no_proxy_applies_only_to_env_proxies() {
        let address: ureq::http::Uri = HTTP_ADDRESS.parse().unwrap();
        let vars = [
            ("HTTP_PROXY", "http://user:p%40ss@proxy:3002"),
            ("no_proxy", "localhost, infrahub"),
        ];
        let proxy = agent_proxy(HTTP_ADDRESS, &vars).unwrap();
        assert_eq!(proxy.port(), 3002);
        assert_eq!(proxy.username(), Some("user"));
        assert_eq!(proxy.password(), Some("p@ss"));
        assert!(proxy.is_no_proxy(&address));
        assert!(!proxy.is_no_proxy(&"http://other:8000".parse().unwrap()));

        // httpx does not apply NO_PROXY to an explicit proxy.
        let vars = [
            ("INFRAHUB_PROXY", "http://proxy:3004"),
            ("NO_PROXY", "infrahub"),
        ];
        let proxy = agent_proxy(HTTP_ADDRESS, &vars).unwrap();
        assert!(!proxy.is_no_proxy(&address));
    }

    fn password_credential(username: Value, password: Value) -> Value {
        json!({
            "__typename": "CorePasswordCredential",
            "id": "cred-1",
            "username": username,
            "password": password,
        })
    }

    /// A GraphQL response with one repository and its credential node.
    fn repo_response(credential: Value) -> Value {
        json!({"data": {"CoreGenericRepository": {"edges": [{"node": {
            "__typename": "CoreRepository",
            "id": "repo-1",
            "credential": {"node": credential},
        }}]}}})
    }

    fn success_response() -> Value {
        repo_response(password_credential(
            json!({"value": "myuser"}),
            json!({"value": "mypass"}),
        ))
    }

    #[test]
    fn extract_credential_cases() {
        let value = |v: &str| json!({ "value": v });
        let credential = |u, p| repo_response(password_credential(u, p));
        let mut partial = success_response();
        partial["errors"] = json!([{ "message": "partial" }]);
        let not_found = "Repository not found in the database.";
        let no_username = "Failed to extract username from credentials.";

        for (response, expected) in [
            (success_response(), Ok(("myuser", "mypass"))),
            (
                json!({"data": {"CoreGenericRepository": {"edges": []}}}),
                Err(not_found),
            ),
            (
                json!({"data": {"CoreGenericRepository": {"edges": [{"node": null}]}}}),
                Err(not_found),
            ),
            (
                repo_response(Value::Null),
                Err("Repository doesn't have credentials defined."),
            ),
            (credential(Value::Null, value("mypass")), Err(no_username)),
            (
                credential(json!({"value": null}), value("mypass")),
                Err(no_username),
            ),
            (
                credential(value("myuser"), Value::Null),
                Err("Failed to extract password from credentials."),
            ),
            (json!({"data": null}), Err("No data in API response")),
            (
                json!({"data": null, "errors": [{"message": "first"}, {"message": "second"}]}),
                Err("GraphQL error: first | second"),
            ),
            (partial, Err("GraphQL error: partial")),
        ] {
            let result = extract_credential(serde_json::from_value(response.clone()).unwrap());
            let expected = expected
                .map(|(u, p)| (u.to_string(), p.to_string()))
                .map_err(String::from);
            assert_eq!(result, expected, "{response}");
        }
    }

    /// One answer of the test server: the status, extra header lines and the JSON body.
    type Reply = (&'static str, &'static str, Value);

    fn ok(body: Value) -> Reply {
        ("200 OK", "", body)
    }

    fn rate_limited() -> Reply {
        let body = json!({"errors": [{"message": "busy"}]});
        ("429 Too Many Requests", "Retry-After: 0\r\n", body)
    }

    /// Answer one request per reply over plain HTTP. Send each request, as the server got it,
    /// to the receiver before the answer, so a test does not wait for requests that do not come.
    fn serve(replies: Vec<Reply>) -> (String, std::sync::mpsc::Receiver<String>) {
        use std::io::{BufRead, BufReader, Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (requests, received) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for (status, headers, body) in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request = String::new();
                let mut content_length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    request.push_str(&line);
                    if line.trim().is_empty() {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':')
                        && name.eq_ignore_ascii_case("content-length")
                    {
                        content_length = value.trim().parse().unwrap();
                    }
                }
                let mut payload = vec![0; content_length];
                reader.read_exact(&mut payload).unwrap();
                request.push_str(&String::from_utf8(payload).unwrap());
                requests.send(request).unwrap();

                let body = body.to_string();
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\n{headers}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        (address, received)
    }

    /// Fetch the credential from a test server with only `vars` set.
    /// Return the result and the requests.
    fn fetch(
        vars: &[(&str, &str)],
        replies: Vec<Reply>,
    ) -> (Result<(String, String), String>, Vec<String>) {
        let (address, requests) = serve(replies);
        // A "/" at the end of the address must not change the URLs.
        let address = format!("{address}/");
        let mut all = vec![("INFRAHUB_INTERNAL_ADDRESS", address.as_str())];
        all.extend_from_slice(vars);
        set_env(&all);
        let config = InfrahubConfig::load(NO_FILE).unwrap();
        let result = fetch_credential(&config, "https://github.com/opsmill/repo.git");
        (result, requests.try_iter().collect())
    }

    /// Fetch the credential, check that it is the one of `success_response`, and return the requests.
    fn fetch_requests(vars: &[(&str, &str)], replies: Vec<Reply>) -> Vec<String> {
        let (credential, requests) = fetch(vars, replies);
        assert_eq!(credential.unwrap(), ("myuser".into(), "mypass".into()));
        requests
    }

    fn request_line(request: &str) -> &str {
        request.lines().next().unwrap()
    }

    #[test]
    fn fetch_queries_the_default_branch() {
        for (var, line) in [
            (None, "POST /graphql/main HTTP/1.1"),
            (
                Some(("INFRAHUB_DEFAULT_BRANCH", "release/1.0 rc")),
                "POST /graphql/release%2F1.0%20rc HTTP/1.1",
            ),
            // An empty branch queries the default branch of the server, as in the SDK.
            (
                Some(("INFRAHUB_DEFAULT_BRANCH", "")),
                "POST /graphql HTTP/1.1",
            ),
        ] {
            let requests = fetch_requests(var.as_slice(), vec![ok(success_response())]);
            let [query] = &requests[..] else {
                panic!("{requests:?}")
            };
            assert_eq!(request_line(query), line);
            assert!(!query.contains("\r\nx-infrahub-key:"), "{query}");
            assert!(!query.contains("\r\nauthorization:"), "{query}");
            assert!(!query.contains("\r\nx-priority:"), "{query}");
        }
    }

    #[test]
    fn fetch_sends_the_priority_only_on_the_query() {
        let vars = [
            ("INFRAHUB_PRIORITY", "High"),
            ("INFRAHUB_USERNAME", "admin"),
            ("INFRAHUB_PASSWORD", "pass"),
        ];
        let replies = vec![ok(json!({"access_token": "tok"})), ok(success_response())];
        let requests = fetch_requests(&vars, replies);
        let [login, query] = &requests[..] else {
            panic!("{requests:?}")
        };
        assert!(!login.contains("\r\nx-priority:"), "{login}");
        assert!(query.contains("\r\nx-priority: high\r\n"), "{query}");
    }

    #[test]
    fn fetch_sends_the_token_without_login() {
        // The token wins over the username and the password, so the helper does not log in.
        let vars = [
            ("INFRAHUB_API_TOKEN", "secret"),
            ("INFRAHUB_USERNAME", "admin"),
            ("INFRAHUB_PASSWORD", "pass"),
        ];
        let requests = fetch_requests(&vars, vec![ok(success_response())]);
        let [query] = &requests[..] else {
            panic!("{requests:?}")
        };
        assert_eq!(request_line(query), "POST /graphql/main HTTP/1.1");
        assert!(query.contains("\r\nx-infrahub-key: secret\r\n"), "{query}");
        assert!(
            query.contains("\r\nx-infrahub-tracker: infrahub-git-credential-helper\r\n"),
            "{query}"
        );
    }

    #[test]
    fn fetch_logs_in_with_username_and_password() {
        let vars = [
            ("INFRAHUB_USERNAME", "admin"),
            ("INFRAHUB_PASSWORD", "pass"),
        ];
        let replies = vec![ok(json!({"access_token": "tok"})), ok(success_response())];
        let requests = fetch_requests(&vars, replies);
        let [login, query] = &requests[..] else {
            panic!("{requests:?}")
        };
        assert_eq!(request_line(login), "POST /api/auth/login HTTP/1.1");
        let (_, body) = login.split_once("\r\n\r\n").unwrap();
        let body: Value = serde_json::from_str(body).unwrap();
        assert_eq!(body, json!({"username": "admin", "password": "pass"}));
        assert!(!login.contains("x-infrahub-tracker"), "{login}");
        assert_eq!(request_line(query), "POST /graphql/main HTTP/1.1");
        assert!(
            query.contains("\r\nauthorization: Bearer tok\r\n"),
            "{query}"
        );
    }

    #[test]
    fn fetch_logs_in_when_the_token_is_empty() {
        let vars = [
            ("INFRAHUB_API_TOKEN", ""),
            ("INFRAHUB_USERNAME", "admin"),
            ("INFRAHUB_PASSWORD", "pass"),
        ];
        let replies = vec![ok(json!({"access_token": "tok"})), ok(success_response())];
        let requests = fetch_requests(&vars, replies);
        let [login, query] = &requests[..] else {
            panic!("{requests:?}")
        };
        assert_eq!(request_line(login), "POST /api/auth/login HTTP/1.1");
        assert!(
            query.contains("\r\nauthorization: Bearer tok\r\n"),
            "{query}"
        );
        assert!(!query.contains("\r\nx-infrahub-key:"), "{query}");
    }

    #[test]
    fn fetch_retries_http_429() {
        // 2 seconds, because a helper that ignores `Retry-After` waits 1 second.
        let wait_two = ("429 Too Many Requests", "Retry-After: 2\r\n", json!({}));
        let start = std::time::Instant::now();
        let requests = fetch_requests(&[], vec![wait_two, ok(success_response())]);
        let elapsed = start.elapsed();
        assert!(elapsed >= Duration::from_secs(2), "{elapsed:?}");
        let lines: Vec<&str> = requests.iter().map(|r| request_line(r)).collect();
        assert_eq!(lines, ["POST /graphql/main HTTP/1.1"; 2]);

        let vars = [
            ("INFRAHUB_USERNAME", "admin"),
            ("INFRAHUB_PASSWORD", "pass"),
        ];
        let replies = vec![
            rate_limited(),
            ok(json!({"access_token": "tok"})),
            ok(success_response()),
        ];
        let requests = fetch_requests(&vars, replies);
        let lines: Vec<&str> = requests.iter().map(|r| request_line(r)).collect();
        let login = "POST /api/auth/login HTTP/1.1";
        assert_eq!(lines, [login, login, "POST /graphql/main HTTP/1.1"]);
        assert!(requests[2].contains("\r\nauthorization: Bearer tok\r\n"));
    }

    #[test]
    fn retry_wait_reads_retry_after() {
        for (retry_after, seconds) in [
            (None, 1),
            (Some("5"), 5),
            (Some("120"), 60),
            (Some("soon"), 1),
        ] {
            let wait = retry_wait(retry_after);
            assert_eq!(wait, Duration::from_secs(seconds), "{retry_after:?}");
        }
    }

    #[test]
    fn fetch_http_errors() {
        let denied = (
            "401 Unauthorized",
            "",
            json!({"errors": [{"message": "denied"}]}),
        );
        let unavailable = ("503 Service Unavailable", "", json!({}));
        let bad_redirect = ("302 Found", "Location: ftp://other\r\n", json!({}));
        let login = [
            ("INFRAHUB_USERNAME", "admin"),
            ("INFRAHUB_PASSWORD", "pass"),
        ];
        // The first request and 10 retries, as in the SDK.
        for (vars, replies, error, count) in [
            (&[][..], vec![rate_limited(); 11], "http status: 429", 11),
            (&[][..], vec![denied.clone()], "http status: 401", 1),
            (&[][..], vec![unavailable], "http status: 503", 1),
            // The text of a request error must reach the user.
            (
                &[][..],
                vec![bad_redirect],
                "bad uri: unknown scheme: ftp",
                1,
            ),
            (
                &login[..],
                vec![denied],
                "Authentication failed: http status: 401",
                1,
            ),
        ] {
            let (result, requests) = fetch(vars, replies);
            assert_eq!(result, Err(error.to_string()));
            assert_eq!(requests.len(), count, "{error}");
        }
    }
}
