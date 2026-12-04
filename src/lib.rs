use std::env;
use std::fs;
use std::time::Duration;

use graphql_client::GraphQLQuery;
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
struct TomlConfig {
    main: Option<MainSection>,
    #[serde(default)]
    http: HttpSection,
    #[serde(default)]
    tls: TlsSection,
}

#[derive(Deserialize)]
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

pub struct InfrahubConfig {
    pub address: String,
    pub api_token: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub timeout: u64,
    pub proxy: Option<String>,
    pub default_branch: String,
    pub tls_insecure: bool,
    /// A file path or the PEM text itself, like Infrahub's CA settings.
    pub tls_ca_file: Option<String>,
}

impl InfrahubConfig {
    /// Load configuration with priority: env vars > TOML file.
    ///
    /// Address: INFRAHUB_INTERNAL_ADDRESS env > `[main].internal_address` from TOML.
    /// Auth: INFRAHUB_API_TOKEN (token auth) or INFRAHUB_USERNAME + INFRAHUB_PASSWORD (password auth).
    /// TLS: `http.tls_insecure` > `http.tls_ca_bundle` > `tls.ca_bundle` > SDK variables > system store.
    /// Config file path: `--config-file` arg > INFRAHUB_CONFIG env > `infrahub.toml`.
    pub fn load(config_file_override: Option<&str>) -> Result<Self, String> {
        let api_token = env::var("INFRAHUB_API_TOKEN").ok();
        let username = env::var("INFRAHUB_USERNAME").ok();
        let password = env::var("INFRAHUB_PASSWORD").ok();
        let proxy = setting("INFRAHUB_PROXY", None);
        let timeout = env::var("INFRAHUB_TIMEOUT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(30);
        let default_branch =
            env::var("INFRAHUB_DEFAULT_BRANCH").unwrap_or_else(|_| "main".to_string());

        let config_path = config_file_override
            .map(String::from)
            .or_else(|| env::var("INFRAHUB_CONFIG").ok())
            .unwrap_or_else(|| "infrahub.toml".to_string());
        // Read the file even when the address comes from env: it can hold the TLS settings.
        // Infrahub reads the file only when `Path.exists()` is true.
        let file: TomlConfig = if std::path::Path::new(&config_path).exists() {
            let content = fs::read_to_string(&config_path)
                .map_err(|e| format!("Failed to read config file {config_path}: {e}"))?;
            toml::from_str(&content)
                .map_err(|e| format!("Failed to parse config file {config_path}: {e}"))?
        } else {
            TomlConfig::default()
        };

        let address = env::var("INFRAHUB_INTERNAL_ADDRESS")
            .ok()
            .or(file.main.and_then(|m| m.internal_address))
            .ok_or(
                "No Infrahub server address configured. Set INFRAHUB_INTERNAL_ADDRESS or configure [main].internal_address in config file.",
            )?;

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

        let (tls_insecure, tls_ca_file) = if http_insecure == Some(true) {
            (true, None)
        } else if ca_bundle.is_some() {
            (false, ca_bundle)
        } else {
            // The SDK variables come last: Infrahub ignores them, but the README documents them.
            let sdk_insecure = bool_setting(
                setting("INFRAHUB_TLS_INSECURE", None),
                "INFRAHUB_TLS_INSECURE",
            )?;
            (
                sdk_insecure == Some(true),
                setting("INFRAHUB_TLS_CA_FILE", None),
            )
        };

        Ok(Self {
            address,
            api_token,
            username,
            password,
            timeout,
            proxy,
            default_branch,
            tls_insecure,
            tls_ca_file,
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

/// Select the proxy like httpx: `INFRAHUB_PROXY` for every request, else the variable for
/// the scheme of the address, else `ALL_PROXY`.
fn select_proxy(config: &InfrahubConfig) -> Result<Option<ureq::Proxy>, String> {
    let invalid = |e: ureq::Error| format!("Invalid proxy URL: {e}");
    if let Some(url) = &config.proxy {
        return ureq::Proxy::new(url).map(Some).map_err(invalid);
    }

    let scheme_var = if config.address.to_ascii_lowercase().starts_with("https://") {
        "https_proxy"
    } else {
        "http_proxy"
    };
    let Some(url) = proxy_env(scheme_var).or_else(|| proxy_env("all_proxy")) else {
        return Ok(None);
    };
    let proxy = ureq::Proxy::new(&url).map_err(invalid)?;
    let Some(no_proxy) = proxy_env("no_proxy") else {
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

/// Load the certificates of a CA setting, which holds a file path or the PEM text itself.
fn load_ca_bundle(value: &str) -> Result<ureq::tls::RootCerts, String> {
    let pem = if value.contains("-----BEGIN ") {
        let text = value.trim();
        // Env files cannot always hold line breaks, so Infrahub also reads a literal "\n".
        if !text.contains('\n') {
            text.replace("\\n", "\n").into_bytes()
        } else {
            text.as_bytes().to_vec()
        }
    } else {
        fs::read(value).map_err(|e| format!("Failed to read CA file: {e}"))?
    };

    let mut certs = Vec::new();
    for item in ureq::tls::parse_pem(&pem) {
        match item.map_err(|e| format!("Failed to parse CA certificate: {e}"))? {
            ureq::tls::PemItem::Certificate(cert) => certs.push(cert),
            _ => continue,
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
    let mut tls_builder = ureq::tls::TlsConfig::builder();

    if config.tls_insecure {
        tls_builder = tls_builder.disable_verification(true);
    } else if let Some(ca_bundle) = &config.tls_ca_file {
        // Trust only the bundle, as Infrahub does.
        tls_builder = tls_builder.root_certs(load_ca_bundle(ca_bundle)?);
    } else {
        tls_builder = tls_builder.root_certs(ureq::tls::RootCerts::PlatformVerifier);
    }

    // Always set the proxy: the default config takes the first proxy variable for every scheme.
    Ok(ureq::config::Config::builder()
        .timeout_global(Some(Duration::from_secs(config.timeout)))
        .tls_config(tls_builder.build())
        .proxy(select_proxy(config)?)
        .build()
        .new_agent())
}

/// Authenticate with Infrahub and return the auth header (key, value).
fn resolve_auth_header(
    agent: &ureq::Agent,
    config: &InfrahubConfig,
) -> Result<Option<(String, String)>, String> {
    if let Some(token) = &config.api_token {
        return Ok(Some(("X-INFRAHUB-KEY".to_string(), token.clone())));
    }

    if let (Some(username), Some(password)) = (&config.username, &config.password) {
        let url = format!("{}/api/auth/login", config.address.trim_end_matches('/'));
        let body = serde_json::json!({ "username": username, "password": password });
        let mut resp = agent
            .post(&url)
            .header("Content-Type", "application/json")
            .send_json(&body)
            .map_err(|e| format!("Authentication failed: {e}"))?;
        let data: serde_json::Value = resp
            .body_mut()
            .read_json()
            .map_err(|e| format!("Failed to parse auth response: {e}"))?;
        let access_token = data["access_token"]
            .as_str()
            .ok_or("Authentication response missing access_token")?;
        return Ok(Some((
            "Authorization".to_string(),
            format!("Bearer {access_token}"),
        )));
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

    let mut req = agent
        .post(&url)
        .header("Content-Type", "application/json")
        .header("X-Infrahub-Tracker", "infrahub-git-credential-helper");
    if let Some((key, value)) = &auth_header {
        req = req.header(key.as_str(), value.as_str());
    }

    let mut resp = req.send_json(&request_body).map_err(|e| format!("{e}"))?;
    let response_body: graphql_client::Response<get_repo_credential::ResponseData> =
        resp.body_mut().read_json().map_err(|e| format!("{e}"))?;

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

    let edges = &data.core_generic_repository.edges;
    if edges.is_empty() {
        return Err("Repository not found in the database.".to_string());
    }

    let repo_node = edges[0]
        .node
        .as_ref()
        .ok_or("Repository not found in the database.")?;
    let cred_node = repo_node
        .credential
        .node
        .as_ref()
        .ok_or("Repository doesn't have credentials defined.")?;

    match cred_node.on {
        CredentialOn::CorePasswordCredential(ref cred) => {
            let username = cred
                .username
                .as_ref()
                .and_then(|u| u.value.clone())
                .ok_or("Failed to extract username from credentials.")?;
            let password = cred
                .password
                .as_ref()
                .and_then(|p| p.value.clone())
                .ok_or("Failed to extract password from credentials.")?;
            Ok((username, password))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SAFETY: `env::set_var`/`remove_var` are unsafe because concurrent access to
    // env vars is undefined behavior. These tests run single-threaded (`--test-threads=1`
    // in Makefile) so no concurrent access occurs.

    unsafe fn set_env(key: &str, val: &str) {
        unsafe { env::set_var(key, val) };
    }

    unsafe fn remove_env(key: &str) {
        unsafe { env::remove_var(key) };
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("infrahub-test-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn config_env_var_overrides_everything() {
        let dir = temp_dir("env-override");
        let path = dir.join("test.toml");
        fs::write(&path, "[main]\ninternal_address = \"http://toml:9000\"\n").unwrap();

        unsafe { set_env("INFRAHUB_INTERNAL_ADDRESS", "http://env:8000") };
        let config = InfrahubConfig::load(Some(path.to_str().unwrap())).unwrap();
        assert_eq!(config.address, "http://env:8000");

        unsafe { remove_env("INFRAHUB_INTERNAL_ADDRESS") };
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn config_falls_back_to_toml() {
        unsafe {
            remove_env("INFRAHUB_INTERNAL_ADDRESS");
            remove_env("INFRAHUB_API_TOKEN");
        }

        let dir = temp_dir("toml-fallback");
        let path = dir.join("test.toml");
        fs::write(&path, "[main]\ninternal_address = \"http://toml:9000\"\n").unwrap();

        let config = InfrahubConfig::load(Some(path.to_str().unwrap())).unwrap();
        assert_eq!(config.address, "http://toml:9000");

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn config_api_token_from_env() {
        unsafe {
            set_env("INFRAHUB_INTERNAL_ADDRESS", "http://test:8000");
            set_env("INFRAHUB_API_TOKEN", "secret123");
        }
        let config = InfrahubConfig::load(None).unwrap();
        assert_eq!(config.api_token.as_deref(), Some("secret123"));
        unsafe {
            remove_env("INFRAHUB_INTERNAL_ADDRESS");
            remove_env("INFRAHUB_API_TOKEN");
        }
    }

    #[test]
    fn config_username_password_from_env() {
        unsafe {
            set_env("INFRAHUB_INTERNAL_ADDRESS", "http://test:8000");
            set_env("INFRAHUB_USERNAME", "admin");
            set_env("INFRAHUB_PASSWORD", "infrahub");
        }
        let config = InfrahubConfig::load(None).unwrap();
        assert_eq!(config.username.as_deref(), Some("admin"));
        assert_eq!(config.password.as_deref(), Some("infrahub"));
        unsafe {
            remove_env("INFRAHUB_INTERNAL_ADDRESS");
            remove_env("INFRAHUB_USERNAME");
            remove_env("INFRAHUB_PASSWORD");
        }
    }

    #[test]
    fn config_errors_when_no_address_available() {
        unsafe { remove_env("INFRAHUB_INTERNAL_ADDRESS") };
        let result = InfrahubConfig::load(Some("/nonexistent/path.toml"));
        assert!(result.is_err());
    }

    #[test]
    fn config_errors_on_toml_without_address() {
        unsafe { remove_env("INFRAHUB_INTERNAL_ADDRESS") };

        let dir = temp_dir("no-address");
        let path = dir.join("test.toml");
        fs::write(&path, "[main]\n").unwrap();

        let result = InfrahubConfig::load(Some(path.to_str().unwrap()));
        assert!(result.is_err());

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn config_unreadable_file_is_an_error() {
        clear_env();
        let dir = temp_dir("unreadable");
        let not_utf8 = dir.join("not-utf8.toml");
        fs::write(&not_utf8, b"\xff\xfe").unwrap();
        // These paths exist, so Infrahub also fails to read them.
        for path in [&dir, &not_utf8] {
            let path = path.to_str().unwrap();
            let err = InfrahubConfig::load(Some(path)).err().unwrap();
            assert!(
                err.starts_with(&format!("Failed to read config file {path}: ")),
                "{err}"
            );
        }

        // `Path.exists()` is false for a path through a file, so Infrahub uses the defaults.
        unsafe { set_env("INFRAHUB_INTERNAL_ADDRESS", "http://env:8000") };
        let through_file = not_utf8.join("infrahub.toml");
        let config = InfrahubConfig::load(Some(through_file.to_str().unwrap())).unwrap();
        assert_eq!(config.address, "http://env:8000");

        unsafe { remove_env("INFRAHUB_INTERNAL_ADDRESS") };
        fs::remove_dir_all(&dir).ok();
    }

    const CA1: &str = include_str!("../testdata/ca1.pem");
    const CA2: &str = include_str!("../testdata/ca2.pem");

    const ENV_VARS: &[&str] = &[
        "INFRAHUB_INTERNAL_ADDRESS",
        "INFRAHUB_API_TOKEN",
        "INFRAHUB_USERNAME",
        "INFRAHUB_PASSWORD",
        "INFRAHUB_PROXY",
        "INFRAHUB_TIMEOUT",
        "INFRAHUB_CONFIG",
        "INFRAHUB_DEFAULT_BRANCH",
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

    fn clear_env() {
        for key in ENV_VARS {
            unsafe { remove_env(key) };
        }
    }

    /// Load the config from a TOML file that holds `extra` after a `[main]` address.
    fn load_with_toml(name: &str, extra: &str) -> Result<InfrahubConfig, String> {
        let dir = temp_dir(name);
        let path = dir.join("test.toml");
        fs::write(
            &path,
            format!("[main]\ninternal_address = \"http://toml:9000\"\n{extra}"),
        )
        .unwrap();
        let result = InfrahubConfig::load(Some(path.to_str().unwrap()));
        fs::remove_dir_all(&dir).ok();
        result
    }

    #[test]
    fn tls_http_insecure_from_env() {
        clear_env();
        unsafe { set_env("INFRAHUB_HTTP_TLS_INSECURE", "true") };
        let config = load_with_toml("http-insecure-env", "").unwrap();
        assert!(config.tls_insecure);
        clear_env();
    }

    #[test]
    fn tls_http_insecure_from_toml() {
        clear_env();
        let config = load_with_toml("http-insecure-toml", "[http]\ntls_insecure = true\n").unwrap();
        assert!(config.tls_insecure);
    }

    #[test]
    fn tls_settings_read_from_toml_when_address_from_env() {
        clear_env();
        unsafe { set_env("INFRAHUB_INTERNAL_ADDRESS", "http://env:8000") };
        let config = load_with_toml(
            "tls-toml-env-address",
            "[tls]\nca_bundle = \"/ca/global.pem\"\n",
        )
        .unwrap();
        assert_eq!(config.address, "http://env:8000");
        assert_eq!(config.tls_ca_file.as_deref(), Some("/ca/global.pem"));
        clear_env();
    }

    #[test]
    fn tls_http_insecure_wins_over_ca_bundles() {
        clear_env();
        unsafe {
            set_env("INFRAHUB_HTTP_TLS_INSECURE", "true");
            set_env("INFRAHUB_HTTP_TLS_CA_BUNDLE", "/ca/http.pem");
            set_env("INFRAHUB_TLS_CA_BUNDLE", "/ca/global.pem");
        }
        let config = load_with_toml("http-insecure-wins", "").unwrap();
        assert!(config.tls_insecure);
        assert_eq!(config.tls_ca_file, None);
        clear_env();
    }

    #[test]
    fn tls_http_ca_bundle_wins_over_global_ca_bundle() {
        clear_env();
        unsafe {
            set_env("INFRAHUB_HTTP_TLS_CA_BUNDLE", "/ca/http.pem");
            set_env("INFRAHUB_TLS_CA_BUNDLE", "/ca/global.pem");
        }
        let config = load_with_toml("http-ca-wins", "").unwrap();
        assert!(!config.tls_insecure);
        assert_eq!(config.tls_ca_file.as_deref(), Some("/ca/http.pem"));
        clear_env();
    }

    #[test]
    fn tls_global_ca_bundle_from_toml() {
        clear_env();
        let config =
            load_with_toml("global-ca-toml", "[tls]\nca_bundle = \"/ca/global.pem\"\n").unwrap();
        assert_eq!(config.tls_ca_file.as_deref(), Some("/ca/global.pem"));
    }

    #[test]
    fn tls_env_wins_over_toml() {
        clear_env();
        unsafe {
            set_env("INFRAHUB_HTTP_TLS_INSECURE", "false");
            set_env("INFRAHUB_HTTP_TLS_CA_BUNDLE", "/ca/env.pem");
        }
        let toml = "[http]\ntls_insecure = true\ntls_ca_bundle = \"/ca/toml.pem\"\n";
        let config = load_with_toml("tls-env-wins", toml).unwrap();
        assert!(!config.tls_insecure);
        assert_eq!(config.tls_ca_file.as_deref(), Some("/ca/env.pem"));
        clear_env();
    }

    #[test]
    fn tls_sdk_variables_are_the_last_fallback() {
        clear_env();
        unsafe {
            set_env("INFRAHUB_TLS_INSECURE", "true");
            set_env("INFRAHUB_TLS_CA_FILE", "/ca/sdk.pem");
            set_env("INFRAHUB_TLS_CA_BUNDLE", "/ca/global.pem");
        }
        let config = load_with_toml("sdk-last", "").unwrap();
        assert!(!config.tls_insecure);
        assert_eq!(config.tls_ca_file.as_deref(), Some("/ca/global.pem"));
        clear_env();
    }

    #[test]
    fn tls_sdk_variables_still_work_alone() {
        clear_env();
        unsafe { set_env("INFRAHUB_TLS_CA_FILE", "/ca/sdk.pem") };
        let config = load_with_toml("sdk-ca-alone", "").unwrap();
        assert_eq!(config.tls_ca_file.as_deref(), Some("/ca/sdk.pem"));

        unsafe { set_env("INFRAHUB_TLS_INSECURE", "true") };
        let config = load_with_toml("sdk-insecure-alone", "").unwrap();
        assert!(config.tls_insecure);
        clear_env();
    }

    const INSECURE_VARS: [&str; 2] = ["INFRAHUB_HTTP_TLS_INSECURE", "INFRAHUB_TLS_INSECURE"];

    #[test]
    fn tls_insecure_accepts_pydantic_booleans() {
        for name in INSECURE_VARS {
            clear_env();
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
                unsafe { set_env(name, value) };
                let config = load_with_toml("pydantic-bool", "").unwrap();
                assert_eq!(config.tls_insecure, expected, "{name}={value:?}");
            }
        }
        clear_env();
    }

    #[test]
    fn tls_insecure_rejects_invalid_boolean() {
        for name in INSECURE_VARS {
            clear_env();
            unsafe { set_env(name, "maybe") };
            let err = load_with_toml("invalid-bool", "").err().unwrap();
            assert!(err.contains(&format!("for {name}")), "{err}");
        }
        clear_env();
    }

    #[test]
    fn tls_blank_values_count_as_unset() {
        for blank in ["", "  "] {
            clear_env();
            unsafe { set_env("INFRAHUB_TLS_CA_BUNDLE", blank) };
            let config =
                load_with_toml("blank-ca", "[tls]\nca_bundle = \"/ca/toml.pem\"\n").unwrap();
            assert_eq!(config.tls_ca_file.as_deref(), Some("/ca/toml.pem"));

            // With every TLS variable blank, the system store applies.
            unsafe {
                set_env("INFRAHUB_TLS_CA_FILE", blank);
                set_env("INFRAHUB_TLS_INSECURE", blank);
            }
            let config = load_with_toml("blank-all", "").unwrap();
            assert!(!config.tls_insecure, "{blank:?}");
            assert!(matches!(
                build_agent(&config)
                    .unwrap()
                    .config()
                    .tls_config()
                    .root_certs(),
                ureq::tls::RootCerts::PlatformVerifier
            ));
        }
        clear_env();
    }

    fn root_cert_count(config: &InfrahubConfig) -> usize {
        let agent = build_agent(config).unwrap();
        match agent.config().tls_config().root_certs() {
            ureq::tls::RootCerts::Specific(certs) => certs.len(),
            other => panic!("expected specific root certs, got {other:?}"),
        }
    }

    #[test]
    fn tls_uses_system_store_by_default() {
        let config = test_config(None, None, None);
        let agent = build_agent(&config).unwrap();
        assert!(matches!(
            agent.config().tls_config().root_certs(),
            ureq::tls::RootCerts::PlatformVerifier
        ));
    }

    #[test]
    fn tls_ca_bundle_accepts_pem_text() {
        let mut config = test_config(None, None, None);
        config.tls_ca_file = Some(CA1.to_string());
        assert_eq!(root_cert_count(&config), 1);
    }

    #[test]
    fn tls_ca_bundle_accepts_pem_text_with_escaped_newlines() {
        let mut config = test_config(None, None, None);
        config.tls_ca_file = Some(CA1.trim().replace('\n', "\\n"));
        assert_eq!(root_cert_count(&config), 1);
    }

    #[test]
    fn tls_ca_bundle_loads_every_certificate() {
        let dir = temp_dir("bundle");
        let path = dir.join("bundle.pem");
        fs::write(&path, format!("{CA1}{CA2}")).unwrap();
        let mut config = test_config(None, None, None);
        config.tls_ca_file = Some(path.to_str().unwrap().to_string());
        assert_eq!(root_cert_count(&config), 2);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn tls_ca_bundle_missing_file_is_an_error() {
        let mut config = test_config(None, None, None);
        config.tls_ca_file = Some("/nonexistent/ca.pem".to_string());
        let err = build_agent(&config).err().unwrap();
        assert!(err.starts_with("Failed to read CA file"), "{err}");
    }

    #[test]
    fn tls_ca_bundle_without_certificate_is_an_error() {
        let dir = temp_dir("no-cert");
        let path = dir.join("empty.pem");
        fs::write(&path, "not a certificate\n").unwrap();
        let mut config = test_config(None, None, None);
        config.tls_ca_file = Some(path.to_str().unwrap().to_string());
        assert!(build_agent(&config).is_err());
        fs::remove_dir_all(&dir).ok();
    }

    const SUCCESS_RESPONSE: &str = r#"{
        "data": {
            "CoreGenericRepository": {
                "edges": [{
                    "node": {
                        "__typename": "CoreRepository",
                        "id": "repo-1",
                        "credential": {
                            "node": {
                                "__typename": "CorePasswordCredential",
                                "id": "cred-1",
                                "username": { "value": "myuser" },
                                "password": { "value": "mypass" }
                            }
                        }
                    }
                }]
            }
        }
    }"#;

    /// Answer one request over plain HTTP and return the request line the helper sent.
    fn serve_once() -> (String, std::thread::JoinHandle<String>) {
        use std::io::{BufRead, BufReader, Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut content_length = 0;
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                if header.trim().is_empty() {
                    break;
                }
                if let Some((name, value)) = header.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    content_length = value.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; content_length];
            reader.read_exact(&mut body).unwrap();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{SUCCESS_RESPONSE}",
                SUCCESS_RESPONSE.len()
            )
            .unwrap();
            request_line.trim_end().to_string()
        });
        (address, handle)
    }

    fn fetch_request_line(default_branch: Option<&str>) -> String {
        clear_env();
        let (address, server) = serve_once();
        unsafe { set_env("INFRAHUB_INTERNAL_ADDRESS", &address) };
        if let Some(branch) = default_branch {
            unsafe { set_env("INFRAHUB_DEFAULT_BRANCH", branch) };
        }
        let config = InfrahubConfig::load(Some("/nonexistent/path.toml")).unwrap();
        let credential = fetch_credential(&config, "https://github.com/opsmill/repo.git");
        clear_env();
        assert_eq!(credential.unwrap(), ("myuser".into(), "mypass".into()));
        server.join().unwrap()
    }

    #[test]
    fn fetch_queries_main_branch_by_default() {
        assert_eq!(fetch_request_line(None), "POST /graphql/main HTTP/1.1");
    }

    #[test]
    fn fetch_queries_default_branch_from_env() {
        assert_eq!(
            fetch_request_line(Some("release/1.0 rc")),
            "POST /graphql/release%2F1.0%20rc HTTP/1.1"
        );
    }

    #[test]
    fn fetch_queries_server_default_branch_when_branch_is_empty() {
        assert_eq!(fetch_request_line(Some("")), "POST /graphql HTTP/1.1");
    }

    const HTTP_ADDRESS: &str = "http://infrahub:8000";
    const HTTPS_ADDRESS: &str = "https://infrahub:8443";

    /// Return the proxy of the agent for `address`, with only `vars` set.
    fn agent_proxy(address: &str, vars: &[(&str, &str)]) -> Option<ureq::Proxy> {
        clear_env();
        unsafe { set_env("INFRAHUB_INTERNAL_ADDRESS", address) };
        for (name, value) in vars {
            unsafe { set_env(name, value) };
        }
        let config = InfrahubConfig::load(Some("/nonexistent/path.toml")).unwrap();
        let proxy = build_agent(&config).unwrap().config().proxy().cloned();
        clear_env();
        proxy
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
        assert!(
            !agent_proxy(HTTP_ADDRESS, &vars)
                .unwrap()
                .is_no_proxy(&address)
        );
    }

    fn mock_response(json: &str) -> graphql_client::Response<get_repo_credential::ResponseData> {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn extract_credential_success() {
        let resp = mock_response(SUCCESS_RESPONSE);
        let (username, password) = extract_credential(resp).unwrap();
        assert_eq!(username, "myuser");
        assert_eq!(password, "mypass");
    }

    #[test]
    fn extract_credential_empty_edges() {
        let resp = mock_response(
            r#"{
                "data": {
                    "CoreGenericRepository": {
                        "edges": []
                    }
                }
            }"#,
        );
        let err = extract_credential(resp).unwrap_err();
        assert_eq!(err, "Repository not found in the database.");
    }

    #[test]
    fn extract_credential_no_credential_node() {
        let resp = mock_response(
            r#"{
                "data": {
                    "CoreGenericRepository": {
                        "edges": [{
                            "node": {
                                "__typename": "CoreRepository",
                                "id": "repo-1",
                                "credential": {
                                    "node": null
                                }
                            }
                        }]
                    }
                }
            }"#,
        );
        let err = extract_credential(resp).unwrap_err();
        assert_eq!(err, "Repository doesn't have credentials defined.");
    }

    #[test]
    fn extract_credential_missing_username() {
        let resp = mock_response(
            r#"{
                "data": {
                    "CoreGenericRepository": {
                        "edges": [{
                            "node": {
                                "__typename": "CoreRepository",
                                "id": "repo-1",
                                "credential": {
                                    "node": {
                                        "__typename": "CorePasswordCredential",
                                        "id": "cred-1",
                                        "username": null,
                                        "password": { "value": "mypass" }
                                    }
                                }
                            }
                        }]
                    }
                }
            }"#,
        );
        let err = extract_credential(resp).unwrap_err();
        assert_eq!(err, "Failed to extract username from credentials.");
    }

    #[test]
    fn extract_credential_no_data() {
        let resp: graphql_client::Response<get_repo_credential::ResponseData> =
            graphql_client::Response {
                data: None,
                errors: None,
                extensions: None,
            };
        let err = extract_credential(resp).unwrap_err();
        assert_eq!(err, "No data in API response");
    }

    #[test]
    fn extract_credential_reports_graphql_errors() {
        let without_data =
            r#"{"data": null, "errors": [{"message": "first"}, {"message": "second"}]}"#;
        let err = extract_credential(mock_response(without_data)).unwrap_err();
        assert_eq!(err, "GraphQL error: first | second");

        let mut with_data: serde_json::Value = serde_json::from_str(SUCCESS_RESPONSE).unwrap();
        with_data["errors"] = serde_json::json!([{ "message": "partial" }]);
        let err = extract_credential(serde_json::from_value(with_data).unwrap()).unwrap_err();
        assert_eq!(err, "GraphQL error: partial");
    }

    fn test_config(
        api_token: Option<&str>,
        username: Option<&str>,
        password: Option<&str>,
    ) -> InfrahubConfig {
        InfrahubConfig {
            address: "http://test:8000".to_string(),
            api_token: api_token.map(String::from),
            username: username.map(String::from),
            password: password.map(String::from),
            timeout: 60,
            proxy: None,
            default_branch: "main".to_string(),
            tls_insecure: false,
            tls_ca_file: None,
        }
    }

    #[test]
    fn resolve_auth_header_with_token() {
        let config = test_config(Some("mytoken"), None, None);
        let agent = build_agent(&config).unwrap();
        let header = resolve_auth_header(&agent, &config).unwrap();
        assert_eq!(
            header,
            Some(("X-INFRAHUB-KEY".to_string(), "mytoken".to_string()))
        );
    }

    #[test]
    fn resolve_auth_header_with_no_credentials() {
        let config = test_config(None, None, None);
        let agent = build_agent(&config).unwrap();
        let header = resolve_auth_header(&agent, &config).unwrap();
        assert_eq!(header, None);
    }

    #[test]
    fn resolve_auth_header_token_takes_priority() {
        let config = test_config(Some("mytoken"), Some("admin"), Some("pass"));
        let agent = build_agent(&config).unwrap();
        let header = resolve_auth_header(&agent, &config).unwrap();
        assert_eq!(
            header,
            Some(("X-INFRAHUB-KEY".to_string(), "mytoken".to_string()))
        );
    }
}
