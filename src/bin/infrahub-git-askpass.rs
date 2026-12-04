use std::io::{self, Read};
use std::process;

use clap::Parser;
use regex::Regex;

use infrahub_credential_helper::{InfrahubConfig, fetch_credential};

#[derive(Parser)]
#[command(name = "infrahub-git-askpass")]
struct Cli {
    #[arg(long, env = "INFRAHUB_CONFIG", default_value = "infrahub.toml")]
    config_file: String,

    /// Prompt text (e.g., "Username for 'https://...':")
    text: Vec<String>,
}

/// Parse the prompt of git. Return the repository location, and true when git asks for the
/// password.
fn parse_prompt(text: &str) -> Option<(String, bool)> {
    let username = Regex::new(r"^Username.*'(.*)'").unwrap();
    let password = Regex::new(r"^Password.*'(.*://)(.*)@(.*)'").unwrap();

    if let Some(caps) = username.captures(text) {
        return Some((caps[1].to_string(), false));
    }
    let caps = password.captures(text)?;
    Some((format!("{}{}", &caps[1], &caps[3]), true))
}

fn run(cli: Cli) -> Result<String, String> {
    let text = if cli.text.is_empty() {
        let mut buf = String::new();
        io::stdin().read_to_string(&mut buf).unwrap_or_default();
        buf.trim().to_string()
    } else {
        cli.text.join(" ")
    };

    let (location, wants_password) = parse_prompt(&text)
        .ok_or_else(|| format!("Unable to identify the request type in '{text}'"))?;
    let config = InfrahubConfig::load(&cli.config_file)?;
    let (username, password) = fetch_credential(&config, &location)?;
    Ok(if wants_password { password } else { username })
}

fn main() {
    match run(Cli::parse()) {
        Ok(value) => println!("{value}"),
        Err(msg) => {
            eprintln!("{msg}");
            process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_prompt_cases() {
        let location = "https://github.com/opsmill/repo.git".to_string();
        for (prompt, expected) in [
            (
                "Username for 'https://github.com/opsmill/repo.git': ",
                Some((location.clone(), false)),
            ),
            // The password prompt holds the username, which the location must not keep.
            (
                "Password for 'https://admin@github.com/opsmill/repo.git': ",
                Some((location, true)),
            ),
            ("Password for 'https://github.com/opsmill/repo.git': ", None),
            ("Enter passphrase for key: ", None),
        ] {
            assert_eq!(parse_prompt(prompt), expected, "{prompt:?}");
        }
    }
}
