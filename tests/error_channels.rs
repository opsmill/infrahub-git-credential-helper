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

/// Send `reply` to every connection.
fn serve(reply: String) -> std::net::SocketAddr {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            stream.write_all(reply.as_bytes()).unwrap();
            // A close before the end of the request can drop the reply.
            std::io::copy(&mut stream, &mut std::io::sink()).ok();
        }
    });
    address
}

#[test]
fn credential_goes_to_stdout() {
    let body = r#"{"data": {"CoreGenericRepository": {"edges": [{"node": {
        "__typename": "CoreRepository", "id": "repo-1",
        "credential": {"node": {
            "__typename": "CorePasswordCredential", "id": "cred-1",
            "username": {"value": "myuser"}, "password": {"value": "mypass"}
        }}
    }}]}}}"#;
    let server = serve(format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    ));
    let config = std::env::temp_dir().join(format!("infrahub-test-{}.toml", std::process::id()));
    let toml = format!("[main]\ninternal_address = \"http://{server}\"\n");
    std::fs::write(&config, toml).unwrap();

    let credential = env!("CARGO_BIN_EXE_infrahub-git-credential");
    let askpass = env!("CARGO_BIN_EXE_infrahub-git-askpass");
    for (bin, args, expected) in [
        (
            credential,
            &["get", "protocol=https\nhost=x\npath=repo"][..],
            "username=myuser\npassword=mypass\n",
        ),
        (askpass, &["Username for 'https://x/repo': "], "myuser\n"),
        (askpass, &["Password for 'https://me@x/repo': "], "mypass\n"),
    ] {
        let mut helper = Command::new(bin);
        helper
            .args(args)
            .env_clear()
            .env("INFRAHUB_CONFIG", &config);
        let output = helper.output().unwrap();
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{output:?}"
        );
    }
    std::fs::remove_file(&config).ok();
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
fn credential_prints_retries_to_stderr() {
    let server = serve("HTTP/1.1 429 Too Many Requests\r\nRetry-After: 0\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string());

    let mut helper = Command::new(env!("CARGO_BIN_EXE_infrahub-git-credential"));
    helper
        .args(["get", "protocol=https\nhost=x\npath=repo"])
        .env_clear();
    let lines: String = (1..=10)
        .map(|n| {
            format!("Rate limited (HTTP 429) on http://{server}/graphql/main, retry {n} in 0.00s\n")
        })
        .collect();
    for user_info in ["bob:p@ss", "token"] {
        let address = format!("http://{user_info}@{server}");
        helper.env("INFRAHUB_INTERNAL_ADDRESS", address);
        let output = helper.output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert_eq!(output.stdout, b"http status: 429\n", "{output:?}");
        assert_eq!(String::from_utf8_lossy(&output.stderr), lines);
    }

    // The helper continues when nobody reads stderr.
    let (_, unread) = std::io::pipe().unwrap();
    let output = helper.stderr(unread).output().unwrap();
    assert_eq!(output.stdout, b"http status: 429\n", "{output:?}");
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
