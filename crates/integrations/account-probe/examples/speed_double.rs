//! A stand-in for the server a speed test measures against: the endpoints Cloudflare's test
//! answers on, over TLS, at whatever names it is given.
//!
//! ```text
//! speed_double --name NAME [--name NAME ..] --https ADDRESS --write-certificate FILE [--get-once JSON]
//! ```
//!
//! It answers `GET /__down?bytes=N` with N bytes and says the location it stands for in
//! `cf-meta-colo`, and `POST /__up` with what it read, which is what the speed test's ping,
//! download and upload stages ask. A walk maps the server's own name to this machine and adds
//! the certificate it writes to the trust bundle of the stack that is rehearsed, so the app
//! reaches it as it reaches the real one. The numbers it makes are loopback's, and they belong
//! to a rehearsal, never to a measurement of anybody's connection.
//!
//! With `--get-once` the same TLS listener serves a walk's JSON replies keyed by path instead.
//! Each is available just once. A later request gets HTTP 503 so reopening an app has to show
//! what it kept.
//!
//! It prints where it serves as `mail_stand_in` does, then one JSON document:
//! `{"https", "colo"}`.

#[path = "../src/stand_in.rs"]
#[allow(
    dead_code,
    reason = "the program serves; what a test reads of a mailbox is not read here"
)]
mod stand_in;

use std::convert::Infallible;
use std::io::{BufRead, BufReader, Read as _, Write as _};
use std::net::TcpListener;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

const USAGE: &str = "usage: speed_double --name NAME [--name NAME ..] --https ADDRESS \
     --write-certificate FILE [--get-once JSON]";

type Replies = Mutex<serde_json::Map<String, serde_json::Value>>;

/// The location the stand-in says it answers from, as Cloudflare's header names it.
const COLO: &str = "FRA";

/// The most a reply carries, and the most an upload is read to: the walk's test asks for a few
/// million bytes, and nothing here should be made to hold a connection open for more.
const MOST_BYTES: u64 = 64 * 1024 * 1024;

fn main() -> ExitCode {
    match stood_in() {
        Ok(never) => match never {},
        Err(why) => {
            eprintln!("speed double: {why}\n{USAGE}");
            ExitCode::FAILURE
        }
    }
}

/// Listen as the arguments say, and answer until the program is ended.
fn stood_in() -> Result<Infallible, String> {
    let mut https = "127.0.0.1:443".to_owned();
    let mut names = Vec::new();
    let mut replies = None;
    let mut certificate_file = None;
    let mut said = std::env::args().skip(1);
    while let Some(flag) = said.next() {
        let value = said.next().ok_or_else(|| format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--https" => https = value,
            "--name" => names.push(value),
            "--get-once" => {
                let bodies =
                    serde_json::from_str(&value).map_err(|why| format!("replies: {why}"))?;
                replies = Some(Arc::new(Mutex::new(bodies)));
            }
            "--write-certificate" => certificate_file = Some(value),
            _ => return Err(format!("unknown argument {flag}")),
        }
    }
    let certificate_file =
        certificate_file.ok_or_else(|| "--write-certificate is needed".to_owned())?;
    if names.is_empty() {
        return Err("--name is needed: a name the certificate is for".to_owned());
    }
    let (certificate, tls) = stand_in::tls_for(names)?;
    std::fs::write(&certificate_file, stand_in::pem(&certificate))
        .map_err(|error| format!("cannot write {certificate_file}: {error}"))?;
    let listener =
        TcpListener::bind(&https).map_err(|error| format!("cannot listen on {https}: {error}"))?;
    let at = listener
        .local_addr()
        .map_err(|error| format!("cannot read where {https} listens: {error}"))?;
    println!("speed double: HTTPS at {at} ({COLO})");
    println!(
        "{}",
        serde_json::json!({ "https": at.to_string(), "colo": COLO })
    );
    for tcp in listener.incoming().flatten() {
        let tls = Arc::clone(&tls);
        let replies = replies.clone();
        std::thread::spawn(move || answered(tcp, &tls, replies.as_deref()));
    }
    loop {
        std::thread::park();
    }
}

/// One https connection: read the request's head, answer what the test asks, and close.
fn answered(tcp: std::net::TcpStream, tls: &Arc<rustls::ServerConfig>, replies: Option<&Replies>) {
    let Ok(connection) = rustls::ServerConnection::new(Arc::clone(tls)) else {
        return;
    };
    let mut stream = rustls::StreamOwned::new(connection, tcp);
    // The first TLS read can contain both the headers and the start of the upload.
    let mut request = BufReader::new(&mut stream);
    let Some(head) = request_head(&mut request) else {
        return;
    };
    let mut line = head.lines().next().unwrap_or_default().split_whitespace();
    let (method, target) = (
        line.next().unwrap_or_default(),
        line.next().unwrap_or_default(),
    );
    if let Some(replies) = replies {
        let path = target.split('?').next().unwrap_or_default();
        let body = if method == "GET" {
            let Ok(mut available) = replies.lock() else {
                return;
            };
            available.remove(path)
        } else {
            None
        };
        let status = if body.is_some() { 200 } else { 503 };
        println!("{method} {path} {status}");
        let body = body.unwrap_or_default().to_string();
        respond(&mut stream, status, "application/json", body.as_bytes(), 0);
        return;
    }
    let length = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<u64>().ok())
                .flatten()
        })
        .unwrap_or(0);
    if method == "POST" && target.starts_with("/__up") {
        // The upload's bytes are read and dropped: what the stand-in keeps is the fact that they
        // arrived, and only what the test sent.
        let mut left = length.min(MOST_BYTES);
        let mut buffer = vec![0_u8; (left.min(64 * 1024)) as usize];
        while left > 0 {
            let read = usize::try_from(left.min(buffer.len() as u64)).unwrap_or(0);
            match request.read(buffer.get_mut(..read).unwrap_or_default()) {
                Ok(0) | Err(_) => return,
                Ok(read) => left = left.saturating_sub(read as u64),
            }
        }
        respond(
            &mut stream,
            200,
            "application/json",
            &b"{\"ok\":true}"[..],
            0,
        );
        return;
    }
    if method == "GET" && target.starts_with("/__down") {
        let bytes = target
            .split_once("bytes=")
            .and_then(|(_, said)| said.split('&').next())
            .and_then(|said| said.parse::<u64>().ok())
            .unwrap_or(0)
            .min(MOST_BYTES);
        respond(&mut stream, 200, "application/octet-stream", &[], bytes);
        return;
    }
    respond(
        &mut stream,
        200,
        "text/plain; charset=utf-8",
        b"speed double",
        0,
    );
}

/// The request's head up to its empty line, read whole or not at all.
fn request_head(request: &mut impl BufRead) -> Option<String> {
    let mut head = Vec::new();
    let mut limited = request.take(16 * 1024);
    while limited.read_until(b'\n', &mut head).ok()? != 0 {
        if head.ends_with(b"\r\n\r\n") {
            return Some(String::from_utf8_lossy(&head).into_owned());
        }
    }
    None
}

/// Answer with `body`, then `zeros` bytes of it: what a download is, without holding them.
fn respond(
    stream: &mut rustls::StreamOwned<rustls::ServerConnection, std::net::TcpStream>,
    status: u16,
    content_type: &str,
    body: &[u8],
    zeros: u64,
) {
    let length = (body.len() as u64).saturating_add(zeros);
    let reason = if status == 503 {
        "Service Unavailable"
    } else {
        "OK"
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\n\
cf-meta-colo: {COLO}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    // In pieces the stack hands over, never one allocation the whole reply's size.
    let piece = vec![0_u8; 64 * 1024];
    let mut left = zeros;
    while left > 0 {
        let write = usize::try_from(left.min(piece.len() as u64)).unwrap_or(0);
        if stream
            .write_all(piece.get(..write).unwrap_or_default())
            .is_err()
        {
            return;
        }
        left = left.saturating_sub(write as u64);
    }
    let _ = stream.flush();
}

#[test]
fn upload_bytes_arriving_with_the_headers_are_still_readable() {
    let bytes = b"POST /__up HTTP/1.1\r\nContent-Length: 4\r\n\r\n\x00\xff\r\n";
    let mut request = BufReader::new(bytes.as_slice());
    assert!(request_head(&mut request).is_some());
    let mut body = [0; 4];
    request.read_exact(&mut body).unwrap();
    assert_eq!(&body, b"\x00\xff\r\n");
}
