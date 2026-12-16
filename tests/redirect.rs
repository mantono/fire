use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Command, Output};
use std::thread;
use std::time::Duration;

fn run(args: &[&str]) -> (Output, Vec<String>) {
    let listener: TcpListener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address: SocketAddr = listener.local_addr().unwrap();
    let dir: tempfile::TempDir = tempfile::tempdir().unwrap();
    let request: std::path::PathBuf = dir.path().join("request.yml");
    std::fs::write(&request, format!("method: GET\nurl: http://{address}/start\n")).unwrap();

    let server = thread::spawn(move || {
        let mut requests: Vec<String> = Vec::new();
        for stream in listener.incoming() {
            let mut stream: TcpStream = stream.unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap() == 0 {
                break; // The connection that stops the server sends no request.
            }
            let path: String = line.split_whitespace().nth(1).unwrap().to_string();
            let (status, location, body): (&str, &str, &str) = match path.as_str() {
                "/start" => ("302 Found", "Location: middle\r\n", "first response"),
                "/middle" => ("307 Temporary Redirect", "Location: /end\r\n", "second response"),
                "/end" => ("200 OK", "", "final response"),
                _ => panic!("Unexpected request: {line}"),
            };
            requests.push(path);
            loop {
                line.clear();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
            }
            write!(
                stream,
                "HTTP/1.1 {status}\r\n{location}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
        requests
    });

    let output: Output = Command::new(env!("CARGO_BIN_EXE_fire"))
        .args(["--no-colors", "--timeout", "5"])
        .args(args)
        .arg(request)
        .output()
        .unwrap();
    drop(TcpStream::connect(address).unwrap());
    (output, server.join().unwrap())
}

fn assert_response(output: Output, status: u16, body: &str) {
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.starts_with(&format!("HTTP/1.1 {status} ")), "{output:?}");
    assert!(stdout.ends_with(&format!("{body}\n")), "{output:?}");
}

#[test]
fn default_displays_the_first_response_without_following() {
    let (output, requests) = run(&[]);
    assert_response(output, 302, "first response");
    assert_eq!(requests, ["/start"]);
}

#[test]
fn zero_displays_the_first_response_without_following() {
    let (output, requests) = run(&["--redirect", "0"]);
    assert_response(output, 302, "first response");
    assert_eq!(requests, ["/start"]);
}

#[test]
fn reaching_the_limit_displays_the_last_redirect_response() {
    let (output, requests) = run(&["-R", "1", "--expect", "307"]);
    assert_response(output, 307, "second response");
    assert_eq!(requests, ["/start", "/middle"]);
}

#[test]
fn following_two_redirects_displays_the_final_response() {
    let (output, requests) = run(&["--redirect", "2", "--expect", "200"]);
    assert_response(output, 200, "final response");
    assert_eq!(requests, ["/start", "/middle", "/end"]);
}

#[test]
fn stops_at_the_final_response_when_redirects_remain() {
    let (output, requests) = run(&["-R", &usize::MAX.to_string()]);
    assert_response(output, 200, "final response");
    assert_eq!(requests, ["/start", "/middle", "/end"]);
}
