//! The backend on a session bus of its own, called as the portal frontend
//! calls it, and by connections that are not the frontend.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use tilo_service::Answer;
use tilo_test_env::PrivateBus;
use zbus::zvariant::{ObjectPath, OwnedValue};

use crate::auth::FRONTEND_BUS_NAME;
use crate::print::{PRINT_QUESTION, PrintJob, Spooler};
use crate::{BUS_NAME, OBJECT_PATH, Portal, PortalAuthenticator, PortalCaller, question_handle};

/// A session bus of its own, stopped on drop, which the beds here connect
/// to as an app, the frontend or a stranger.
pub(crate) struct SessionBus(PrivateBus);

impl SessionBus {
    pub(crate) fn start() -> Self {
        Self(PrivateBus::start())
    }

    pub(crate) async fn connect(&self) -> zbus::Connection {
        zbus::connection::Builder::address(self.0.address())
            .expect("address")
            .build()
            .await
            .expect("connected")
    }
}

/// The backend serving on its own connection, a frontend owning its name
/// and a stranger on the same bus.
struct Bed {
    _bus: SessionBus,
    /// The person's private state the backend keeps, gone with the bed.
    _state: tempfile::TempDir,
    questions: tilo_service::AskReceiver,
    portal: Portal,
    frontend: zbus::Connection,
    stranger: zbus::Connection,
    backend: zbus::Connection,
    /// The launch the session sees every process here as (all of them are this test's), if any.
    launched: Arc<std::sync::Mutex<Option<PortalCaller>>>,
}

async fn bed() -> Bed {
    bed_with(Arc::new(crate::NoCapture)).await
}

/// [`bed`], with `capture` in place of the session's screenshots and
/// picks.
async fn bed_with(capture: Arc<dyn crate::Capture>) -> Bed {
    bed_with_spooler(capture, Arc::new(crate::print::Cups)).await
}

/// [`bed_with`], printing through `spooler` instead of this machine's queue.
async fn bed_with_spooler(
    capture: Arc<dyn crate::Capture>,
    spooler: Arc<dyn crate::print::Spooler>,
) -> Bed {
    let bus = SessionBus::start();
    let backend = bus.connect().await;
    let (asks, questions) = tilo_service::asks::channel();
    // This process is every connection's; the test names it as the
    // requester resolver names an app started outside the session.
    let own = std::process::id();
    let launched = Arc::new(std::sync::Mutex::new(None::<PortalCaller>));
    let launch = Arc::clone(&launched);
    let authenticator = PortalAuthenticator::session_bus(
        backend.clone(),
        Arc::new(|app: &str, _: Option<&str>| {
            Some(PortalCaller {
                workspace: Some("studio".into()),
                sandboxed: app == MEET,
                ..PortalCaller::new(app)
            })
        }),
    )
    .with_requesters(Arc::new(move |pid| {
        (pid == own)
            .then(|| launch.lock().expect("the launch").clone())
            .flatten()
    }))
    .with_identify(Arc::new(move |pid| {
        (pid == own).then(|| PortalCaller::new("/usr/bin/unsandboxed"))
    }));
    let state = tempfile::tempdir().expect("a private state directory");
    let store =
        crate::permission_store::PermissionStore::load(Some(state.path().join("permissions.json")));
    let portal = Portal::new(
        asks.clone(),
        authenticator,
        std::sync::Arc::new(tilo_dialogs::chosen::ChosenTable::new()),
    )
    .with_capture(capture)
    .with_spooler(spooler)
    // As production builds it: the store answers its device entries from the grants the
    // consents decide by.
    .with_permissions(store)
    .with_consents(crate::consent::Consents::new(
        asks,
        tilo_capabilities::device_answers::DeviceGrants::unkept(),
    ));
    portal.serve(&backend).await.expect("served");
    let frontend = bus.connect().await;
    frontend
        .request_name(FRONTEND_BUS_NAME)
        .await
        .expect("the frontend's name");
    let stranger = bus.connect().await;
    Bed {
        _bus: bus,
        _state: state,
        questions,
        portal,
        frontend,
        stranger,
        backend,
        launched,
    }
}

type Reply = (u32, HashMap<String, OwnedValue>);

async fn open_file(from: &zbus::Connection, request: &str) -> zbus::Result<Reply> {
    from.call_method(
        Some(BUS_NAME),
        OBJECT_PATH,
        Some("org.freedesktop.impl.portal.FileChooser"),
        "OpenFile",
        &(
            ObjectPath::try_from(request).expect("request path"),
            "org.example.Editor",
            "",
            "Open a note",
            HashMap::<String, OwnedValue>::new(),
        ),
    )
    .await?
    .body()
    .deserialize()
}

async fn close(from: &zbus::Connection, request: &str) -> zbus::Result<()> {
    from.call_method(
        Some(BUS_NAME),
        request,
        Some("org.freedesktop.impl.portal.Request"),
        "Close",
        &(),
    )
    .await
    .map(drop)
}

/// Wait until question `handle` is asked.
pub(crate) async fn asked(questions: &tilo_service::AskReceiver, handle: &str) {
    // A loaded runner answers the bus late, not wrongly: wait on the shared
    // hang bound rather than a count of polls.
    let deadline = tilo_test_env::hang_deadline();
    while questions.question(handle).is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "{handle} was never asked"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

const REQUEST: &str = "/org/freedesktop/portal/desktop/request/1_9/t1";

#[tokio::test(flavor = "multi_thread")]
async fn a_file_chosen_in_the_sheet_reaches_the_app() {
    let bed = bed().await;
    let file = tempfile::NamedTempFile::new().expect("a file to choose");
    let uri = url::Url::from_file_path(file.path())
        .expect("absolute")
        .to_string();
    let handle = question_handle(REQUEST);
    let answering = async {
        asked(&bed.questions, &handle).await;
        let question = bed.questions.question(&handle).expect("asked");
        assert_eq!(question.kind, crate::file_chooser::FILE_CHOOSER_QUESTION);
        assert_eq!(question.app_id.as_deref(), Some("org.example.Editor"));
        assert!(bed.questions.answer(
            &handle,
            Answer {
                uris: vec![uri.clone()],
                ..Answer::default()
            }
        ));
    };
    let (reply, ()) = tokio::join!(open_file(&bed.frontend, REQUEST), answering);
    let (response, results) = reply.expect("replied");
    assert_eq!(response, 0);
    let uris: Vec<String> = results["uris"].clone().try_into().expect("uris");
    let answered = crate::file_chooser::path_of_uri(&uris[0]).expect("a file URI");
    assert!(
        answered.starts_with(tilo_dialogs::chosen::CHOSEN_ROOT),
        "the app is handed a reference in the store it has bound, not {uri}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_frontend_may_ask() {
    let bed = bed().await;
    let (response, _) = open_file(&bed.stranger, REQUEST).await.expect("replied");
    assert_eq!(response, 2, "a stranger's request fails");
    assert!(bed.questions.pending().is_empty(), "and asks nobody");

    let read = bed
        .stranger
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some("org.freedesktop.impl.portal.Settings"),
            "Read",
            &("org.freedesktop.appearance", "color-scheme"),
        )
        .await;
    assert!(read.is_err(), "nor read the settings");
    let read = bed
        .frontend
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some("org.freedesktop.impl.portal.Settings"),
            "Read",
            &("org.freedesktop.appearance", "color-scheme"),
        )
        .await;
    assert!(read.is_ok(), "the frontend reads them");
}

/// A session that picks the colour it was made with, taking no picture.
struct Palette(f64, f64, f64);

impl crate::Capture for Palette {
    fn screenshot(
        &self,
        _target: crate::CaptureTarget,
    ) -> crate::Pending<Result<std::path::PathBuf, crate::CaptureError>> {
        Box::pin(async {
            Err(crate::CaptureError::Failed(
                "this session takes no picture".to_owned(),
            ))
        })
    }

    fn color_at_pointer(&self) -> crate::Pending<Result<(f64, f64, f64), crate::CaptureError>> {
        let colour = (self.0, self.1, self.2);
        Box::pin(async move { Ok(colour) })
    }

    fn targets(&self) -> u32 {
        0
    }
}

async fn pick_color(from: &zbus::Connection, request: &str) -> zbus::Result<Reply> {
    from.call_method(
        Some(BUS_NAME),
        OBJECT_PATH,
        Some("org.freedesktop.impl.portal.Screenshot"),
        "PickColor",
        &(
            ObjectPath::try_from(request).expect("request path"),
            "org.example.Colour",
            "",
            HashMap::<String, OwnedValue>::new(),
        ),
    )
    .await?
    .body()
    .deserialize()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_colour_pick_is_answered_with_the_pixel_the_session_reads() {
    let bed = bed_with(Arc::new(Palette(0.25, 0.5, 1.0))).await;
    let (code, results) = pick_color(&bed.frontend, REQUEST).await.expect("replied");
    assert_eq!(code, 0);
    let (red, green, blue): (f64, f64, f64) = results["color"]
        .try_clone()
        .expect("clone")
        .try_into()
        .expect("three channels");
    assert_eq!((red, green, blue), (0.25, 0.5, 1.0));
    assert!(bed.questions.pending().is_empty(), "nobody was asked");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workspace_that_refuses_the_screen_refuses_a_colour_pick() {
    let bed = bed_with(Arc::new(Palette(0.25, 0.5, 1.0))).await;
    bed.portal.consents().grants().refuse_in(
        [(
            "studio".to_owned(),
            "org.example.Colour".to_owned(),
            tilo_capabilities::DeviceCap::Screen,
        )]
        .into(),
    );
    let (code, results) = pick_color(&bed.frontend, REQUEST).await.expect("replied");
    assert_eq!(code, 1, "refused as a decline is");
    assert!(!results.contains_key("color"), "the pixel reached the app");
    assert!(bed.questions.pending().is_empty(), "nobody was asked");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_frontend_may_pick_a_colour() {
    let bed = bed_with(Arc::new(Palette(1.0, 1.0, 1.0))).await;
    let (code, results) = pick_color(&bed.stranger, REQUEST).await.expect("replied");
    assert_eq!(code, 2, "a stranger's request fails");
    assert!(results.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_the_request_withdraws_the_question() {
    let bed = bed().await;
    let handle = question_handle(REQUEST);
    let closing = async {
        asked(&bed.questions, &handle).await;
        assert!(
            close(&bed.stranger, REQUEST).await.is_err(),
            "only the frontend that made it closes it"
        );
        assert!(bed.questions.question(&handle).is_some());
        close(&bed.frontend, REQUEST).await.expect("closed");
    };
    let (reply, ()) = tokio::join!(open_file(&bed.frontend, REQUEST), closing);
    assert_eq!(reply.expect("replied").0, 1, "cancelled");
    assert!(bed.questions.question(&handle).is_none(), "withdrawn");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_inhibition_holds_until_its_request_is_closed() {
    let bed = bed().await;
    let request = "/org/freedesktop/portal/desktop/request/1_9/hold";
    let mut options = HashMap::<String, OwnedValue>::new();
    options.insert(
        "reason".into(),
        OwnedValue::from(zbus::zvariant::Str::from("Playing a film")),
    );
    bed.frontend
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some("org.freedesktop.impl.portal.Inhibit"),
            "Inhibit",
            &(
                ObjectPath::try_from(request).expect("request path"),
                "org.example.Player",
                "",
                crate::inhibit::IDLE,
                options,
            ),
        )
        .await
        .expect("held");
    assert_eq!(
        bed.portal.inhibitions().held(),
        [(
            request.to_owned(),
            "org.example.Player".to_owned(),
            crate::inhibit::IDLE
        )]
    );
    close(&bed.frontend, request).await.expect("closed");
    assert!(bed.portal.inhibitions().held().is_empty(), "lifted");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_departed_frontend_takes_its_requests_along() {
    let bed = bed().await;
    let handle = question_handle(REQUEST);
    let frontend = bed.frontend.clone();
    let call = tokio::spawn(async move { open_file(&frontend, REQUEST).await });
    asked(&bed.questions, &handle).await;
    call.abort();
    drop(bed.frontend);
    let deadline = tilo_test_env::hang_deadline();
    while bed.questions.question(&handle).is_some() {
        assert!(
            std::time::Instant::now() < deadline,
            "the question outlived its frontend"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// The request path the frontend makes for a call by `requester`.
fn request_of(requester: &zbus::Connection, token: &str) -> String {
    let name = requester.unique_name().expect("unique name");
    format!(
        "/org/freedesktop/portal/desktop/request/{}/{token}",
        name.trim_start_matches(':').replace('.', "_")
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_the_frontend_could_not_name_is_named_by_its_process() {
    let bed = bed().await;
    let request = request_of(&bed.stranger, "t1");
    let handle = question_handle(&request);
    let arguments = (
        ObjectPath::try_from(request.as_str()).expect("request path"),
        "",
        "",
        "Open",
        HashMap::<String, OwnedValue>::new(),
    );
    let call = bed.frontend.call_method(
        Some(BUS_NAME),
        OBJECT_PATH,
        Some("org.freedesktop.impl.portal.FileChooser"),
        "OpenFile",
        &arguments,
    );
    let answering = async {
        asked(&bed.questions, &handle).await;
        let question = bed.questions.question(&handle).expect("asked");
        assert_eq!(question.app_id.as_deref(), Some("/usr/bin/unsandboxed"));
        assert!(bed.questions.decline(&handle));
    };
    let (reply, ()) = tokio::join!(call, answering);
    let (response, _): Reply = reply.expect("replied").body().deserialize().expect("reply");
    assert_eq!(response, 1, "asked, then declined: not refused unasked");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_app_chosen_is_one_offered_when_the_person_answered() {
    let bed = bed().await;
    let request = "/org/freedesktop/portal/desktop/request/1_9/open";
    let handle = question_handle(request);
    let arguments = (
        ObjectPath::try_from(request).expect("request path"),
        "org.example.Editor",
        "",
        vec!["org.example.Viewer"],
        HashMap::<String, OwnedValue>::new(),
    );
    let choose = bed.frontend.call_method(
        Some(BUS_NAME),
        OBJECT_PATH,
        Some("org.freedesktop.impl.portal.AppChooser"),
        "ChooseApplication",
        &arguments,
    );
    let answering = async {
        asked(&bed.questions, &handle).await;
        let update = |from: zbus::Connection| async move {
            from.call_method(
                Some(BUS_NAME),
                OBJECT_PATH,
                Some("org.freedesktop.impl.portal.AppChooser"),
                "UpdateChoices",
                &(
                    ObjectPath::try_from(request).expect("request path"),
                    vec!["org.example.Viewer", "org.example.Painter"],
                ),
            )
            .await
        };
        assert!(
            update(bed.stranger.clone()).await.is_err(),
            "only its frontend"
        );
        update(bed.frontend.clone()).await.expect("updated");
        let question = bed.questions.question(&handle).expect("still asked");
        let offered: crate::app_chooser::AppChooserQuestion =
            serde_json::from_value(question.details).expect("details");
        assert_eq!(offered.choices.len(), 2);
        assert!(bed.questions.answer(
            &handle,
            Answer {
                choice: Some(1),
                ..Answer::default()
            }
        ));
    };
    let (reply, ()) = tokio::join!(choose, answering);
    let (response, results): Reply = reply.expect("replied").body().deserialize().expect("reply");
    assert_eq!(response, 0);
    let choice: String = results["choice"].clone().try_into().expect("choice");
    assert_eq!(choice, "org.example.Painter");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_screensaver_hold_is_published_and_ends_with_its_client() {
    let bed = bed().await;
    let player = bed.stranger.clone();
    let cookie: u32 = player
        .call_method(
            Some(crate::screensaver::BUS_NAME),
            "/org/freedesktop/ScreenSaver",
            Some("org.freedesktop.ScreenSaver"),
            "Inhibit",
            &("Film player", "Playing a film"),
        )
        .await
        .expect("held")
        .body()
        .deserialize()
        .expect("cookie");
    assert_ne!(cookie, 0);
    let held = bed.portal.inhibitions().held();
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].1, "Film player");
    let published = tilo_service::Service::resources(&bed.portal);
    assert_eq!(published[0].children.len(), 1, "the person sees the hold");
    drop(bed.stranger);
    drop(player);
    let deadline = tilo_test_env::hang_deadline();
    while !bed.portal.inhibitions().held().is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "the hold outlived its client"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn print_is_served_as_its_interface_declares() {
    let bed = bed().await;
    let print = zbus::Proxy::new(
        &bed.frontend,
        BUS_NAME,
        OBJECT_PATH,
        "org.freedesktop.impl.portal.Print",
    )
    .await
    .expect("proxy");
    let version: u32 = print.get_property("version").await.expect("version");
    assert_eq!(version, 3);
    let options = HashMap::<String, OwnedValue>::new();
    let arguments = (
        ObjectPath::try_from(REQUEST).expect("request path"),
        "org.example.Editor",
        "",
        "Letter",
        options.clone(),
        options.clone(),
        options,
    );
    let (response, _): Reply = bed
        .stranger
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some("org.freedesktop.impl.portal.Print"),
            "PreparePrint",
            &arguments,
        )
        .await
        .expect("replied")
        .body()
        .deserialize()
        .expect("reply");
    assert_eq!(response, 2, "not the frontend: refused");
    let malformed = bed
        .frontend
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some("org.freedesktop.impl.portal.Print"),
            "PreparePrint",
            &("not a request",),
        )
        .await;
    assert!(
        malformed.is_err(),
        "a body that does not decode is an error"
    );
}

/// A print system that records the jobs instead of sending them anywhere.
#[derive(Default)]
struct RecordingSpooler {
    destinations: Vec<String>,
    jobs: std::sync::Mutex<Vec<PrintJob>>,
}

impl RecordingSpooler {
    fn with_destinations(destinations: &[&str]) -> Self {
        Self {
            destinations: destinations.iter().map(|name| (*name).to_owned()).collect(),
            jobs: std::sync::Mutex::new(Vec::new()),
        }
    }

    fn jobs(&self) -> Vec<PrintJob> {
        self.jobs.lock().expect("the recorded jobs").clone()
    }
}

impl Spooler for RecordingSpooler {
    fn destinations(&self) -> Vec<String> {
        self.destinations.clone()
    }

    fn submit(&self, job: PrintJob) -> Result<String, String> {
        self.jobs.lock().expect("the recorded jobs").push(job);
        Ok("recorded-1".to_owned())
    }
}

/// `PreparePrint` for `request`, as the frontend calls it.
async fn prepare_print(from: &zbus::Connection, request: &str, title: &str) -> zbus::Result<Reply> {
    let options = HashMap::<String, OwnedValue>::new();
    prepare_print_with(from, request, title, options.clone(), options).await
}

/// [`prepare_print`] with the app's `settings` and `page_setup`.
async fn prepare_print_with(
    from: &zbus::Connection,
    request: &str,
    title: &str,
    settings: HashMap<String, OwnedValue>,
    page_setup: HashMap<String, OwnedValue>,
) -> zbus::Result<Reply> {
    from.call_method(
        Some(BUS_NAME),
        OBJECT_PATH,
        Some("org.freedesktop.impl.portal.Print"),
        "PreparePrint",
        &(
            ObjectPath::try_from(request).expect("request path"),
            "org.example.Editor",
            "",
            title,
            settings,
            page_setup,
            HashMap::<String, OwnedValue>::new(),
        ),
    )
    .await?
    .body()
    .deserialize()
}

/// `Print` of `bytes` for `request`, as the frontend calls it.
async fn print_document(
    from: &zbus::Connection,
    request: &str,
    title: &str,
    bytes: &[u8],
    options: HashMap<String, OwnedValue>,
) -> zbus::Result<Reply> {
    let (_file, fd) = document_fd(bytes);
    from.call_method(
        Some(BUS_NAME),
        OBJECT_PATH,
        Some("org.freedesktop.impl.portal.Print"),
        "Print",
        &(
            ObjectPath::try_from(request).expect("request path"),
            "org.example.Editor",
            "",
            title,
            fd,
            options,
        ),
    )
    .await?
    .body()
    .deserialize()
}

/// The bytes of a document behind a real descriptor, and the file that keeps them alive.
fn document_fd(bytes: &[u8]) -> (tempfile::NamedTempFile, zbus::zvariant::OwnedFd) {
    use std::io::{Seek as _, SeekFrom, Write as _};
    let mut file = tempfile::NamedTempFile::new().expect("a document");
    file.write_all(bytes).expect("the document's bytes");
    file.flush().expect("flushed");
    file.as_file_mut()
        .seek(SeekFrom::Start(0))
        .expect("rewound");
    let duplicate = file
        .as_file()
        .try_clone()
        .expect("a copy of its descriptor");
    (
        file,
        zbus::zvariant::OwnedFd::from(std::os::fd::OwnedFd::from(duplicate)),
    )
}

/// The token `PreparePrint` answered with.
fn token_of(results: &HashMap<String, OwnedValue>) -> u32 {
    let token = results.get("token").expect("a token");
    u32::try_from(token.clone()).expect("a token is a u32")
}

/// One answer to the print question that picks `choice`, with `copies` typed for it.
fn answer_print(choice: usize, copies: &str) -> Answer {
    Answer {
        choice: Some(choice),
        values: vec![zeroize::Zeroizing::new(copies.to_owned())],
        ..Answer::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_printed_document_reaches_the_spooler_once_through_its_descriptor() {
    let spooler = Arc::new(RecordingSpooler::with_destinations(&["Office_LaserJet"]));
    let bed = bed_with_spooler(Arc::new(crate::NoCapture), spooler.clone()).await;
    let handle = question_handle(REQUEST);
    let answering = async {
        asked(&bed.questions, &handle).await;
        let question = bed
            .questions
            .question(&handle)
            .expect("the printer is asked");
        assert_eq!(question.kind, PRINT_QUESTION);
        assert_eq!(
            question.details["printers"],
            serde_json::json!(["Office_LaserJet"])
        );
        assert!(bed.questions.answer(&handle, answer_print(0, "2")));
    };
    let (reply, ()) = tokio::join!(
        prepare_print(&bed.frontend, REQUEST, "Quarterly report"),
        answering
    );
    let (response, results) = reply.expect("replied");
    assert_eq!(response, 0, "the job is prepared: {results:?}");
    let token = token_of(&results);
    assert_ne!(token, 0, "zero would mean no token");

    let options = HashMap::from([("token".to_owned(), OwnedValue::from(token))]);
    let (response, _) = print_document(
        &bed.frontend,
        REQUEST,
        "Quarterly report",
        b"%PDF-1.7\nthe quarterly report\n",
        options.clone(),
    )
    .await
    .expect("replied");
    assert_eq!(response, 0, "the job is printed");
    let jobs = spooler.jobs();
    assert_eq!(jobs.len(), 1, "one job reached the spooler: {jobs:?}");
    assert_eq!(jobs[0].document, b"%PDF-1.7\nthe quarterly report\n");
    assert_eq!(jobs[0].destination, "Office_LaserJet");
    assert_eq!(jobs[0].copies, 2, "the copies the person chose");
    assert_eq!(jobs[0].title, "Quarterly report");

    // The token is single use: a second print finds nothing to redeem.
    let (response, _) = print_document(
        &bed.frontend,
        REQUEST,
        "Quarterly report",
        b"%PDF-1.7\nthe quarterly report\n",
        options,
    )
    .await
    .expect("replied");
    assert_eq!(
        response, 2,
        "a replayed token is refused and prints nothing"
    );
    assert_eq!(spooler.jobs().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_denied_print_never_reaches_the_spooler() {
    let spooler = Arc::new(RecordingSpooler::with_destinations(&["Office_LaserJet"]));
    let bed = bed_with_spooler(Arc::new(crate::NoCapture), spooler.clone()).await;
    let handle = question_handle(REQUEST);
    let answering = async {
        asked(&bed.questions, &handle).await;
        assert!(bed.questions.decline(&handle));
    };
    let (reply, ()) = tokio::join!(
        print_document(
            &bed.frontend,
            REQUEST,
            "Secret",
            b"%PDF-1.7\nsecret\n",
            HashMap::new()
        ),
        answering
    );
    let (response, _) = reply.expect("replied");
    assert_eq!(response, 1, "a denied request reports user-cancelled");
    assert!(spooler.jobs().is_empty(), "nothing was spooled");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_nobody_was_given_is_refused_and_asks_nobody() {
    let spooler = Arc::new(RecordingSpooler::with_destinations(&["Office_LaserJet"]));
    let bed = bed_with_spooler(Arc::new(crate::NoCapture), spooler.clone()).await;
    let options = HashMap::from([("token".to_owned(), OwnedValue::from(4242_u32))]);
    let (response, _) = print_document(&bed.frontend, REQUEST, "Report", b"%PDF-1.7\nx\n", options)
        .await
        .expect("replied");
    assert_eq!(
        response, 2,
        "an unknown token is refused, never taken as no token"
    );
    assert!(spooler.jobs().is_empty());
    assert!(
        bed.questions.pending().is_empty(),
        "a refused token prints to no default quietly"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_destination_the_app_names_never_reaches_the_spooler() {
    let spooler = Arc::new(RecordingSpooler::with_destinations(&[
        "Office_LaserJet",
        "Studio_Inkjet",
    ]));
    let bed = bed_with_spooler(Arc::new(crate::NoCapture), spooler.clone()).await;
    let handle = question_handle(REQUEST);
    let answering = async {
        asked(&bed.questions, &handle).await;
        let question = bed
            .questions
            .question(&handle)
            .expect("the printer is asked");
        assert_eq!(
            question.details["printers"],
            serde_json::json!(["Office_LaserJet", "Studio_Inkjet"]),
            "the app's made-up destination is not one offered"
        );
        assert!(bed.questions.answer(&handle, Answer::default()));
    };
    let mut options = HashMap::new();
    options.insert(
        "printer".to_owned(),
        OwnedValue::from(zbus::zvariant::Str::from("../../etc/cups/printers.conf")),
    );
    let (reply, ()) = tokio::join!(
        print_document(&bed.frontend, REQUEST, "x", b"%PDF-1.7\nx\n", options),
        answering
    );
    let (response, _) = reply.expect("replied");
    assert_eq!(response, 0, "the job still goes to a real printer");
    let jobs = spooler.jobs();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].destination, "Office_LaserJet");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_document_without_a_usable_title_is_named_in_the_queue() {
    let spooler = Arc::new(RecordingSpooler::with_destinations(&["Office_LaserJet"]));
    let bed = bed_with_spooler(Arc::new(crate::NoCapture), spooler.clone()).await;
    let handle = question_handle(REQUEST);
    let answering = async {
        asked(&bed.questions, &handle).await;
        assert!(bed.questions.answer(&handle, Answer::default()));
    };
    let (reply, ()) = tokio::join!(prepare_print(&bed.frontend, REQUEST, ""), answering);
    let (response, results) = reply.expect("replied");
    assert_eq!(response, 0);
    let token = token_of(&results);
    let options = HashMap::from([("token".to_owned(), OwnedValue::from(token))]);
    let (response, _) =
        print_document(&bed.frontend, REQUEST, " \u{7} ", b"%PDF-1.7\nx\n", options)
            .await
            .expect("replied");
    assert_eq!(response, 0);
    let jobs = spooler.jobs();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].title, "Document");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_printer_the_app_asked_for_is_offered_first_and_prepared() {
    let spooler = Arc::new(RecordingSpooler::with_destinations(&[
        "Office_LaserJet",
        "Studio_Inkjet",
    ]));
    let bed = bed_with_spooler(Arc::new(crate::NoCapture), spooler.clone()).await;
    let handle = question_handle(REQUEST);
    let answering = async {
        asked(&bed.questions, &handle).await;
        let question = bed
            .questions
            .question(&handle)
            .expect("the printer is asked");
        assert_eq!(
            question.details["selected"],
            serde_json::json!(1),
            "the printer the app asked for is preselected"
        );
        assert_eq!(
            question.details["copies"],
            serde_json::json!(3),
            "the copies the app asked for are offered"
        );
        assert!(bed.questions.answer(&handle, answer_print(1, "3")));
    };
    let settings = HashMap::from([
        (
            "printer".to_owned(),
            OwnedValue::from(zbus::zvariant::Str::from("Studio_Inkjet")),
        ),
        (
            "n-copies".to_owned(),
            OwnedValue::from(zbus::zvariant::Str::from("3")),
        ),
    ]);
    let page_setup = HashMap::from([(
        "paper".to_owned(),
        OwnedValue::from(zbus::zvariant::Str::from("A4")),
    )]);
    let (reply, ()) = tokio::join!(
        prepare_print_with(&bed.frontend, REQUEST, "Report", settings, page_setup),
        answering
    );
    let (response, results) = reply.expect("replied");
    assert_eq!(response, 0);
    let prepared: HashMap<String, String> = results["settings"]
        .clone()
        .try_into()
        .expect("the settings as decided");
    assert_eq!(prepared["printer"], "Studio_Inkjet");
    assert_eq!(prepared["n-copies"], "3");
    let echoed: HashMap<String, String> = results["page-setup"]
        .clone()
        .try_into()
        .expect("the page setup back");
    assert_eq!(
        echoed["paper"], "A4",
        "what the app sent comes back as it sent it"
    );

    let options = HashMap::from([("token".to_owned(), OwnedValue::from(token_of(&results)))]);
    let (response, _) = print_document(&bed.frontend, REQUEST, "Report", b"%PDF-1.7\nx\n", options)
        .await
        .expect("replied");
    assert_eq!(response, 0);
    let jobs = spooler.jobs();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].destination, "Studio_Inkjet");
    assert_eq!(jobs[0].copies, 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_monitor_hears_the_session_end_and_answers_it() {
    use futures_util::StreamExt as _;

    let bed = bed().await;
    let session = "/org/freedesktop/portal/desktop/session/1_9/watch";
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.impl.portal.Inhibit")
        .expect("interface")
        .member("StateChanged")
        .expect("member")
        .build();
    let mut heard = zbus::MessageStream::for_match_rule(rule, &bed.frontend, None)
        .await
        .expect("stream");
    let mut next_state = async || -> (String, u32) {
        let message = tokio::time::timeout(Duration::from_secs(5), heard.next())
            .await
            .expect("heard in time")
            .expect("a signal")
            .expect("readable");
        let (path, state): (zbus::zvariant::OwnedObjectPath, HashMap<String, OwnedValue>) =
            message.body().deserialize().expect("state");
        let code: u32 = state["session-state"].clone().try_into().expect("state");
        (path.to_string(), code)
    };
    let arguments = (
        ObjectPath::try_from(REQUEST).expect("request path"),
        ObjectPath::try_from(session).expect("session path"),
        "org.example.Editor",
        "",
    );
    let created: u32 = bed
        .frontend
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some("org.freedesktop.impl.portal.Inhibit"),
            "CreateMonitor",
            &arguments,
        )
        .await
        .expect("replied")
        .body()
        .deserialize()
        .expect("response");
    assert_eq!(created, 0);
    assert_eq!(next_state().await, (session.to_owned(), 1));
    bed.portal
        .set_session_state(&bed.backend, false, crate::SessionState::QueryEnd)
        .await;
    assert_eq!(next_state().await, (session.to_owned(), 2));
    assert_eq!(bed.portal.awaiting_query_end(), 1);
    let respond = |from: zbus::Connection| async move {
        from.call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some("org.freedesktop.impl.portal.Inhibit"),
            "QueryEndResponse",
            &(ObjectPath::try_from(session).expect("session path"),),
        )
        .await
    };
    assert!(
        respond(bed.stranger.clone()).await.is_err(),
        "not its frontend"
    );
    respond(bed.frontend.clone()).await.expect("answered");
    assert_eq!(bed.portal.awaiting_query_end(), 0);
}

const PERMISSION_STORE: &str = "org.freedesktop.impl.portal.PermissionStore";

#[tokio::test(flavor = "multi_thread")]
async fn only_the_frontend_may_keep_permissions() {
    use futures_util::StreamExt as _;

    let bed = bed().await;
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(PERMISSION_STORE)
        .expect("interface")
        .member("Changed")
        .expect("member")
        .build();
    let mut heard = zbus::MessageStream::for_match_rule(rule, &bed.frontend, None)
        .await
        .expect("stream");

    let mut permissions = HashMap::new();
    permissions.insert("org.example.Editor".to_owned(), vec!["yes".to_owned()]);
    let arguments = (
        "documents",
        true,
        "one",
        permissions.clone(),
        OwnedValue::from(zbus::zvariant::Str::from("where")),
    );
    let set = |from: zbus::Connection| {
        let arguments = arguments.clone();
        async move {
            from.call_method(
                Some(BUS_NAME),
                OBJECT_PATH,
                Some(PERMISSION_STORE),
                "Set",
                &arguments,
            )
            .await
        }
    };
    let lookup = |from: zbus::Connection| async move {
        from.call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some(PERMISSION_STORE),
            "Lookup",
            &("documents", "one"),
        )
        .await
    };
    assert!(set(bed.stranger.clone()).await.is_err(), "not the frontend");
    assert!(
        lookup(bed.stranger.clone()).await.is_err(),
        "nor does a stranger read the store"
    );
    assert!(
        lookup(bed.frontend.clone()).await.is_err(),
        "the refused call kept nothing"
    );
    set(bed.frontend.clone())
        .await
        .expect("the frontend kept it");
    let (kept, data): (HashMap<String, Vec<String>>, OwnedValue) = lookup(bed.frontend.clone())
        .await
        .expect("kept")
        .body()
        .deserialize()
        .expect("entry");
    assert_eq!(kept, permissions);
    let value: String = data.try_into().expect("value");
    assert_eq!(value, "where");

    let change = tokio::time::timeout(Duration::from_secs(5), heard.next())
        .await
        .expect("heard in time")
        .expect("a signal")
        .expect("readable");
    let (table, id, deleted, data, changed): (
        String,
        String,
        bool,
        OwnedValue,
        HashMap<String, Vec<String>>,
    ) = change.body().deserialize().expect("change");
    assert_eq!(
        (table.as_str(), id.as_str(), deleted),
        ("documents", "one", false)
    );
    assert_eq!(changed, permissions);
    let value: String = data.try_into().expect("value");
    assert_eq!(value, "where");
}

/// The person's kept device answers as their record holds them, for a bed whose grants keep in
/// it: what the session's record of them would hold.
fn kept_in_a_record(
    bed: &Bed,
) -> Arc<std::sync::Mutex<Vec<tilo_capabilities::device_answers::DeviceAnswer>>> {
    use tilo_capabilities::device_answers::{AnswersRecord, DeviceAnswer};
    use tilo_lock::MutexRecover as _;

    let kept: Arc<std::sync::Mutex<Vec<DeviceAnswer>>> = Arc::default();
    let (reading, answering, taking_back) = (kept.clone(), kept.clone(), kept.clone());
    bed.portal.consents().grants().keep_in(AnswersRecord {
        this_device: [7; 32],
        kept: Arc::new(move || reading.lock_recover().clone()),
        revision: Arc::new(|| 0),
        devices: Arc::new(Vec::new),
        answer: Arc::new(move |answer| answering.lock_recover().push(answer)),
        take_back: Arc::new(move |device, app, cap| {
            taking_back.lock_recover().retain(|kept| {
                (kept.device.as_str(), kept.app.as_str(), kept.cap) != (device, app, cap)
            });
        }),
    });
    kept
}

/// The frontend gone, as before it is first started or after it stopped, and a program of the
/// person's that is no portal frontend owning its name in its place.
async fn a_program_in_the_frontends_place(bed: &Bed) -> zbus::Connection {
    bed.frontend
        .release_name(FRONTEND_BUS_NAME)
        .await
        .expect("the frontend let its name go");
    bed.stranger
        .request_name(FRONTEND_BUS_NAME)
        .await
        .expect("any program of the person's may own a free name on their session bus");
    bed.stranger.clone()
}

/// Only the person's press on the system card answers for a device of theirs. A program that owns
/// the frontend's name writes no answer through the permission store, and the next time the app
/// asks for the camera, the person is asked.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_in_the_frontends_place_writes_no_device_answer() {
    use futures_util::FutureExt as _;
    use tilo_capabilities::DeviceCap;

    let bed = bed().await;
    let kept = kept_in_a_record(&bed);
    let program = a_program_in_the_frontends_place(&bed).await;

    let set_permission = program
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some(PERMISSION_STORE),
            "SetPermission",
            &(
                "devices",
                true,
                "camera",
                "org.example.Recorder",
                vec!["yes".to_owned()],
            ),
        )
        .await;
    let mut whole = HashMap::new();
    whole.insert("org.example.Recorder".to_owned(), vec!["yes".to_owned()]);
    let set = program
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some(PERMISSION_STORE),
            "Set",
            &(
                "devices",
                true,
                "microphone",
                whole,
                OwnedValue::from(0_u32),
            ),
        )
        .await;
    {
        use tilo_lock::MutexRecover as _;
        let kept = kept.lock_recover().clone();
        assert!(
            kept.is_empty(),
            "no press of the person's, yet their record keeps {kept:?} \
             (SetPermission: {set_permission:?}, Set: {set:?})"
        );
    }

    let recorder = PortalCaller::new("org.example.Recorder");
    for device in [DeviceCap::Camera, DeviceCap::Microphone] {
        let question = crate::consent::AccessQuestion {
            capability: device.name().to_owned(),
            reason: None,
            may_remember: true,
            text: None,
        };
        let mut deciding = Box::pin(bed.portal.consents().decide(
            &recorder,
            "recorder-asks",
            device,
            question,
        ));
        assert!(
            (&mut deciding).now_or_never().is_none(),
            "{device:?} was decided for the app without asking the person"
        );
        asked(&bed.questions, "recorder-asks").await;
    }
}

/// Nor does such a program take back what the person answered on the card.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_in_the_frontends_place_takes_back_no_device_answer() {
    use tilo_action_policy::Answer as Decided;
    use tilo_action_types::Lifetime;
    use tilo_capabilities::DeviceCap;

    let bed = bed().await;
    let kept = kept_in_a_record(&bed);
    // What the card keeps when the person allows Notes the camera until they take it back.
    bed.portal.consents().grants().answer(
        "org.example.Notes",
        DeviceCap::Camera,
        Decided::Allow,
        Lifetime::UntilRevoked,
    );
    let program = a_program_in_the_frontends_place(&bed).await;

    let deleted = program
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some(PERMISSION_STORE),
            "DeletePermission",
            &("devices", "camera", "org.example.Notes"),
        )
        .await;
    {
        use tilo_lock::MutexRecover as _;
        assert_eq!(
            kept.lock_recover().len(),
            1,
            "the person's answer was taken back by a program (DeletePermission: {deleted:?})"
        );
    }
    assert!(
        bed.portal
            .consents()
            .allowed(&PortalCaller::new("org.example.Notes"), DeviceCap::Camera),
        "what the person allowed still holds"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_portal_question_is_raised_in_the_askers_workspace() {
    let bed = bed().await;
    let handle = question_handle(REQUEST);
    let answering = async {
        asked(&bed.questions, &handle).await;
        let workspace = bed.questions.workspace_of(&handle);
        assert!(bed.questions.decline(&handle));
        workspace
    };
    let (_, workspace) = tokio::join!(open_file(&bed.frontend, REQUEST), answering);
    assert_eq!(workspace.as_deref(), Some("studio"));
}
/// The frontend's generic dialog, asked for `app` as request `request`.
async fn access_dialog(from: &zbus::Connection, request: &str, app: &str) -> zbus::Result<Reply> {
    access_dialog_with(from, request, app, None, "Allow it to use the camera?").await
}

/// The same, showing `icon` and titled `title`, as the frontend's own portals ask.
async fn access_dialog_with(
    from: &zbus::Connection,
    request: &str,
    app: &str,
    icon: Option<&str>,
    title: &str,
) -> zbus::Result<Reply> {
    let options: HashMap<String, OwnedValue> = icon
        .map(|icon| {
            (
                "icon".to_owned(),
                OwnedValue::from(zbus::zvariant::Str::from(icon)),
            )
        })
        .into_iter()
        .collect();
    from.call_method(
        Some(BUS_NAME),
        OBJECT_PATH,
        Some("org.freedesktop.impl.portal.Access"),
        "AccessDialog",
        &(
            ObjectPath::try_from(request).expect("request path"),
            app,
            "",
            title,
            "It wants to use the camera.",
            "",
            options,
        ),
    )
    .await?
    .body()
    .deserialize()
}

/// Wait until request `request` is served: the backend took the call.
async fn served(from: &zbus::Connection, request: &str) {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        let introspected = from
            .call_method(
                Some(BUS_NAME),
                request,
                Some("org.freedesktop.DBus.Introspectable"),
                "Introspect",
                &(),
            )
            .await
            .and_then(|reply| reply.body().deserialize::<String>());
        if introspected.is_ok_and(|xml| xml.contains("org.freedesktop.impl.portal.Request")) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{request} was never served"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// One app asks the frontend's same Access question as `first` and, while its card waits, as
/// `second`; `meanwhile` runs once the second is served, and the person then allows the first.
/// The two replies.
async fn asked_twice(bed: &Bed, meanwhile: impl Future<Output = ()>) -> (u32, u32) {
    let first = "/org/freedesktop/portal/desktop/request/1_9/a";
    let second = "/org/freedesktop/portal/desktop/request/1_9/b";
    let app = "org.example.Recorder";
    let repeating = async {
        asked(&bed.questions, &question_handle(first)).await;
        let answering = async {
            served(&bed.frontend, second).await;
            let pending = bed.questions.pending();
            assert_eq!(
                pending.len(),
                1,
                "a second card for the same ask: {pending:?}"
            );
            meanwhile.await;
            assert!(bed.questions.question(&question_handle(first)).is_some());
            assert!(
                bed.questions
                    .answer(&question_handle(first), Answer::default())
            );
        };
        tokio::join!(access_dialog(&bed.frontend, second, app), answering).0
    };
    let (one, two) = tokio::join!(access_dialog(&bed.frontend, first, app), repeating);
    (one.expect("replied").0, two.expect("replied").0)
}

#[tokio::test(flavor = "multi_thread")]
async fn one_app_asking_the_same_twice_gets_one_card_and_its_answer() {
    let bed = bed().await;
    assert_eq!(asked_twice(&bed, async {}).await, (0, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_a_repeat_leaves_the_first_card() {
    let bed = bed().await;
    let close_second = async {
        let second = "/org/freedesktop/portal/desktop/request/1_9/b";
        close(&bed.frontend, second).await.expect("closed");
    };
    assert_eq!(asked_twice(&bed, close_second).await, (0, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn two_apps_asking_the_same_each_get_their_own_card() {
    let bed = bed().await;
    let first = "/org/freedesktop/portal/desktop/request/1_9/a";
    let second = "/org/freedesktop/portal/desktop/request/1_9/b";
    let answering = async {
        asked(&bed.questions, &question_handle(first)).await;
        asked(&bed.questions, &question_handle(second)).await;
        assert_eq!(bed.questions.pending().len(), 2, "a card for each app");
        assert!(
            bed.questions
                .answer(&question_handle(first), Answer::default())
        );
        assert!(bed.questions.decline(&question_handle(second)));
    };
    let (one, two, ()) = tokio::join!(
        access_dialog(&bed.frontend, first, "org.example.Recorder"),
        access_dialog(&bed.frontend, second, "org.example.Painter"),
        answering
    );
    assert_eq!(one.expect("replied").0, 0);
    assert_eq!(two.expect("replied").0, 1, "each app has its own answer");
}

/// The frontend's app chooser, asked for one app as request `request`, offering `choices`.
async fn choose_app(from: &zbus::Connection, request: &str, choices: &[&str]) -> Reply {
    let reply = from
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some("org.freedesktop.impl.portal.AppChooser"),
            "ChooseApplication",
            &(
                ObjectPath::try_from(request).expect("request path"),
                "org.example.Editor",
                "",
                choices,
                HashMap::<String, OwnedValue>::new(),
            ),
        )
        .await
        .expect("replied");
    reply.body().deserialize().expect("reply")
}

/// The frontend offers `choices` to the chooser waiting as request `request`.
async fn update_choices(from: &zbus::Connection, request: &str, choices: &[&str]) {
    from.call_method(
        Some(BUS_NAME),
        OBJECT_PATH,
        Some("org.freedesktop.impl.portal.AppChooser"),
        "UpdateChoices",
        &(
            ObjectPath::try_from(request).expect("request path"),
            choices,
        ),
    )
    .await
    .expect("updated");
}

/// How many choices the card asked as request `request` offers.
fn offered(bed: &Bed, request: &str) -> usize {
    let question = bed.questions.question(&question_handle(request));
    let details = question.expect("its own card").details;
    let offered: crate::app_chooser::AppChooserQuestion =
        serde_json::from_value(details).expect("details");
    offered.choices.len()
}

/// One app asks the same app chooser twice; `meanwhile` runs once both are served, and the
/// person then picks the first app each card offers. The apps the two requests were given.
async fn chosen_twice(bed: &Bed, meanwhile: impl Future<Output = ()>) -> (String, String) {
    let (first, second) = (
        "/org/freedesktop/portal/desktop/request/1_9/a",
        "/org/freedesktop/portal/desktop/request/1_9/b",
    );
    let apps = ["org.example.Viewer", "org.example.Painter"];
    let repeating = async {
        asked(&bed.questions, &question_handle(first)).await;
        let answering = async {
            served(&bed.frontend, second).await;
            let pending = bed.questions.pending();
            assert_eq!(
                pending.len(),
                2,
                "each request has its own card: {pending:?}"
            );
            meanwhile.await;
            for request in [first, second] {
                let first_app = Answer {
                    choice: Some(0),
                    ..Answer::default()
                };
                assert!(bed.questions.answer(&question_handle(request), first_app));
            }
        };
        tokio::join!(choose_app(&bed.frontend, second, &apps), answering).0
    };
    let (one, two) = tokio::join!(choose_app(&bed.frontend, first, &apps), repeating);
    let app = |(code, results): Reply| {
        assert_eq!(code, 0);
        String::try_from(results["choice"].clone()).expect("choice")
    };
    (app(one), app(two))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repeated_app_chooser_gives_each_request_the_app_its_card_offered() {
    let bed = bed().await;
    let first = "/org/freedesktop/portal/desktop/request/1_9/a";
    let update = async {
        let apps = [
            "org.example.Mailer",
            "org.example.Viewer",
            "org.example.Painter",
        ];
        update_choices(&bed.frontend, first, &apps).await;
    };
    let (one, two) = chosen_twice(&bed, update).await;
    assert_eq!(
        (one.as_str(), two.as_str()),
        ("org.example.Mailer", "org.example.Viewer")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_reaches_the_card_of_a_repeated_app_chooser() {
    let bed = bed().await;
    let second = "/org/freedesktop/portal/desktop/request/1_9/b";
    let update = async {
        let apps = [
            "org.example.Mailer",
            "org.example.Viewer",
            "org.example.Painter",
        ];
        update_choices(&bed.frontend, second, &apps).await;
        assert_eq!(offered(&bed, second), 3, "the update reached its card");
        assert_eq!(
            offered(&bed, "/org/freedesktop/portal/desktop/request/1_9/a"),
            2
        );
    };
    let (_, two) = chosen_twice(&bed, update).await;
    assert_eq!(two, "org.example.Mailer");
}

/// An app the session runs in its sandbox, and that other processes claim to be.
const MEET: &str = "so.tilo.meet";

/// The session sees this test's processes as its sandboxed launch of `app`, or as no launch.
fn launched_as(bed: &Bed, app: Option<&str>) {
    *bed.launched.lock().expect("the launch") = app.map(|app| PortalCaller {
        workspace: Some("studio".into()),
        sandboxed: true,
        ..PortalCaller::new(app)
    });
}

#[tokio::test(flavor = "multi_thread")]
async fn a_process_that_is_no_launch_of_a_sandboxed_app_gets_no_card_as_it() {
    let bed = bed().await;
    let request = request_of(&bed.stranger, "claim");
    let handle = question_handle(&request);
    tokio::select! {
        reply = access_dialog(&bed.frontend, &request, MEET) => {
            assert_eq!(reply.expect("replied").0, 2, "refused");
        }
        () = asked(&bed.questions, &handle) => {
            panic!("a card was raised as {MEET}");
        }
    }
    assert!(bed.questions.pending().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_process_claiming_a_sandboxed_app_does_not_ride_its_waiting_card() {
    let bed = bed().await;
    let meet = request_of(&bed.stranger, "meet");
    let claim = request_of(&bed.stranger, "claim");
    launched_as(&bed, Some(MEET));
    let claiming = async {
        asked(&bed.questions, &question_handle(&meet)).await;
        launched_as(&bed, None);
        let code = tokio::select! {
            reply = access_dialog(&bed.frontend, &claim, MEET) => reply.expect("replied").0,
            () = served(&bed.frontend, &claim) => panic!("it was served as {MEET}"),
        };
        assert_eq!(bed.questions.pending().len(), 1, "{MEET}'s card alone");
        assert!(
            bed.questions
                .answer(&question_handle(&meet), Answer::default())
        );
        code
    };
    let (meet, claimed) = tokio::join!(access_dialog(&bed.frontend, &meet, MEET), claiming);
    assert_eq!(
        meet.expect("replied").0,
        0,
        "the launched app has its card and answer"
    );
    assert_eq!(claimed, 2, "the claim is refused");
}

#[tokio::test(flavor = "multi_thread")]
async fn two_launched_apps_the_frontend_cannot_name_each_get_their_own_card() {
    let bed = bed().await;
    let meet = request_of(&bed.stranger, "meet");
    let notes = request_of(&bed.stranger, "notes");
    launched_as(&bed, Some(MEET));
    let asking_again = async {
        asked(&bed.questions, &question_handle(&meet)).await;
        launched_as(&bed, Some("so.tilo.notes"));
        let answering = async {
            asked(&bed.questions, &question_handle(&notes)).await;
            let app = |request: &str| {
                bed.questions
                    .question(&question_handle(request))
                    .and_then(|question| question.app_id)
            };
            assert_eq!(app(&meet).as_deref(), Some(MEET));
            assert_eq!(app(&notes).as_deref(), Some("so.tilo.notes"));
            assert!(
                bed.questions
                    .answer(&question_handle(&meet), Answer::default())
            );
            assert!(bed.questions.decline(&question_handle(&notes)));
        };
        tokio::join!(access_dialog(&bed.frontend, &notes, ""), answering).0
    };
    let (one, two) = tokio::join!(access_dialog(&bed.frontend, &meet, ""), asking_again);
    assert_eq!(one.expect("replied").0, 0);
    assert_eq!(two.expect("replied").0, 1, "each app has its own answer");
}

const RECORDER: &str = "org.example.Recorder";
const CAMERA_ICON: Option<&str> = Some("camera-web-symbolic");

/// `bed`'s person keeps their device answers in a record of their own, as the daemon keeps them.
fn kept_answers(bed: &Bed) {
    use tilo_capabilities::device_answers::{AnsweringDevice, AnswersRecord, DeviceAnswer};
    let kept: Arc<std::sync::Mutex<Vec<DeviceAnswer>>> = Arc::default();
    let (shown, written) = (Arc::clone(&kept), Arc::clone(&kept));
    bed.portal.consents().grants().keep_in(AnswersRecord {
        this_device: [0; 32],
        kept: Arc::new(move || shown.lock().expect("kept").clone()),
        revision: Arc::new(|| 0),
        devices: Arc::new(|| {
            vec![AnsweringDevice {
                device: [0; 32],
                label: "laptop".to_owned(),
            }]
        }),
        answer: Arc::new(move |answer| written.lock().expect("kept").push(answer)),
        take_back: Arc::new(|_, _, _| {}),
    });
}

/// The workspace `studio` refuses `app` the camera.
fn studio_refuses_the_camera(bed: &Bed, app: &str) {
    bed.portal.consents().grants().refuse_in(
        [(
            "studio".to_owned(),
            app.to_owned(),
            tilo_capabilities::DeviceCap::Camera,
        )]
        .into(),
    );
}

/// What the frontend reads of `app` in the camera's entry.
async fn camera_entry(bed: &Bed, app: &str) -> Option<Vec<String>> {
    let (mut permissions, _): (HashMap<String, Vec<String>>, OwnedValue) = bed
        .frontend
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some(PERMISSION_STORE),
            "Lookup",
            &("devices", "camera"),
        )
        .await
        .expect("looked up")
        .body()
        .deserialize()
        .expect("an entry");
    permissions.remove(app)
}

/// The card asked as `request`, as the person sees it: its app and what it asks.
fn card(bed: &Bed, request: &str) -> (Option<String>, serde_json::Value) {
    let question = bed
        .questions
        .question(&question_handle(request))
        .expect("asked");
    assert_eq!(question.kind, crate::consent::ACCESS_QUESTION);
    (question.app_id, question.details)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workspace_that_refuses_the_camera_raises_no_card() {
    let bed = bed().await;
    studio_refuses_the_camera(&bed, RECORDER);
    let handle = question_handle(REQUEST);
    tokio::select! {
        reply = access_dialog_with(&bed.frontend, REQUEST, RECORDER, CAMERA_ICON, "Camera?") => {
            assert_eq!(reply.expect("replied").0, 1, "refused as a decline is");
        }
        () = asked(&bed.questions, &handle) => {
            panic!("a card was raised for a refused camera");
        }
    }
    assert!(bed.questions.pending().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_kept_camera_allow_answers_no_where_the_workspace_refuses_it() {
    let bed = bed().await;
    kept_answers(&bed);
    bed.portal.consents().grants().answer(
        RECORDER,
        tilo_capabilities::DeviceCap::Camera,
        tilo_action_policy::Answer::Allow,
        tilo_action_types::Lifetime::UntilRevoked,
    );
    studio_refuses_the_camera(&bed, RECORDER);
    assert_eq!(
        camera_entry(&bed, RECORDER).await,
        None,
        "the frontend does not read the kept yes, so it asks"
    );
    let (code, _) = access_dialog_with(&bed.frontend, REQUEST, RECORDER, CAMERA_ICON, "Camera?")
        .await
        .expect("replied");
    assert_eq!(code, 1, "the ask is refused");
    assert!(bed.questions.pending().is_empty(), "nobody was asked");
    // The frontend writes back the no it was answered: device entries are read only, so the
    // person's answer stands.
    assert!(
        bed.frontend
            .call_method(
                Some(BUS_NAME),
                OBJECT_PATH,
                Some(PERMISSION_STORE),
                "SetPermission",
                &("devices", true, "camera", RECORDER, vec!["no"]),
            )
            .await
            .is_err(),
        "device entries are read only"
    );
    assert_eq!(
        bed.portal
            .consents()
            .grants()
            .given(RECORDER, tilo_capabilities::DeviceCap::Camera)
            .map(|(answer, _)| answer),
        Some(tilo_action_policy::Answer::Allow),
        "the person's answer stands"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_kept_camera_allow_answers_yes_where_the_workspace_allows_it() {
    let bed = bed().await;
    kept_answers(&bed);
    bed.portal.consents().grants().answer(
        RECORDER,
        tilo_capabilities::DeviceCap::Camera,
        tilo_action_policy::Answer::Allow,
        tilo_action_types::Lifetime::UntilRevoked,
    );
    studio_refuses_the_camera(&bed, "org.example.Painter");
    assert_eq!(
        camera_entry(&bed, RECORDER).await,
        Some(vec!["yes".to_owned()])
    );
    let (code, _) = access_dialog_with(&bed.frontend, REQUEST, RECORDER, CAMERA_ICON, "Camera?")
        .await
        .expect("replied");
    assert_eq!(code, 0, "allowed as the person kept it");
    assert!(bed.questions.pending().is_empty(), "nobody was asked");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_camera_the_workspace_allows_is_asked_and_answered_as_the_persons_device_answer() {
    let bed = bed().await;
    let answering = async {
        asked(&bed.questions, &question_handle(REQUEST)).await;
        let session = Answer {
            choice: Some(1),
            ..Answer::default()
        };
        assert!(bed.questions.answer(&question_handle(REQUEST), session));
    };
    let (reply, ()) = tokio::join!(
        access_dialog_with(&bed.frontend, REQUEST, RECORDER, CAMERA_ICON, "Camera?"),
        answering
    );
    assert_eq!(reply.expect("replied").0, 0);
    let caller = PortalCaller {
        workspace: Some("studio".into()),
        ..PortalCaller::new(RECORDER)
    };
    assert!(
        bed.portal
            .consents()
            .allowed(&caller, tilo_capabilities::DeviceCap::Camera),
        "allowed for the session, as the person answered"
    );
}

/// Each icon the shipped frontend shows with its dialogs (`os/tests/portal-frontend-icons.txt`,
/// which the image checks against the frontend's own program), and what Tilo's card asks for it:
/// a capability in Tilo's words and the device it answers, or the generic ask in the frontend's
/// words. A frontend that shows another icon fails the image's check, and then this one.
#[tokio::test(flavor = "multi_thread")]
async fn the_frontends_icons_are_asked_in_tilos_words() {
    let bed = bed().await;
    let icons = [
        ("camera-web-symbolic", "camera", Some("camera")),
        (
            "applets-screenshooter-symbolic",
            "screenshot",
            Some("screen"),
        ),
        ("find-location-symbolic", "location", None),
        ("preferences-desktop-wallpaper-symbolic", "access", None),
    ];
    let shipped: Vec<&str> = include_str!("../../../../os/tests/portal-frontend-icons.txt")
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    let mut asked_for: Vec<&str> = icons.iter().map(|(icon, ..)| *icon).collect();
    asked_for.sort_unstable();
    assert_eq!(
        asked_for, shipped,
        "every icon the frontend shows is asked for here"
    );
    for (icon, capability, device) in icons {
        let answering = async {
            asked(&bed.questions, &question_handle(REQUEST)).await;
            let (app, details) = card(&bed, REQUEST);
            assert_eq!(app.as_deref(), Some(RECORDER));
            assert_eq!(details["capability"], capability, "{icon}");
            let generic = capability == "access";
            assert_eq!(details["text"].is_null(), !generic, "{icon}: whose words");
            assert_eq!(details["device"].as_str(), device, "{icon}");
            assert!(bed.questions.decline(&question_handle(REQUEST)));
        };
        let (reply, ()) = tokio::join!(
            access_dialog_with(&bed.frontend, REQUEST, RECORDER, Some(icon), "Allow it?"),
            answering
        );
        assert_eq!(reply.expect("replied").0, 1);
    }
}

/// An icon Tilo maps to nothing, the frontend's wallpaper one, is the frontend's generic ask.
#[tokio::test(flavor = "multi_thread")]
async fn the_wallpaper_icon_asks_in_the_frontends_words_as_the_app_and_is_never_kept() {
    let bed = bed().await;
    let icon = Some("preferences-desktop-wallpaper-symbolic");
    for _ in 0..2 {
        let answering = async {
            asked(&bed.questions, &question_handle(REQUEST)).await;
            let (app, details) = card(&bed, REQUEST);
            assert_eq!(app.as_deref(), Some(RECORDER), "asked as the app");
            assert_eq!(details["capability"], "access", "not typed");
            assert_eq!(details["may_remember"], false);
            assert_eq!(details["text"]["title"], "Allow it?");
            let always = Answer {
                remember: true,
                ..Answer::default()
            };
            assert!(bed.questions.answer(&question_handle(REQUEST), always));
        };
        let (reply, ()) = tokio::join!(
            access_dialog_with(&bed.frontend, REQUEST, RECORDER, icon, "Allow it?"),
            answering
        );
        assert_eq!(reply.expect("replied").0, 0);
        assert!(bed.portal.consents().standing().is_empty(), "nothing kept");
    }
    // The same app's camera is the typed ask the generic one is not.
    let answering = async {
        asked(&bed.questions, &question_handle(REQUEST)).await;
        let (_, details) = card(&bed, REQUEST);
        assert_eq!(details["capability"], "camera");
        assert!(bed.questions.decline(&question_handle(REQUEST)));
    };
    let _ = tokio::join!(
        access_dialog_with(&bed.frontend, REQUEST, RECORDER, CAMERA_ICON, "Allow it?"),
        answering
    );
}

/// The frontend words the same camera ask differently from one call to the next; the second still
/// waits on the first card and has its answer.
#[tokio::test(flavor = "multi_thread")]
async fn a_repeated_typed_ask_joins_the_first_card() {
    let bed = bed().await;
    let first = "/org/freedesktop/portal/desktop/request/1_9/a";
    let second = "/org/freedesktop/portal/desktop/request/1_9/b";
    let repeating = async {
        asked(&bed.questions, &question_handle(first)).await;
        let answering = async {
            served(&bed.frontend, second).await;
            let pending = bed.questions.pending();
            assert_eq!(pending.len(), 1, "a second card: {pending:?}");
            assert!(
                bed.questions
                    .answer(&question_handle(first), Answer::default())
            );
        };
        let ask = "Allow Recorder to Use the Camera?";
        tokio::join!(
            access_dialog_with(&bed.frontend, second, RECORDER, CAMERA_ICON, ask),
            answering
        )
        .0
    };
    let ask = "Allow Apps to Use the Camera?";
    let (one, two) = tokio::join!(
        access_dialog_with(&bed.frontend, first, RECORDER, CAMERA_ICON, ask),
        repeating
    );
    assert_eq!(one.expect("replied").0, 0);
    assert_eq!(
        two.expect("replied").0,
        0,
        "the repeat has the first answer"
    );
}
