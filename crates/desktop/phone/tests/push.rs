//! A phone is told what its person's assistant tells them, while it runs and while it is closed.
//!
//! The phone signs in with a ticket another of the person's devices printed, and hands its host the
//! web push endpoint a `UnifiedPush` distributor gave it, with a key of its own. While it runs, its
//! daemon reads the person's log through the same action every device of theirs reads it by, and
//! each thing that waits becomes a notification on the phone; answering one elsewhere takes it
//! away. With the daemon stopped, the host's teller pushes to that endpoint through the sender it
//! pushes to browsers with, and the phone's own key opens what arrives: the notification, its
//! buttons and the link its body opens.
//!
//! The push service here is on this machine, and the sender is told to trust its certificate:
//! nothing else reaches an address of its own network, and the phone's address is an `https` one.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "in a test these are the assertion, not a hazard"
)]

// The server admits the phone's records through an Automerge worker: this binary is that
// worker, as the server host's own is.
tilo_automerge_isolate::test_worker!();

mod server;
mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use server::{Joined, Server};
use tilo_app_host::agents::telling::{Pace, Teller};
use tilo_person_services::ToTell;
use tilo_person_services::person_telling::{self, Kind, Offered, OfferedTarget};
use tilo_phone::notifications::Notices;
use tilo_phone::unified_push::{Key, Push, link_named, tag_named};
use tilo_phone::widget::Snapshot;

/// The push service on this machine: TLS with a certificate of its own, which the sender is told
/// to trust, and every body it is handed kept.
struct PushService {
    port: u16,
    /// The DER of the certificate it answers with.
    certificate: Vec<u8>,
    bodies: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl PushService {
    fn start(runtime: &tokio::runtime::Runtime) -> Self {
        let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
        let certificate = certified.cert.der().to_vec();
        let key =
            rustls::pki_types::PrivatePkcs8KeyDer::from(certified.signing_key.serialize_der());
        let config = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(vec![certified.cert.der().clone()], key.into())
            .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
        let listener = runtime
            .block_on(tokio::net::TcpListener::bind(("127.0.0.1", 0)))
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let bodies: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
        let kept = Arc::clone(&bodies);
        runtime.spawn(async move {
            while let Ok((connection, _)) = listener.accept().await {
                let acceptor = acceptor.clone();
                let kept = Arc::clone(&kept);
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
                    let Ok(mut stream) = acceptor.accept(connection).await else {
                        return;
                    };
                    let mut request = Vec::new();
                    let mut chunk = [0u8; 4096];
                    // The body is one record, encrypted: read the head, then its length.
                    let (head, mut body) = loop {
                        if let Some(end) =
                            request.windows(4).position(|window| window == b"\r\n\r\n")
                        {
                            let (head, rest) = request.split_at(end);
                            let body = rest.strip_prefix(b"\r\n\r\n").unwrap_or_default();
                            break (head.to_vec(), body.to_vec());
                        }
                        let Ok(read) = stream.read(&mut chunk).await else {
                            return;
                        };
                        if read == 0 {
                            return;
                        }
                        request.extend_from_slice(chunk.get(..read).unwrap_or_default());
                    };
                    let length: usize = String::from_utf8_lossy(&head)
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse().ok())
                                .flatten()
                        })
                        .unwrap_or_default();
                    while body.len() < length {
                        let Ok(read) = stream.read(&mut chunk).await else {
                            return;
                        };
                        if read == 0 {
                            break;
                        }
                        body.extend_from_slice(chunk.get(..read).unwrap_or_default());
                    }
                    kept.lock().unwrap().push(body);
                    let _ = stream
                        .write_all(b"HTTP/1.1 201 Created\r\ncontent-length: 0\r\n\r\n")
                        .await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        Self {
            port,
            certificate,
            bodies,
        }
    }

    fn endpoint(&self, device: &str) -> String {
        format!("https://localhost:{}/push/{device}", self.port)
    }

    fn bodies(&self) -> Vec<Vec<u8>> {
        self.bodies.lock().unwrap().clone()
    }

    /// The push the service was handed last.
    fn last(&self) -> Vec<u8> {
        self.bodies()
            .pop()
            .expect("the push service was handed a push")
    }
}

/// The things a test tells the person, in their own words.
fn to_tell(words: &str, title: &str) -> ToTell {
    ToTell {
        kind: Kind::Question,
        words: words.to_owned(),
        title: title.to_owned(),
        ..ToTell::default()
    }
}

fn told_with_button(words: &str, title: &str) -> ToTell {
    ToTell {
        actions: vec![Offered {
            id: "decline".into(),
            label: "Not now".into(),
            target: OfferedTarget {
                app: "so.tilo.chat".into(),
                record: "issue/1".into(),
                resource: "issue".into(),
                action: "decline".into(),
            },
            ..Offered::default()
        }],
        ..to_tell(words, title)
    }
}

#[test]
fn a_phone_is_told_what_waits_while_it_runs_and_through_its_push_endpoint_while_it_is_closed() {
    let (_home, server) = server::for_phone();
    let person = server.person.verifying_key().to_bytes();
    let push = PushService::start(&server.runtime);
    let Joined {
        laptop: _laptop,
        phone,
        ..
    } = server::joined(&server);

    // The phone's own key, kept in its files, is what it hands its host and what opens its pushes.
    let data = tilo_paths::data_dir().expect("the phone's data directory");
    let key = Key::load_or_create(&data).expect("the phone's push key");
    let (p256dh, auth) = key.handed_over();

    // A phone no distributor reaches is still told: its reading of the log shows what waits.
    told_while_it_runs(&server, &phone, &person);

    // What no address is: one naming another device, and one that is no `https` endpoint.
    let actions = phone.person_actions().expect("the phone's daemon runs");
    let endpoint = push.endpoint("pixel");
    let named = serde_json::json!({
        "kind": "web-push",
        "endpoint": endpoint,
        "key": { "p256dh": p256dh, "auth": auth },
        "device": "aa".repeat(32),
    });
    let refused = actions.person_action(
        &server.workspace,
        person_telling::PROVIDER,
        tilo_person_services::push_addresses::RESOURCE,
        tilo_person_services::push_addresses::REGISTER,
        named.as_object().cloned().unwrap(),
    );
    assert!(
        refused.is_err(),
        "an address naming another device was kept: {refused:?}"
    );
    let plain = actions.register_web_push_address(
        &server.workspace,
        &format!("http://localhost:{}/push/pixel", push.port),
        &p256dh,
        &auth,
    );
    assert!(plain.is_err(), "an address of no https was kept: {plain:?}");

    // The phone hands its host an endpoint; killed, what waits is pushed there with its buttons,
    // and opening the app shows the same notice, not a second.
    actions
        .register_web_push_address(&server.workspace, &endpoint, &p256dh, &auth)
        .expect("the host keeps where the phone is reached");
    let auth = key.auth_bytes().expect("the phone's push auth secret");
    pushed_while_it_is_closed(&server, phone, &push, &data, &key, &person, &auth);
}

/// While the app runs, its reading of the person's log shows each thing that waits, with the words
/// and buttons a push shows, and opening the app again shows the one notice.
fn told_while_it_runs(
    server: &Server,
    phone: &tilo_runtime::in_process::Device,
    person: &[u8; 32],
) {
    let actions = phone.person_actions().expect("the phone's daemon runs");
    let told = tilo_person_services::PersonServices::of(&server.workspaces())
        .tell(person, told_with_button("The deploy is waiting", "Deploy"))
        .expect("the person is told");
    let (services, recorder) = tilo_process_services::process::ProcessServices::recording();
    // Nothing handed an address over: no distributor, and the log's own reading is all the phone
    // has.
    let mut notices = Notices::new(None);
    notices
        .catch_up(&actions, &server.workspace, services.notifications.as_ref())
        .expect("the phone reads what its person was told");
    let shown = recorder.notifications();
    assert_eq!(shown.len(), 1, "one thing waits: {shown:?}");
    let notice = shown.first().expect("one thing waits");
    assert_eq!(notice.title, "Deploy");
    assert_eq!(notice.body, "The deploy is waiting");
    assert!(
        notice.tag.starts_with("tilo-told-"),
        "a notification is named as a push names it: {}",
        notice.tag
    );
    // A tap on the notice itself is the thing opened; its button answers by the button.
    let activation = notice
        .activation
        .as_deref()
        .expect("the notice opens its thing");
    let tap = notices
        .tapped(activation)
        .expect("the notice names its thing");
    assert_eq!(tap.told, told.id);
    assert!(tap.action.is_none(), "the notice itself was opened");
    assert_eq!(notice.buttons.len(), 1, "the thing offers its button");
    let pressed = notices
        .tapped(
            &notice
                .buttons
                .first()
                .expect("the thing offers its button")
                .activation,
        )
        .expect("the button names its thing");
    assert_eq!(pressed.action.as_deref(), Some("decline"));
    // The widget shows it, and a tap on its row opens it as the notice's body does.
    let widget = widget_snapshot();
    let waiting = widget.items.first().expect("one thing waits");
    assert_eq!(waiting.link, activation);
    // The app open on the same log shows the one notice, not a second.
    notices
        .catch_up(&actions, &server.workspace, services.notifications.as_ref())
        .expect("the phone reads the log again");
    assert_eq!(
        recorder.notifications().len(),
        1,
        "the same thing is one notification"
    );
    // It waits no more: the log the push test opens has only its own thing.
    tilo_person_services::PersonServices::of(&server.workspaces())
        .acknowledge_told(person, &told.id, "a test", person_telling::BY_ANSWERED)
        .expect("the answer is written down");
}

/// With the phone's daemon stopped, what waits is pushed to the endpoint it handed over; opening
/// the app shows the same notice under the same name, not a second.
#[expect(
    clippy::too_many_lines,
    reason = "the push, the fields it carries and the app opening read top to bottom as one flow"
)]
fn pushed_while_it_is_closed(
    server: &Server,
    phone: tilo_runtime::in_process::Device,
    push: &PushService,
    data: &std::path::Path,
    key: &Key,
    person: &[u8; 32],
    auth: &[u8],
) {
    // The phone read the log while it ran, which is looking; then it is killed, and told.
    phone.stop().expect("the phone's daemon stops");
    let told = tilo_person_services::PersonServices::of(&server.workspaces())
        .tell(
            person,
            ToTell {
                id: Some("cause:deploy:7".to_owned()),
                ..told_with_button("The build is red", "Build")
            },
        )
        .expect("the person is told while no device of theirs looks");
    let host = data.join("host");
    std::fs::create_dir_all(&host).expect("a state directory for the host's sender");
    let trusted = push.certificate.clone();
    let sender = server
        .runtime
        .block_on(async {
            tilo_runtime::device::keep::web_push::WebPush::reaching_here(
                &host,
                "mailto:ops@example.com",
                &trusted,
            )
        })
        .expect("the host's sender")
        .telling(server.workspaces());
    let sender = Arc::new(sender);
    // The host's teller, as it runs: once the killed phone's last look lapses, it pushes.
    let watching = Duration::from_secs(2);
    let running = Teller::new(server.workspaces(), Arc::clone(&sender) as _).pacing(Pace {
        after: Duration::ZERO,
        watching,
    });
    server.runtime.spawn(running.run());
    let body = support::until("the killed phone is pushed what waits", || {
        push.bodies()
            .pop()
            .ok_or_else(|| "nothing was pushed".to_owned())
    });
    let teller = Teller::new(server.workspaces(), sender).pacing(Pace {
        after: Duration::ZERO,
        watching: Duration::ZERO,
    });
    let plain = key
        .open(&body)
        .expect("the push opens with the phone's key");
    let told_push = Push::read(&plain).expect("the push says what it is");
    assert_eq!(told_push.title, "Build");
    assert_eq!(told_push.body, "The build is red");
    assert_eq!(
        told_push.tag,
        person_telling::known_as(auth, &told.id),
        "the push names the thing as the phone does"
    );
    assert_eq!(
        told_push.actions.len(),
        1,
        "the push carries the thing's button"
    );
    assert_eq!(
        told_push.actions.first().expect("the push's button").label,
        "Not now"
    );
    assert!(
        !plain
            .windows(told.id.len())
            .any(|window| window == told.id.as_bytes()),
        "the thing's id is in no push: {}",
        String::from_utf8_lossy(&plain)
    );
    // The widget shows what the push says while the app is closed.
    let widget = data.join(tilo_phone::widget::WIDGET_FILE);
    Snapshot::remember(&widget, &told_push).expect("the push is kept for the widget");
    let pushed = widget_snapshot()
        .items
        .first()
        .cloned()
        .expect("the push's thing shows");
    assert_eq!(pushed.title, "Build");
    assert_eq!(pushed.body, "The build is red");
    assert_eq!(pushed.tag, tag_named(&told_push.tag));
    assert_eq!(pushed.link, link_named(&tag_named(&told_push.tag)));

    // The app opens: its reading of the log shows the same thing under the same name, so a push
    // and a reading are one notification, not two.
    let reopened =
        tilo_runtime::in_process::Device::start(&support::profile()).expect("the phone's daemon");
    let (services, recorder) = tilo_process_services::process::ProcessServices::recording();
    let mut notices = Notices::new(Some(auth.to_vec()));
    notices
        .catch_up(
            &reopened.person_actions().expect("the phone's daemon runs"),
            &server.workspace,
            services.notifications.as_ref(),
        )
        .expect("the app opens and reads the person's log");
    let shown = recorder.notifications();
    assert_eq!(
        shown.len(),
        1,
        "the app open shows the one thing: {shown:?}"
    );
    let reopened_notice = shown.first().expect("the app open shows the thing");
    assert_eq!(
        reopened_notice.tag,
        tag_named(&told_push.tag),
        "a push and the reading are one notification"
    );
    let opened = reopened_notice
        .activation
        .as_deref()
        .expect("the notice opens its thing");
    assert_eq!(
        opened,
        link_named(&tag_named(&told_push.tag)),
        "the push's body and the reading open the same thing, so a tap records it opened"
    );
    assert_eq!(reopened_notice.buttons.len(), 1);
    reopened.stop().expect("the phone's daemon stops");

    // Answered, a push that shows nothing names it as gone.
    tilo_person_services::PersonServices::of(&server.workspaces())
        .acknowledge_told(
            person,
            &told.id,
            "Ada's laptop",
            person_telling::BY_ANSWERED,
        )
        .expect("the answer is written down");
    let _ = server
        .runtime
        .block_on(teller.step(tilo_clock::unix_now_ms()));
    let gone = key
        .open(&push.last())
        .expect("the push opens with the phone's key");
    let gone = Push::read(&gone).expect("the push says what it is");
    assert!(gone.gone, "a thing taken back is pushed as gone");
    assert_eq!(gone.tag, told_push.tag);
    Snapshot::remember(&widget, &gone).expect("the gone push is kept for the widget");
    assert!(
        widget_snapshot().items.is_empty(),
        "the widget takes away what waits no more"
    );
}

/// What the home-screen widget was written: the file its Android half reads.
fn widget_snapshot() -> Snapshot {
    Snapshot::read(
        &tilo_paths::data_dir()
            .expect("the phone's data directory")
            .join(tilo_phone::widget::WIDGET_FILE),
    )
}
