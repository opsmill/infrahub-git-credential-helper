// Each binary writes on the same channels as the Python helper, and `store` and `erase` write
// nothing. See dev/COMPATIBILITY.md.

use std::io::Write;
use std::process::{Command, Output, Stdio};

fn run(bin: &str, args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The binary can exit before it reads stdin, and then the write fails.
    let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
    child.wait_with_output().unwrap()
}

#[test]
fn credential_prints_errors_to_stdout() {
    let output = run(
        env!("CARGO_BIN_EXE_infrahub-git-credential"),
        &["get", "protocol=https\nhost=x"],
        "",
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
        "",
    );
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.starts_with("Unable to identify the request type"),
        "{output:?}"
    );
    assert!(output.stdout.is_empty(), "{output:?}");
}

#[test]
fn store_and_erase_print_nothing() {
    let input = "protocol=https\nhost=github.com\npath=opsmill/repo.git\nusername=u";
    for action in ["store", "erase"] {
        // Git sends the input on stdin. The Python tests send it as an argument.
        for (args, stdin) in [(vec![action, input], ""), (vec![action], input)] {
            let output = run(env!("CARGO_BIN_EXE_infrahub-git-credential"), &args, stdin);
            assert_eq!(output.status.code(), Some(0), "{args:?} {output:?}");
            assert!(output.stdout.is_empty(), "{args:?} {output:?}");
            assert!(output.stderr.is_empty(), "{args:?} {output:?}");
        }
    }
}
