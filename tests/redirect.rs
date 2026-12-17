use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Command, Output};
use std::thread::{self, JoinHandle};
use std::time::Duration;

type Requests = Vec<(String, String)>;

fn serve(
    respond: impl Fn(&str) -> (&'static str, Option<String>, &'static str) + Send + 'static,
) -> (SocketAddr, JoinHandle<Requests>) {
    let listener: TcpListener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address: SocketAddr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let mut requests: Requests = Vec::new();
        for stream in listener.incoming() {
            let mut stream: TcpStream = stream.unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap() == 0 {
                break; // The connection that stops the server sends no request.
            }
            let path: String = line.split_whitespace().nth(1).unwrap().to_string();
            let mut host: Option<String> = None;
            loop {
                line.clear();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':') {
                    if name.eq_ignore_ascii_case("host") {
                        host = Some(value.trim().to_string());
                    }
                }
            }
            let (status, location, body) = respond(&path);
            requests.push((path, host.expect("request has a Host header")));
            write!(stream, "HTTP/1.1 {status}\r\n").unwrap();
            if let Some(location) = location {
                write!(stream, "Location: {location}\r\n").unwrap();
            }
            write!(stream, "Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                .unwrap();
        }
        requests
    });
    (address, server)
}

fn received(address: SocketAddr, server: JoinHandle<Requests>) -> Requests {
    drop(TcpStream::connect(address).unwrap());
    server.join().unwrap()
}

fn fire(address: SocketAddr, args: &[&str], host: Option<&str>) -> Output {
    let dir: tempfile::TempDir = tempfile::tempdir().unwrap();
    let request: std::path::PathBuf = dir.path().join("request.yml");
    let headers: String =
        host.map_or_else(String::new, |host| format!("headers:\n  host: {host}\n"));
    std::fs::write(&request, format!("method: GET\nurl: http://{address}/start\n{headers}"))
        .unwrap();

    Command::new(env!("CARGO_BIN_EXE_fire"))
        .args(["--no-colors", "--timeout", "5"])
        .args(args)
        .arg(request)
        .output()
        .unwrap()
}

fn run(args: &[&str]) -> (Output, Vec<String>) {
    let (address, server) = serve(|path| match path {
        "/start" => ("302 Found", Some("middle".into()), "first response"),
        "/middle" => ("307 Temporary Redirect", Some("/end".into()), "second response"),
        "/end" => ("200 OK", None, "final response"),
        _ => panic!("Unexpected request: {path}"),
    });
    let output: Output = fire(address, args, None);
    let paths: Vec<String> = received(address, server).into_iter().map(|(path, _)| path).collect();
    (output, paths)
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

#[test]
fn same_origin_redirect_preserves_an_explicit_host() {
    let (address, server) = serve(|path| match path {
        "/start" => ("302 Found", Some("/end".into()), "first response"),
        "/end" => ("200 OK", None, "final response"),
        _ => panic!("Unexpected request: {path}"),
    });
    let host: &str = "staging.example.test";
    let output: Output = fire(address, &["-R", "1"], Some(host));
    let requests: Requests = received(address, server);

    assert_response(output, 200, "final response");
    assert_eq!(
        requests,
        [
            ("/start".to_string(), host.to_string()),
            ("/end".to_string(), host.to_string())
        ]
    );
}

#[test]
fn redirect_to_a_different_port_uses_the_destination_host() {
    let (destination, destination_server) = serve(|_| ("200 OK", None, "final response"));
    let (source, source_server) =
        serve(move |_| ("302 Found", Some(format!("http://{destination}/end")), "first response"));
    let host: &str = "staging.example.test";
    let output: Output = fire(source, &["-R", "1"], Some(host));
    let first: Requests = received(source, source_server);
    let second: Requests = received(destination, destination_server);

    assert_response(output, 200, "final response");
    assert_eq!(first, [("/start".to_string(), host.to_string())]);
    assert_eq!(second, [("/end".to_string(), destination.to_string())]);
}
