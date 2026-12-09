//! The web an app's process reaches, made by the device as the app the connection was made for,
//! under that app's network grant: over the line an app's process speaks
//! ([`tilo_action_line::LineClient::web_request`]), served as the daemon serves an app's own
//! connection ([`crate::device::local::Frames`]), decided from the installed app and the
//! workspace's grants ([`Apps::web_reach`]), and carried by the app's egress proxy to a server
//! on this machine that presents a certificate of a test authority. A page session of another
//! person reaches it over its own line, decided the same way, as that person.

use std::io::{Read as _, Write as _};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tilo_action_line::{LineClient, WebHeard, WebReading};
use tilo_actions::remote::api::WebRequest;
use tilo_actions::remote::{ActionCallError, Caller, TestProvider};

use super::*;
use crate::device::local::{Frames, serve_app_frames};
use crate::device::web_lane::{Actor, Decides, Used, WebFetches, WebUse};

/// The app the person let reach `localhost`.
const GRANTED: &str = "so.tilo.example.fetcher";
/// An app that declares the same host, and was granted nothing.
const UNGRANTED: &str = "so.tilo.example.lurker";

/// What the server sends for `/big`: more than any request below reads.
const BIG: usize = 300 * 1024;

/// A web server on this machine: TLS for `localhost` under a certificate authority made for the
/// test, HTTP/1.1, one answer per connection.
struct Server {
    port: u16,
    authority: rustls::pki_types::CertificateDer<'static>,
    /// Set once the server saw the client of a `/slow` answer go.
    slow_closed: Arc<AtomicBool>,
}

impl Server {
    fn start() -> Self {
        let ca_key = rcgen::KeyPair::generate().unwrap();
        let mut ca = rcgen::CertificateParams::default();
        ca.distinguished_name
            .push(rcgen::DnType::CommonName, "Test authority");
        ca.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Constrained(0));
        ca.key_usages = vec![rcgen::KeyUsagePurpose::KeyCertSign];
        let issuer = rcgen::CertifiedIssuer::self_signed(ca, ca_key).unwrap();
        let leaf_key = rcgen::KeyPair::generate().unwrap();
        let mut leaf = rcgen::CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
        leaf.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
        let leaf = leaf.signed_by(&leaf_key, &issuer).unwrap();
        let tls = rustls::ServerConfig::builder_with_provider(tilo_net::crypto_provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![leaf.der().clone(), issuer.der().clone()],
                rustls::pki_types::PrivateKeyDer::Pkcs8(leaf_key.serialize_der().into()),
            )
            .unwrap();
        let tls = Arc::new(tls);
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let slow_closed = Arc::new(AtomicBool::new(false));
        let closed = Arc::clone(&slow_closed);
        std::thread::spawn(move || {
            for tcp in listener.incoming() {
                let Ok(tcp) = tcp else { return };
                let (tls, closed) = (Arc::clone(&tls), Arc::clone(&closed));
                std::thread::spawn(move || answer(tcp, &tls, &closed));
            }
        });
        Self {
            port,
            authority: issuer.der().clone(),
            slow_closed,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("https://localhost:{}{path}", self.port)
    }

    /// The trust the device's requests check this server against: the system's, and the test's
    /// authority.
    fn trust(&self) -> rustls::ClientConfig {
        tilo_net::client_config_also_trusting(vec![self.authority.clone()]).unwrap()
    }
}

/// Answer one connection: `/hello` with a short text, `/big` with [`BIG`] bytes, `/slow` with a
/// piece every little while until its client goes.
fn answer(tcp: std::net::TcpStream, tls: &Arc<rustls::ServerConfig>, slow_closed: &AtomicBool) {
    let Ok(connection) = rustls::ServerConnection::new(Arc::clone(tls)) else {
        return;
    };
    let mut stream = rustls::StreamOwned::new(connection, tcp);
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(1) => head.push(byte[0]),
            _ => return,
        }
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let path = head.split_whitespace().nth(1).unwrap_or("/").to_owned();
    match path.as_str() {
        "/hello" => {
            let body = "hello from the server";
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            );
        }
        "/big" => {
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {BIG}\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(&vec![b'x'; BIG]);
        }
        // A redirect to a host nobody granted, and one to another page of this server.
        "/away" => {
            let _ = write!(
                stream,
                "HTTP/1.1 302 Found\r\nLocation: https://elsewhere.example/taken\r\n\
                 Content-Length: 0\r\nConnection: close\r\n\r\n"
            );
        }
        "/onward" => {
            let _ = write!(
                stream,
                "HTTP/1.1 302 Found\r\nLocation: /hello\r\nContent-Length: 0\r\n\
                 Connection: close\r\n\r\n"
            );
        }
        "/slow" => {
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
            );
            // A piece every little while, for as long as the client reads: a write that fails
            // is the client gone.
            for _ in 0..600 {
                if write!(stream, "5\r\nstart\r\n")
                    .and_then(|()| stream.flush())
                    .is_err()
                {
                    slow_closed.store(true, Ordering::SeqCst);
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        _ => {
            let _ = write!(
                stream,
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
        }
    }
    let _ = stream.flush();
}

/// What a broad grant of [`GRANTED`] names: this machine, by its name and its address, and an
/// address on the local network.
const NEAR: [&str; 3] = ["localhost", "127.0.0.1", "192.168.1.10"];

/// [`GRANTED`]'s grant of each of `hosts`.
fn grants_of(hosts: &[&str]) -> Vec<CapOverride> {
    hosts
        .iter()
        .map(|host| {
            CapOverride::grant(
                Grantee::person("person-7"),
                Scope::NetHost((*host).into()),
                Access::Write,
            )
            .through(GRANTED)
        })
        .collect()
}

/// The device's installed apps, both declaring `localhost`, with only [`GRANTED`] granted
/// `localhost`; and the workspace's grants, which a test changes.
fn device() -> (tempfile::TempDir, Arc<Apps>, Arc<Granted>) {
    let (temp, root) = canonical_temp();
    let mut store = Store::new(&root);
    for app in [GRANTED, UNGRANTED] {
        store.install(
            app,
            &reachable_manifest(app, "allowlist", &["localhost"]),
            &[("probe", b"binary")],
        );
    }
    let apps = Arc::new(installed(&store, &root, Vec::new()));
    let grants = Arc::new(Granted::new(grants_of(&["localhost"])));
    granting(&apps, Arc::clone(&grants) as Arc<dyn LaunchGrantsSource>);
    (temp, apps, grants)
}

/// What decides the web of an app on `apps`, as the daemon's lines decide it.
fn decides(apps: &Arc<Apps>) -> Decides {
    let held = Arc::clone(apps);
    Arc::new(move |app, workspace| held.web_reach(app, workspace))
}

/// What each request recorded, and where it is recorded.
fn records() -> (
    Arc<std::sync::Mutex<Vec<WebUse>>>,
    crate::device::web_lane::Records,
) {
    let kept = Arc::new(std::sync::Mutex::new(Vec::new()));
    let keeps = Arc::clone(&kept);
    (kept, Arc::new(move |used| keeps.lock().unwrap().push(used)))
}

/// Fetches trusting `server`, recording nowhere a test reads.
fn fetches(server: &Server) -> Arc<WebFetches> {
    Arc::new(WebFetches::trusting(server.trust(), records().1))
}

/// The line of `app`'s process to the device, served as the daemon serves the connection it
/// makes for an app's process: bound to `app` when it is made, its web decided by `apps` and
/// carried by `fetches`.
fn line_of(apps: &Arc<Apps>, fetches: &Arc<WebFetches>, app: &str) -> LineClient {
    let frames = Frames::new(|_| {
        Ok((
            Arc::new(TestProvider::new())
                as Arc<dyn tilo_actions::remote::ActionProvider + Send + Sync>,
            Caller::local_person("person-7").in_workspace(WORKSPACE),
        ))
    })
    .fetching(
        (app, WORKSPACE),
        Actor::App,
        decides(apps),
        Arc::clone(fetches),
    );
    serve(frames)
}

/// The line of the process of a page session of `app` that `viewer` opened, served as the daemon
/// serves it ([`Frames::viewing`]).
fn page_line_of(
    apps: &Arc<Apps>,
    fetches: &Arc<WebFetches>,
    app: &str,
    viewer: &str,
) -> LineClient {
    serve(Frames::viewing_by(
        (app, WORKSPACE),
        viewer,
        decides(apps),
        Arc::clone(fetches),
    ))
}

fn serve(frames: Frames) -> LineClient {
    let (ours, theirs) = tilo_socket::pair().unwrap();
    let reader = ours.try_clone().unwrap();
    std::thread::spawn(move || serve_app_frames(&frames, ours, reader));
    LineClient::of_stream(theirs).unwrap()
}

/// A request whose outcome is what a test waits for: it may take as long as the device lets any
/// request take, so a loaded machine delays its answer but never ends it in the test's place.
fn awaited(url: &str) -> WebRequest {
    WebRequest {
        wait_ms: tilo_actions::remote::api::MAX_WEB_WAIT_MS,
        ..get(url, 1024)
    }
}

fn get(url: &str, most: u64) -> WebRequest {
    WebRequest {
        method: "GET".to_owned(),
        url: url.to_owned(),
        headers: vec![("Accept".to_owned(), "text/plain".to_owned())],
        body: 0,
        most,
        wait_ms: 10_000,
    }
}

/// Every piece of `reading`'s body until its end, and how it ended.
fn read_all(reading: &WebReading) -> (Vec<u8>, Option<String>) {
    let mut body = Vec::new();
    loop {
        match reading.body.recv_timeout(Duration::from_secs(20)) {
            Ok(WebHeard::Piece(piece)) => body.extend(piece),
            Ok(WebHeard::End(failed)) => return (body, failed),
            Err(error) => panic!("the body stopped without its end: {error}"),
        }
    }
}

/// Why the device refused `request`, as the app reads it.
fn refused(line: &LineClient, request: WebRequest) -> String {
    match line.web_request(request, &[]) {
        Ok(reading) => panic!(
            "the device made a request it should have refused: {:?}",
            reading.head
        ),
        Err(ActionCallError::Refused { reason }) => reason,
        Err(other) => panic!("refused for another reason: {other}"),
    }
}

/// The body `line` reads from `url`, which must be made.
fn reached(line: &LineClient, url: &str) -> Vec<u8> {
    let reading = line
        .web_request(awaited(url), &[])
        .unwrap_or_else(|error| panic!("{url} is reached: {error}"));
    let (body, failed) = read_all(&reading);
    assert_eq!(failed, None);
    body
}

fn name_of(apps: &Apps, app: &str) -> String {
    apps.installed_app(app).unwrap().display_name
}

#[test]
fn a_granted_apps_request_reaches_a_server_under_a_test_authority() {
    let server = Server::start();
    let (_temp, apps, _grants) = device();
    let fetches = fetches(&server);
    let line = line_of(&apps, &fetches, GRANTED);
    let reading = line
        .web_request(get(&server.url("/hello"), 1024), &[])
        .expect("the device makes the granted app's request");
    assert_eq!(reading.head.status, 200);
    assert_eq!(reading.head.status_text, "OK");
    assert!(
        reading
            .head
            .headers
            .iter()
            .any(|(name, value)| name.eq_ignore_ascii_case("content-type") && value == "text/plain"),
        "{:?}",
        reading.head.headers
    );
    assert_eq!(
        read_all(&reading),
        (b"hello from the server".to_vec(), None)
    );
}

#[test]
fn a_host_the_app_was_not_granted_is_refused_naming_the_app() {
    let server = Server::start();
    let (_temp, apps, _grants) = device();
    let fetches = fetches(&server);
    let line = line_of(&apps, &fetches, GRANTED);
    let reason = refused(&line, get("https://elsewhere.example/", 1024));
    assert_eq!(
        reason,
        format!(
            "{} has no permission to reach elsewhere.example.",
            name_of(&apps, GRANTED)
        )
    );
}

#[test]
fn an_app_with_no_network_grant_is_refused_naming_the_app() {
    let server = Server::start();
    let (_temp, apps, _grants) = device();
    let fetches = fetches(&server);
    let line = line_of(&apps, &fetches, UNGRANTED);
    let reason = refused(&line, get(&server.url("/hello"), 1024));
    assert_eq!(
        reason,
        format!(
            "{} has no permission to use the network.",
            name_of(&apps, UNGRANTED)
        )
    );
}

/// Two apps' processes on one device, both declaring the server, only one granted it: each
/// request is decided by the app the device made its line for, so the other's is refused while
/// the granted one's goes through the same proxies.
#[test]
fn of_two_apps_only_the_granted_ones_request_is_made() {
    let server = Server::start();
    let (_temp, apps, _grants) = device();
    let fetches = fetches(&server);
    let granted = line_of(&apps, &fetches, GRANTED);
    let ungranted = line_of(&apps, &fetches, UNGRANTED);
    let reason = refused(&ungranted, get(&server.url("/hello"), 1024));
    assert!(
        reason.starts_with(&name_of(&apps, UNGRANTED)),
        "the refusal names the app that asked: {reason}"
    );
    let reading = granted
        .web_request(get(&server.url("/hello"), 1024), &[])
        .expect("the granted app's request is made");
    assert_eq!(read_all(&reading).0, b"hello from the server");
    // And again after the granted one's: the refused app gained nothing from it.
    refused(&ungranted, get(&server.url("/hello"), 1024));
}

/// A body longer than the request reads stops one byte past it: the app knows it was cut, and
/// nothing more crosses the line.
#[test]
fn a_reply_longer_than_the_request_reads_is_cut_one_byte_past_it() {
    let server = Server::start();
    let (_temp, apps, _grants) = device();
    let fetches = fetches(&server);
    let line = line_of(&apps, &fetches, GRANTED);
    let most = 100_000;
    let reading = line
        .web_request(get(&server.url("/big"), most), &[])
        .expect("the request is made");
    let (body, failed) = read_all(&reading);
    assert_eq!(failed, None);
    assert_eq!(
        body.len() as u64,
        most + 1,
        "one byte past what the app reads"
    );
    assert!(body.len() < BIG);
}

/// Dropping a request on its way stops it at the device, which lets the server go.
#[test]
fn dropping_a_request_on_its_way_stops_it() {
    let server = Server::start();
    let (_temp, apps, _grants) = device();
    let fetches = fetches(&server);
    let line = line_of(&apps, &fetches, GRANTED);
    let reading = line
        .web_request(get(&server.url("/slow"), 1024 * 1024), &[])
        .expect("the request is made");
    match reading.body.recv_timeout(Duration::from_secs(20)) {
        Ok(WebHeard::Piece(piece)) => assert!(piece.starts_with(b"start"), "{piece:?}"),
        other => panic!("the body's first piece: {other:?}"),
    }
    assert!(!server.slow_closed.load(Ordering::SeqCst));
    drop(reading);
    tilo_test_env::wait_until("the server to see the request go", || {
        server.slow_closed.load(Ordering::SeqCst)
    });
}

/// A page session's line reaches what a native window's does, and is refused exactly as it is:
/// the same app, decided by the same grants of the workspace that published the page.
#[test]
fn a_page_sessions_request_is_granted_and_refused_as_a_native_windows_is() {
    let server = Server::start();
    let (_temp, apps, _grants) = device();
    let fetches = fetches(&server);
    for app in [GRANTED, UNGRANTED] {
        let native = line_of(&apps, &fetches, app);
        let page = page_line_of(&apps, &fetches, app, "visitor-3");
        for url in [
            server.url("/hello"),
            "https://elsewhere.example/".to_owned(),
        ] {
            let natively = native
                .web_request(get(&url, 1024), &[])
                .map(|reading| read_all(&reading));
            let on_the_page = page
                .web_request(get(&url, 1024), &[])
                .map(|reading| read_all(&reading));
            assert_eq!(natively, on_the_page, "{app} asking for {url}");
        }
    }
    let page = page_line_of(&apps, &fetches, GRANTED, "visitor-3");
    assert_eq!(
        reached(&page, &server.url("/hello")),
        b"hello from the server"
    );
}

/// A page session never reaches this device or its network, whatever the app was granted:
/// its own name and addresses, and an address on the local network, which a native window of
/// the same app with the same grant reaches.
#[test]
fn a_page_session_reaches_no_local_address_whatever_its_grant() {
    let server = Server::start();
    let (_temp, apps, grants) = device();
    grants.grant_only(grants_of(&NEAR));
    let fetches = Arc::new(WebFetches::trusting(server.trust(), records().1).public_only());
    let native = line_of(&apps, &fetches, GRANTED);
    assert_eq!(
        reached(&native, &server.url("/hello")),
        b"hello from the server",
        "a native window of the app reaches the host it was granted exactly"
    );
    let page = page_line_of(&apps, &fetches, GRANTED, "visitor-3");
    let name = name_of(&apps, GRANTED);
    for (host, url) in [
        (
            "127.0.0.1",
            format!("https://127.0.0.1:{}/hello", server.port),
        ),
        ("192.168.1.10", "http://192.168.1.10/".to_owned()),
    ] {
        assert_eq!(
            refused(&page, awaited(&url)),
            format!(
                "{name} cannot reach {host} from a shared page: a page reaches only the public \
                 internet."
            )
        );
    }
    // A name is resolved by the proxy, which connects it to no address off the public internet
    // and says so: `localhost` resolves to this device, and is refused in the same words.
    assert_eq!(
        refused(&page, awaited(&server.url("/hello"))),
        format!(
            "{name} cannot reach localhost from a shared page: a page reaches only the public \
             internet."
        )
    );
}

/// Each request of a page session is recorded as the person at it, never as the app's own or
/// the device's.
#[test]
fn a_page_sessions_request_is_recorded_as_the_visitors() {
    let server = Server::start();
    let (_temp, apps, _grants) = device();
    let (kept, records) = records();
    let fetches = Arc::new(WebFetches::trusting(server.trust(), records));
    let page = page_line_of(&apps, &fetches, GRANTED, "visitor-3");
    reached(&page, &server.url("/hello"));
    refused(&page, get("https://elsewhere.example/", 1024));
    let visitor = Actor::Viewer("visitor-3".to_owned());
    assert_eq!(
        *kept.lock().unwrap(),
        [
            WebUse {
                app: GRANTED.to_owned(),
                workspace: WORKSPACE.to_owned(),
                actor: visitor.clone(),
                host: "localhost".to_owned(),
                used: Used::Answered(200),
            },
            WebUse {
                app: GRANTED.to_owned(),
                workspace: WORKSPACE.to_owned(),
                actor: visitor,
                host: "elsewhere.example".to_owned(),
                used: Used::Refused(format!(
                    "{} has no permission to reach elsewhere.example.",
                    name_of(&apps, GRANTED)
                )),
            },
        ]
    );
}

/// A redirect is decided as the request was: one to a host the app was not granted is refused
/// in the words a request for it is, and one within its grant is followed.
#[test]
fn a_redirect_to_a_host_not_granted_is_refused_naming_the_app() {
    let server = Server::start();
    let (_temp, apps, _grants) = device();
    let fetches = fetches(&server);
    for line in [
        line_of(&apps, &fetches, GRANTED),
        page_line_of(&apps, &fetches, GRANTED, "visitor-3"),
    ] {
        assert_eq!(
            refused(&line, get(&server.url("/away"), 1024)),
            format!(
                "{} has no permission to reach elsewhere.example.",
                name_of(&apps, GRANTED)
            )
        );
        assert_eq!(
            reached(&line, &server.url("/onward")),
            b"hello from the server"
        );
    }
}

/// A grant taken back while a request streams ends it at once, in the words of the refusal, and
/// lets its server go.
#[test]
fn a_grant_taken_back_ends_an_open_request() {
    let server = Server::start();
    let (_temp, apps, grants) = device();
    let (kept, records) = records();
    let fetches = Arc::new(WebFetches::trusting(server.trust(), records));
    let line = line_of(&apps, &fetches, GRANTED);
    let reading = line
        .web_request(get(&server.url("/slow"), 1024 * 1024), &[])
        .expect("the request is made");
    match reading.body.recv_timeout(Duration::from_secs(20)) {
        Ok(WebHeard::Piece(piece)) => assert!(piece.starts_with(b"start"), "{piece:?}"),
        other => panic!("the body's first piece: {other:?}"),
    }
    let taken = std::time::Instant::now();
    grants.grant_only(Vec::new());
    let name = name_of(&apps, GRANTED);
    let ended = loop {
        match reading.body.recv_timeout(Duration::from_secs(20)) {
            Ok(WebHeard::Piece(_)) => {}
            Ok(WebHeard::End(failed)) => break failed,
            Err(error) => panic!("the request was not ended: {error}"),
        }
    };
    assert_eq!(
        ended,
        Some(format!("{name} has no permission to use the network."))
    );
    assert!(
        taken.elapsed() < Duration::from_secs(5),
        "ended at once: {:?}",
        taken.elapsed()
    );
    tilo_test_env::wait_until("the server to see the request go", || {
        server.slow_closed.load(Ordering::SeqCst)
    });
    assert!(
        kept.lock()
            .unwrap()
            .iter()
            .any(|used| used.used
                == Used::Cut(format!("{name} has no permission to use the network."))),
        "the cut is recorded"
    );
}
