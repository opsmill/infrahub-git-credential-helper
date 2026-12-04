use std::io::{self, IsTerminal, Read};
use std::process;

use clap::{Parser, Subcommand};

use infrahub_credential_helper::{InfrahubConfig, fetch_credential};

#[derive(Parser)]
#[command(name = "infrahub-git-credential")]
struct Cli {
    #[arg(
        long,
        global = true,
        env = "INFRAHUB_CONFIG",
        default_value = "infrahub.toml"
    )]
    config_file: String,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Retrieve credentials for a git repository
    Get {
        /// Input string (key=value pairs); read from stdin if omitted
        input_str: Option<String>,
    },
    /// Store credentials (no-op)
    Store { input_str: Option<String> },
    /// Erase credentials (no-op)
    Erase { input_str: Option<String> },
}

/// Parse the key=value input from the git credential protocol.
///
/// Splits on ALL `=` signs and takes index 1 only.
/// For `path=foo=bar`, this returns `"foo"` (not `"foo=bar"`).
fn parse_helper_get_input(text: &str) -> Result<String, String> {
    let (mut protocol, mut host, mut path) = (None, None, None);

    for line in text.lines() {
        let mut parts = line.split('=');
        let (Some(key), Some(value)) = (parts.next(), parts.next()) else {
            continue;
        };
        match key {
            "protocol" => protocol = Some(value),
            "host" => host = Some(value),
            "path" => path = Some(value),
            _ => {}
        }
    }

    let (Some(protocol), Some(host)) = (protocol, host) else {
        return Err("Input format not supported.".to_string());
    };
    let Some(path) = path else {
        return Err(
            "Git usehttppath must be enabled to use this helper. You can activate it with\n    git config --global credential.usehttppath true\n    ".to_string(),
        );
    };

    Ok(format!("{protocol}://{host}/{path}"))
}

fn get(input_str: Option<String>, config_file: &str) -> Result<(String, String), String> {
    let input = match input_str {
        Some(s) => s,
        None if io::stdin().is_terminal() => return Err("No input provided.".to_string()),
        None => {
            let mut buf = String::new();
            io::stdin().read_to_string(&mut buf).unwrap_or_default();
            buf.trim().to_string()
        }
    };

    let location = parse_helper_get_input(&input)?;
    let config = InfrahubConfig::load(config_file)?;
    fetch_credential(&config, &location)
}

fn main() {
    let cli = Cli::parse();
    // `store` and `erase` do nothing.
    let Commands::Get { input_str } = cli.command else {
        return;
    };

    match get(input_str, &cli.config_file) {
        Ok((username, password)) => {
            println!("username={username}");
            println!("password={password}");
        }
        Err(msg) => {
            println!("{msg}");
            process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_helper_get_input_cases() {
        let unsupported = Err("Input format not supported.");
        for (input, expected) in [
            (
                "protocol=https\nhost=github.com\npath=opsmill/repo.git",
                Ok("https://github.com/opsmill/repo.git"),
            ),
            // Python's `split("=")[1]` keeps only the text up to the next "=".
            (
                "protocol=https\nhost=example.com\npath=foo=bar",
                Ok("https://example.com/foo"),
            ),
            (
                "protocol=https\ngarbage\nhost=github.com\n\npath=repo.git",
                Ok("https://github.com/repo.git"),
            ),
            ("host=github.com\npath=repo.git", unsupported),
            ("protocol=https\npath=repo.git", unsupported),
            ("", unsupported),
        ] {
            let result = parse_helper_get_input(input);
            assert_eq!(
                result.as_deref().map_err(String::as_str),
                expected,
                "{input:?}"
            );
        }

        let err = parse_helper_get_input("protocol=https\nhost=github.com").unwrap_err();
        assert!(err.contains("usehttppath"), "{err}");
    }

    #[test]
    fn config_file_before_or_after_subcommand() {
        for args in [
            ["infrahub-git-credential", "--config-file", "x.toml", "get"],
            ["infrahub-git-credential", "get", "--config-file", "x.toml"],
        ] {
            let cli = Cli::try_parse_from(args).unwrap();
            assert_eq!(cli.config_file, "x.toml", "{args:?}");
        }
    }
}
