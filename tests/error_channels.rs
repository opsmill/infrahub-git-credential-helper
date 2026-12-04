// Each binary prints its errors on the same channel as the Python helper. See dev/COMPATIBILITY.md.

use std::process::{Command, Output, Stdio};

fn run(bin: &str, args: &[&str]) -> Output {
    Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn credential_prints_errors_to_stdout() {
    let output = run(
        env!("CARGO_BIN_EXE_infrahub-git-credential"),
        &["get", "protocol=https\nhost=x"],
    );
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("usehttppath"), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
}

#[test]
fn askpass_prints_errors_to_stderr() {
    let output = run(
        env!("CARGO_BIN_EXE_infrahub-git-askpass"),
        &["Enter passphrase"],
    );
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.starts_with("Unable to identify the request type"),
        "{output:?}"
    );
    assert!(output.stdout.is_empty(), "{output:?}");
}
