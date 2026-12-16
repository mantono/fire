use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::process::{Command, Output};
use std::thread;
use std::time::Duration;

fn request_status(response_status: u16, args: &[&str]) -> Output {
    let listener: TcpListener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address: std::net::SocketAddr = listener.local_addr().unwrap();
    let dir: tempfile::TempDir = tempfile::tempdir().unwrap();
    let request: std::path::PathBuf = dir.path().join("request.yml");
    std::fs::write(&request, format!("method: GET\nurl: http://{address}/\n")).unwrap();

    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut reader = BufReader::new(&stream);
        let mut line = String::new();
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
        }
        write!(
            stream,
            "HTTP/1.1 {response_status} Test\r\nContent-Length: 9\r\nConnection: close\r\n\r\ntest body"
        )
        .unwrap();
    });

    let output: Output = Command::new(env!("CARGO_BIN_EXE_fire"))
        .args(["--no-colors", "--timeout", "5"])
        .args(args)
        .arg(request)
        .output()
        .unwrap();
    let stdout: String = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(stdout.starts_with(&format!("HTTP/1.1 {response_status} ")), "{output:?}");
    assert!(stdout.contains("test body"), "{output:?}");
    output
}

#[test]
fn exact_status_match_succeeds_even_for_http_errors() {
    let output: Output = request_status(500, &["--expect", "500"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
}

#[test]
fn status_mismatch_fails_even_for_successful_http_response() {
    let output: Output = request_status(200, &["-x", "201"]);
    assert!(!output.status.success(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("201") && stderr.contains("200"), "{output:?}");
}

#[test]
fn status_mismatch_fails_when_actual_status_is_higher_than_expected() {
    let output: Output = request_status(500, &["--expect", "400"]);
    assert!(!output.status.success(), "{output:?}");
}

#[test]
fn without_expect_only_http_client_and_server_errors_fail() {
    for (status, success) in [
        (200, true),
        (399, true),
        (400, false),
        (500, false),
        (599, false),
    ] {
        let output: Output = request_status(status, &[]);
        assert_eq!(output.status.success(), success, "{output:?}");
    }
}

#[test]
fn invalid_expected_status_is_rejected_before_loading_the_request() {
    let dir: tempfile::TempDir = tempfile::tempdir().unwrap();
    let request: std::path::PathBuf = dir.path().join("missing.yml");
    for value in ["99", "600", "invalid"] {
        let output: Output = Command::new(env!("CARGO_BIN_EXE_fire"))
            .args(["--expect", value])
            .arg(&request)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("--expect") && stderr.contains(value), "{output:?}");
    }
}
