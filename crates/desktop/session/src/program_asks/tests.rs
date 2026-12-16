//! A program's question as the person meets it: raised by the session through the device's
//! dispatch, kept there as its asked record in a real [`AskedStore`], answered by that record's
//! `resolve` as the asking view calls it, and handed back to the program that waits. The device's
//! dispatch here does what the device's does with a call its provider refuses for want of the
//! person's yes: it keeps the call in its asked record, and on approve sends the same call back
//! with the person's answer.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "in a test these are the assertion"
)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use tilo_actions::remote::asked::{
    Asked, AskedDispatch, AskedKeeping, AskedRecords, KeptAsk, KeptParts, Offer, RecordRef, Resolve,
};
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, Completer,
    InvocationReceipt, InvocationState, InvokeRequest, Pending, ReceiptStatus, pending,
};
use tilo_actions::{InvocationId, InvocationUpdate};
use tilo_remote_actions::asked::AskedStore;

use super::{Dispatch, ProgramAsks};

/// The person the questions ask, and the device they sit at.
const ADA: [u8; 32] = [1; 32];
const DEVICE: [u8; 32] = [3; 32];
const WORKSPACE: &str = "home";
const WAIT: Duration = Duration::from_secs(10);
/// What the person types, which reaches the program and nothing else.
const SECRET: &str = "correct horse battery staple";

/// Ada at this device: who answers, and whose call the session's question is.
fn ada() -> Caller {
    Caller::authenticated(ADA, DEVICE).in_workspace(WORKSPACE)
}

/// What the device keeps of the records that wait, across restarts.
#[derive(Default)]
struct Kept(Mutex<Vec<KeptAsk>>);

impl AskedKeeping for Kept {
    fn keep(&self, ask: &KeptAsk, _parts: KeptParts) {
        // This test's host keeps the whole call as it stands, marks and all.
        let mut kept = self.0.lock().unwrap();
        kept.retain(|kept| kept.at != ask.at);
        kept.push(ask.clone());
    }

    fn forget(&self, at: &RecordRef) {
        self.0.lock().unwrap().retain(|kept| kept.at != *at);
    }
}

/// The device's dispatch of the session's own calls: each sent to the session's provider, kept
/// in its asked record when the provider asks for the person's yes, and followed to its end.
struct Device {
    me: Weak<Self>,
    asks: ProgramAsks,
    store: Arc<AskedStore>,
    kept: Arc<Kept>,
    records: Mutex<Option<Arc<dyn AskedRecords>>>,
    /// The workspace each question was raised in, in order.
    raised_in: Mutex<Vec<String>>,
    states: Mutex<HashMap<InvocationId, InvocationUpdate>>,
    changes: Mutex<Vec<Completer<()>>>,
    /// What the device waits for, once the session's provider asked for the person's yes, before
    /// it keeps the next call as its asked record, when a test says when.
    keeps: Mutex<Option<Pending<()>>>,
    /// A test can hold the waiting receipt after the record becomes answerable.
    receipt: Mutex<Option<Pending<()>>>,
    /// Whether the session's provider was asked about a call the device then waits to keep.
    waits_to_keep: AtomicBool,
    /// Whether the device's dispatch is up: a device's dispatch comes up after the shell's link,
    /// and a call before that is answered as the device answers one that early.
    up: AtomicBool,
    /// Moves as the dispatch comes up or a provider it serves is offered: what a shell waits on
    /// instead of a clock.
    moved: tokio::sync::watch::Sender<u64>,
    /// How many calls the device was asked, refused ones included.
    puts: AtomicUsize,
    /// How many calls the device answered while it was not up.
    not_up: AtomicUsize,
    /// How many calls the device took up to the end: kept, or refused.
    taken_up: AtomicUsize,
}

impl Device {
    fn start(asks: &ProgramAsks) -> Arc<Self> {
        let kept = Arc::new(Kept::default());
        let store = AskedStore::opened(
            None,
            Some(Arc::clone(&kept) as Arc<dyn AskedKeeping>),
            Vec::new(),
        )
        .expect("the store keeps what waits");
        store.asks_on(&DEVICE);
        let device = Arc::new_cyclic(|me| Self {
            me: me.clone(),
            asks: asks.clone(),
            store,
            kept,
            records: Mutex::default(),
            raised_in: Mutex::default(),
            states: Mutex::default(),
            changes: Mutex::default(),
            keeps: Mutex::default(),
            receipt: Mutex::default(),
            waits_to_keep: AtomicBool::default(),
            up: AtomicBool::new(true),
            moved: tokio::sync::watch::channel(0).0,
            puts: AtomicUsize::default(),
            not_up: AtomicUsize::default(),
            taken_up: AtomicUsize::default(),
        });
        let dispatch: Weak<dyn AskedDispatch> = Arc::downgrade(&device) as Weak<dyn AskedDispatch>;
        *device.records.lock().unwrap() = Some(device.store.for_dispatch("device", dispatch));
        asks.reach(Dispatch {
            actions: Arc::clone(&device) as Arc<dyn ActionProvider + Send + Sync>,
            caller: Caller::local_system(),
        });
        device
    }

    /// The dispatch comes up now, and every wait on its move goes.
    fn comes_up(&self) {
        self.up.store(true, Ordering::SeqCst);
        self.moved
            .send_modify(|moved| *moved = moved.wrapping_add(1));
    }

    /// The dispatch moves: it serves calls now, or a provider it serves was offered.
    fn moved(&self) -> Pending<()> {
        let mut seen = self.moved.subscribe();
        let (done, moved) = pending();
        tokio::spawn(async move {
            if seen.changed().await.is_ok() {
                done.complete(());
            }
        });
        moved
    }

    /// The call `invocation` stands as `update` now.
    fn stands(&self, invocation: InvocationId, update: InvocationUpdate) {
        // write_asked wakes the resolver before the waiting receipt is ready.
        // As in DeviceWork::keep_asked, an answer already recorded must win.
        let mut states = self.states.lock().unwrap();
        if matches!(update, InvocationUpdate::Accepted { .. }) {
            states.entry(invocation).or_insert(update);
        } else {
            states.insert(invocation, update);
        }
        drop(states);
        let changes = std::mem::take(&mut *self.changes.lock().unwrap());
        for change in changes {
            change.complete(());
        }
    }

    /// What waits for Ada now, once something does.
    async fn asked(&self) -> Asked {
        tokio::time::timeout(WAIT, async {
            loop {
                let changed = self.store.changed();
                if let Some(asked) = self.waiting().into_iter().next() {
                    return asked;
                }
                changed.await;
            }
        })
        .await
        .expect("the question is asked within the wait")
    }

    fn waiting(&self) -> Vec<Asked> {
        self.records
            .lock()
            .unwrap()
            .as_ref()
            .expect("the records are written")
            .asked_of(&ADA)
    }

    /// Ada answers `asked` as the asking view does: its record's own `resolve`.
    async fn resolve(&self, asked: &Asked, answer: Resolve) -> Result<(), ActionCallError> {
        self.store
            .resolve(&asked.record, &ada(), &answer)
            .await
            .expect("the record's dispatch answers")
    }

    /// Everything the device keeps or shows of the records, as text: where a secret must never be.
    fn everything_kept(&self) -> String {
        let kept: Vec<serde_json::Value> = self
            .kept
            .0
            .lock()
            .unwrap()
            .iter()
            .map(|ask| serde_json::to_value(ask).unwrap())
            .collect();
        let rows: Vec<serde_json::Value> = self
            .store
            .waiting_in(WORKSPACE)
            .iter()
            .map(|row| serde_json::to_value(&row.asked).unwrap())
            .collect();
        format!("{kept:?} {rows:?}")
    }
}

impl ActionProvider for Device {
    fn query(
        &self,
        _: &Caller,
        _: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        Pending::ready(Ok(CataloguePage::default()))
    }

    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        self.puts.fetch_add(1, Ordering::SeqCst);
        // A device's dispatch comes up after its shell's link: what it answers a call asked
        // before then, in its own words.
        if !self.up.load(Ordering::SeqCst) {
            self.not_up.fetch_add(1, Ordering::SeqCst);
            return Pending::ready(Err(ActionCallError::Unavailable {
                reason: "this device's dispatch is not up yet".to_owned(),
            }));
        }
        // As the device's shell does, a call that names no workspace is refused: an asked record
        // is kept by one.
        let Some(workspace) = caller.workspace().map(str::to_owned) else {
            return Pending::ready(Err(ActionCallError::Refused {
                reason: "the shell calls that in a workspace, and named none".into(),
            }));
        };
        self.raised_in.lock().unwrap().push(workspace.clone());
        let invocation = request.invocation;
        let records = self.records.lock().unwrap().clone().expect("records");
        let (done, answer) = pending();
        let device = self.states_handle();
        let keeps = self.keeps.lock().unwrap().take();
        let release = self.receipt.lock().unwrap().take();
        let me = self.me.clone();
        self.asks.invoke(&ada(), request.clone()).then(move |sent| {
            let waiting = me.clone();
            let keep = move || {
                let receipt = match sent {
                    Some(Err(ActionCallError::ConfirmationRequired(facts))) => {
                        match records.write_asked(&workspace, &ada(), &request, &facts) {
                            Ok(_) => Ok(InvocationReceipt {
                                invocation,
                                status: ReceiptStatus::Accepted,
                            }),
                            Err(reason) => Err(ActionCallError::Refused { reason }),
                        }
                    }
                    Some(other) => other,
                    None => Err(ActionCallError::Refused {
                        reason: "the provider went away".to_owned(),
                    }),
                };
                let publish = move || {
                    if matches!(
                        &receipt,
                        Ok(InvocationReceipt {
                            status: ReceiptStatus::Accepted,
                            ..
                        })
                    ) {
                        device(invocation, InvocationUpdate::Accepted { invocation });
                    }
                    if let Some(me) = me.upgrade() {
                        me.taken_up.fetch_add(1, Ordering::SeqCst);
                    }
                    done.complete(receipt);
                };
                match release {
                    Some(ready) => ready.then(move |_| publish()),
                    None => publish(),
                }
            };
            match keeps {
                Some(keeps) => {
                    if let Some(me) = waiting.upgrade() {
                        me.waits_to_keep.store(true, Ordering::SeqCst);
                    }
                    keeps.then(move |_| keep());
                }
                None => keep(),
            }
        });
        answer
    }

    fn observe(&self, _: &Caller, id: &InvocationId) -> Option<InvocationState> {
        self.states
            .lock()
            .unwrap()
            .get(id)
            .map(|update| InvocationState::new(*id, update.clone()))
    }

    /// The next change of the call, or at once where it ended since its caller last looked: an
    /// end told between the caller's look and this wait is not waited past.
    fn next_change(&self, _: &Caller, id: &InvocationId) -> Option<Pending<()>> {
        let (done, change) = pending();
        let states = self.states.lock().unwrap();
        let ended = states.get(id).is_some_and(|update| {
            matches!(
                update,
                InvocationUpdate::Succeeded { .. }
                    | InvocationUpdate::Failed { .. }
                    | InvocationUpdate::Cancelled { .. }
            )
        });
        if ended {
            drop(states);
            done.complete(());
        } else {
            self.changes.lock().unwrap().push(done);
            drop(states);
        }
        Some(change)
    }

    /// The session takes its question back: its record is withdrawn, and the call ends. A call
    /// the device has not kept yet is none it knows, as the device's dispatch answers.
    fn cancel(&self, _: &Caller, id: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        if !self.states.lock().unwrap().contains_key(id) {
            return Pending::ready(Err(ActionCallError::UnknownInvocation));
        }
        if let Some(at) = self.store.record(&id.0.to_string()) {
            self.store
                .withdraw(&at, "Whoever asked took the question back");
        }
        self.stands(
            *id,
            InvocationUpdate::Cancelled {
                invocation: *id,
                message: None,
            },
        );
        Pending::ready(Ok(()))
    }

    /// The dispatch's next move: the test brings it up, or offers a provider again.
    fn session_state_changed(&self, _: &Caller) -> Option<Pending<()>> {
        Some(self.moved())
    }
}

impl Device {
    /// Where the outcome of a call is told, from a callback that outlives the borrow.
    fn states_handle(&self) -> impl Fn(InvocationId, InvocationUpdate) + Send + 'static {
        let device = self.me.clone();
        move |invocation, update| {
            if let Some(device) = device.upgrade() {
                device.stands(invocation, update);
            }
        }
    }
}

impl AskedDispatch for Device {
    fn context(&self, _: InvocationId) -> serde_json::Value {
        serde_json::Value::Null
    }

    /// The person approved: the same call goes back to the session, carrying their answer.
    fn readmit(
        &self,
        caller: &Caller,
        request: InvokeRequest,
        _: &serde_json::Value,
    ) -> Result<(), ActionCallError> {
        let invocation = request.invocation;
        let device = self.states_handle();
        self.asks.invoke(caller, request).then(move |ran| {
            let update = match ran {
                Some(Ok(_)) => InvocationUpdate::Succeeded {
                    invocation,
                    output: tilo_actions::ActionOutput::default(),
                },
                Some(Err(error)) => {
                    crate::surfaces::outcome(invocation, &ReceiptStatus::Rejected { error })
                        .expect("a rejected receipt says what failed")
                }
                None => InvocationUpdate::Cancelled {
                    invocation,
                    message: None,
                },
            };
            device(invocation, update);
        });
        Ok(())
    }

    fn declined(&self, _: &Caller, invocation: InvocationId) -> Result<(), ActionCallError> {
        self.stands(
            invocation,
            InvocationUpdate::Cancelled {
                invocation,
                message: None,
            },
        );
        Ok(())
    }
}

/// The session's side of the programs' questions, and the device it raises them through, with
/// [`WORKSPACE`] in front.
fn session() -> (tilo_service::AskSender, Arc<Device>) {
    let (sender, receiver) = tilo_service::asks::channel();
    let asks = ProgramAsks::over(&receiver, tokio::runtime::Handle::current(), || {});
    asks.in_front(Some(WORKSPACE.to_owned()));
    (sender, Device::start(&asks))
}

impl Device {
    /// The workspaces the questions were raised in so far.
    fn raised_in(&self) -> Vec<String> {
        self.raised_in.lock().unwrap().clone()
    }
}

/// What an app that starts in `workspace` asks before it first reaches the network.
fn network_question(workspace: &str, app: &str) -> tilo_service::Question {
    tilo_service::Question {
        handle: format!("{}:{workspace}:{app}", crate::network_reach::KIND),
        kind: crate::network_reach::KIND.into(),
        app_id: Some(app.into()),
        label: "YouTube".into(),
        details: serde_json::to_value(crate::network_reach::ReachQuestion {
            hosts: vec!["*.youtube.com".into(), "*.googlevideo.com".into()],
            calls: false,
        })
        .unwrap(),
    }
}

fn approve(typed: &[&str]) -> Resolve {
    Resolve {
        resolution: Offer::Approve,
        typed: typed.iter().map(|typed| (*typed).to_owned()).collect(),
        ..Resolve::default()
    }
}

fn polkit_prompt() -> tilo_polkit_agent::PromptView {
    tilo_polkit_agent::PromptView {
        message: "Authentication is required to install software".into(),
        action_id: "org.freedesktop.packagekit.package-install".into(),
        identities: vec!["ada".into()],
        identity: 0,
        prompt: "Password: ".into(),
        echo: false,
        notice: None,
    }
}

/// polkit asks for a password: the person is asked through an asked record that takes it in
/// secret, and what they type reaches polkit's agent alone, never the record or what the device
/// keeps of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_polkit_password_reaches_the_agent_and_nowhere_else() {
    use tilo_polkit_agent::service::Sheets as _;
    let (sender, device) = session();
    let sheets = tilo_polkit_agent::questions::QuestionSheets::new(sender);
    let answer = sheets.ask("polkit-1", polkit_prompt());
    let asked = device.asked().await;
    assert_eq!(asked.facts.takes.len(), 1, "{asked:?}");
    assert_eq!(asked.facts.name, "Authenticate");
    assert_eq!(asked.facts.decline.as_deref(), Some("Cancel"));
    assert_eq!(asked.facts.takes[0].label, "Password");
    assert!(asked.facts.takes[0].secret, "the password is a secret");
    assert_eq!(
        asked.record.device.as_deref(),
        Some(hex::encode(DEVICE).as_str()),
        "a secret is answered only where it was asked"
    );
    device.resolve(&asked, approve(&[SECRET])).await.unwrap();
    let answered = tokio::time::timeout(WAIT, answer)
        .await
        .expect("polkit is answered")
        .expect("the person allowed it");
    assert_eq!(answered.secret, SECRET);
    assert_eq!(answered.identity, 0);
    assert!(
        !device.everything_kept().contains(SECRET),
        "the password is in no record: {}",
        device.everything_kept()
    );
    assert!(device.waiting().is_empty(), "nothing waits once answered");
}

/// A network asks for its Wi-Fi password: typed into the record's secret take, it reaches
/// `NetworkManager`'s agent, and no record keeps it.
#[tokio::test(flavor = "multi_thread")]
async fn a_wifi_password_reaches_the_network_and_nowhere_else() {
    use tilo_network_secret_agent::questions::{
        FieldDetails, FieldRule, KIND, SecretsDetails, Text,
    };
    let (sender, device) = session();
    let details = SecretsDetails {
        network: Some("Cafe".into()),
        title: Text::Verbatim("Join Cafe".into()),
        detail: Vec::new(),
        fields: vec![FieldDetails {
            key: "psk".into(),
            label: Text::Verbatim("Password".into()),
            masked: true,
            required: true,
            initial: String::new(),
            rule: FieldRule::WpaPassphrase,
        }],
        remember: None,
        sim: None,
        refusal: None,
    };
    let answer = sender.ask(tilo_service::Question {
        handle: "wifi-1".into(),
        kind: KIND.into(),
        app_id: None,
        label: "Cafe".into(),
        details: serde_json::to_value(details).unwrap(),
    });
    let asked = device.asked().await;
    assert_eq!(asked.facts.on.as_deref(), Some("Cafe"));
    assert!(asked.facts.takes.iter().all(|take| take.secret));
    device.resolve(&asked, approve(&[SECRET])).await.unwrap();
    let answered = tokio::time::timeout(WAIT, answer)
        .await
        .expect("the network is answered")
        .expect("the person answered");
    assert_eq!(
        answered
            .values
            .iter()
            .map(|value| value.as_str())
            .collect::<Vec<_>>(),
        [SECRET]
    );
    assert!(!device.everything_kept().contains(SECRET));
}

/// Declining refuses: polkit is told no, and nothing waits.
#[tokio::test(flavor = "multi_thread")]
async fn declining_refuses() {
    use tilo_polkit_agent::service::Sheets as _;
    let (sender, device) = session();
    let sheets = tilo_polkit_agent::questions::QuestionSheets::new(sender);
    let answer = sheets.ask("polkit-2", polkit_prompt());
    let asked = device.asked().await;
    device
        .resolve(
            &asked,
            Resolve {
                resolution: Offer::Decline,
                ..Resolve::default()
            },
        )
        .await
        .unwrap();
    let answered = tokio::time::timeout(WAIT, answer)
        .await
        .expect("polkit is told");
    assert!(answered.is_none(), "a declined question is no answer");
    assert!(device.waiting().is_empty());
}

/// An app asks through the portal to record the screen: the person is asked with the
/// durations they may allow it for, and the one they pick is what the portal keeps.
#[tokio::test(flavor = "multi_thread")]
async fn a_portal_request_asks_and_is_answered() {
    use tilo_capabilities::DeviceCap;
    use tilo_portal::consent::{AccessQuestion, Consents};
    let (sender, device) = session();
    let consents = Consents::new(
        sender,
        tilo_capabilities::device_answers::DeviceGrants::unkept(),
    );
    let caller = tilo_portal::PortalCaller::new("org.example.Recorder");
    let question = AccessQuestion {
        capability: "screencast".into(),
        reason: None,
        may_remember: true,
        text: None,
    };
    let deciding = consents.decide(&caller, "portal-1", DeviceCap::Screen, question);
    let answering = async {
        let asked = device.asked().await;
        assert!(asked.facts.choices.len() >= 2, "{:?}", asked.facts.choices);
        // The second offered duration: for as long as this session lasts.
        device
            .resolve(
                &asked,
                Resolve {
                    resolution: Offer::Approve,
                    choice: Some(1),
                    ..Resolve::default()
                },
            )
            .await
            .unwrap();
    };
    let (decided, ()) = tokio::time::timeout(WAIT, async { tokio::join!(deciding, answering) })
        .await
        .expect("the portal is answered");
    assert!(decided.is_ok(), "the person allowed it");
    assert!(
        consents.allowed(&caller, DeviceCap::Screen),
        "allowed for the session, it is not asked again"
    );
}

/// The program that asked goes away (polkit cancels, the process exits): its question is taken
/// back, and its record stops waiting.
#[tokio::test(flavor = "multi_thread")]
async fn the_asker_going_away_withdraws_its_record() {
    let (sender, device) = session();
    let answer = sender.ask(tilo_service::Question {
        handle: "polkit-3".into(),
        kind: tilo_polkit_agent::questions::KIND.into(),
        app_id: None,
        label: "Install".into(),
        details: serde_json::to_value(tilo_polkit_agent::questions::AuthenticateDetails::from(
            polkit_prompt(),
        ))
        .unwrap(),
    });
    let asked = device.asked().await;
    drop(answer);
    tokio::time::timeout(WAIT, async {
        loop {
            let changed = device.store.changed();
            if device.waiting().is_empty() {
                return;
            }
            changed.await;
        }
    })
    .await
    .expect("the record stops waiting once its asker is gone");
    let refused = device.resolve(&asked, approve(&[SECRET])).await;
    assert!(refused.is_err(), "a withdrawn question takes no answer");
}

/// A question answered where it was asked while it is still being put (the system's sheet, before
/// the dispatch kept its call) leaves nothing waiting: the record its call is kept as ends with
/// it, and the program has the answer it was given.
#[tokio::test(flavor = "multi_thread")]
async fn a_question_answered_while_it_is_put_leaves_nothing_waiting() {
    let (sender, receiver) = tilo_service::asks::channel();
    let asks = ProgramAsks::over(&receiver, tokio::runtime::Handle::current(), || {});
    asks.in_front(Some(WORKSPACE.to_owned()));
    let device = Device::start(&asks);
    let (keep, kept) = pending();
    *device.keeps.lock().unwrap() = Some(kept);

    let question = network_question(WORKSPACE, "so.tilo.browser");
    let handle = question.handle.clone();
    let answer = sender.ask(question);
    // The session put it, and asked for the person's yes: the device has yet to keep its call.
    tokio::time::timeout(WAIT, async {
        while !device.waits_to_keep.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the question is put");
    let allowed = tilo_service::Answer {
        choice: Some(0),
        ..tilo_service::Answer::default()
    };
    assert!(
        receiver.answer(&handle, allowed),
        "the question takes its answer"
    );
    assert!(
        !asks.inner.raised.lock().unwrap().contains_key(&handle),
        "the answered question is taken back"
    );
    keep.complete(());

    assert_eq!(
        tokio::time::timeout(WAIT, answer)
            .await
            .expect("the program is answered")
            .and_then(|answer| answer.choice),
        Some(0),
        "the program has the answer it was given"
    );
    // The call kept after the answer ends, and with it its record.
    tokio::time::timeout(WAIT, async {
        loop {
            let ended = device
                .states
                .lock()
                .unwrap()
                .values()
                .all(|update| matches!(update, InvocationUpdate::Cancelled { .. }));
            if device.taken_up.load(Ordering::SeqCst) == 1 && ended && device.waiting().is_empty() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("nothing is left waiting for the person");
}

/// Verifying a receiver of another person shows the file's name and the receiver's endpoint
/// exactly as it showed them, on lines that fit the card: a name or an address with no space to
/// wrap at must not run past it.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_long_name_and_an_ipv6_receiver_fit_the_verification_card() {
    use tilo_app_host::nearby_send::{VERIFY_QUESTION, VerifyQuestion};
    let (sender, device) = session();
    let name = format!("{}.txt", "contract".repeat(30));
    let endpoint = format!("AirDrop · [2001:db8:{}]:443", "ab".repeat(24));
    let verifying = VerifyQuestion {
        name: name.clone(),
        bytes: 40_000,
        endpoint: endpoint.clone(),
        certificate: "cd".repeat(32),
    };
    let answer = sender.ask(tilo_service::Question {
        handle: "airdrop:1".into(),
        kind: VERIFY_QUESTION.into(),
        app_id: None,
        label: endpoint.clone(),
        details: serde_json::to_value(verifying).unwrap(),
    });
    let asked = device.asked().await;
    let detail = asked
        .facts
        .facts
        .iter()
        .map(|fact| fact.value.clone())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        detail.replace('\n', "").contains(&name),
        "the name is whole: {detail}"
    );
    assert!(
        detail.replace('\n', "").contains(&endpoint),
        "the endpoint is whole: {detail}"
    );
    let longest = detail
        .split_whitespace()
        .map(|word| word.chars().count())
        .max()
        .unwrap_or(0);
    assert!(
        longest <= 32,
        "no unbroken run outruns the card, and {longest} does: {detail}"
    );
    let fingerprint = asked.facts.takes.first().expect("a fingerprint to type");
    assert!(
        !fingerprint.secret,
        "the fingerprint is read as it is typed"
    );
    drop(answer);
}

/// An app asks whether it may reach the internet before it first starts in its workspace: the
/// person is asked there, not in the workspace in front, and allowing it answers the launch that
/// waits.
#[tokio::test(flavor = "multi_thread")]
async fn an_apps_network_question_is_asked_in_its_workspace_and_allowed() {
    let (sender, device) = session();
    let answer = sender
        .in_workspace("tube")
        .ask(network_question("tube", "so.tilo.tube"));
    let asked = device.asked().await;
    assert_eq!(device.raised_in(), ["tube"]);
    assert_eq!(
        asked.facts.name, "Allow",
        "the person's yes is the permission it is, never the call's own `answer`"
    );
    let sites = asked.facts.facts.iter().skip(1).count();
    assert_eq!(sites, 2, "each site is shown: {asked:?}");
    device.resolve(&asked, approve(&[])).await.unwrap();
    tokio::time::timeout(WAIT, answer)
        .await
        .expect("the launch is answered")
        .expect("the person allowed it");
}

/// Denying an app the internet tells its launch no.
#[tokio::test(flavor = "multi_thread")]
async fn an_apps_network_question_denied_is_no() {
    let (sender, device) = session();
    let answer = sender
        .in_workspace("tube")
        .ask(network_question("tube", "so.tilo.tube"));
    let asked = device.asked().await;
    device
        .resolve(
            &asked,
            Resolve {
                resolution: Offer::Decline,
                ..Resolve::default()
            },
        )
        .await
        .unwrap();
    let answered = tokio::time::timeout(WAIT, answer)
        .await
        .expect("the launch is told");
    assert!(answered.is_none(), "a denied app reaches nothing");
}

/// The person can answer an already visible record before the device
/// hands the original caller its receipt. The late receipt must not
/// bring the request back or leave the program waiting.
#[tokio::test]
async fn an_immediate_network_denial_survives_a_late_waiting_receipt() {
    let (sender, device) = session();
    let (release, held) = pending();
    *device.receipt.lock().unwrap() = Some(held);
    let answer = sender
        .in_workspace("tube")
        .ask(network_question("tube", "so.tilo.tube"));
    let asked = device.asked().await;
    device
        .resolve(
            &asked,
            Resolve {
                resolution: Offer::Decline,
                ..Resolve::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(device.taken_up.load(Ordering::SeqCst), 0);
    let cancelled = || {
        let calls = device.states.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert!(matches!(
            calls.values().next(),
            Some(InvocationUpdate::Cancelled { .. })
        ));
        drop(calls);
    };
    cancelled();
    release.complete(());
    assert!(tokio::time::timeout(WAIT, answer).await.unwrap().is_none());
    assert_eq!(device.taken_up.load(Ordering::SeqCst), 1);
    cancelled();
    assert!(device.waiting().is_empty());
}

/// Whether `future` has resolved yet, without waiting on it.
fn settled(future: &mut (impl std::future::Future + Unpin)) -> bool {
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    std::future::Future::poll(std::pin::Pin::new(future), &mut context).is_ready()
}

/// A question the device's dispatch cannot take yet waits for the dispatch to move, never on a
/// clock: it is put once, nothing asks again while the dispatch is down, and it is put exactly
/// once more when the dispatch comes up, whose call the person answers.
#[tokio::test(flavor = "multi_thread")]
async fn a_question_waits_for_the_dispatch_and_is_put_once_more_when_it_comes_up() {
    let (sender, receiver) = tilo_service::asks::channel();
    let asks = ProgramAsks::over(&receiver, tokio::runtime::Handle::current(), || {});
    asks.in_front(Some(WORKSPACE.to_owned()));
    let device = Device::start(&asks);
    device.up.store(false, Ordering::SeqCst);
    let question = network_question("tube", "so.tilo.tube");
    let handle = question.handle.clone();
    let mut answer = sender.in_workspace("tube").ask(question);
    // The session puts it once, and the dispatch answers it is not up yet: no answer the person
    // gave, so the question waits for the dispatch to move.
    tokio::time::timeout(WAIT, async {
        while device.not_up.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("the question is put");
    // Nothing asks again while the dispatch is down: the question waits on its move, not a clock.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        device.puts.load(Ordering::SeqCst),
        1,
        "a question the dispatch cannot take waits for it instead of being put again and again"
    );
    assert!(
        receiver.question(&handle).is_some(),
        "the person is still asked: no answer they did not give ended the question"
    );
    assert!(
        !settled(&mut answer),
        "the program waits for the person, and is told nothing yet"
    );

    // The dispatch comes up: the question is put exactly once more, and the person's yes reaches
    // the program that waits.
    device.comes_up();
    let asked = device.asked().await;
    assert_eq!(
        device.puts.load(Ordering::SeqCst),
        2,
        "the question is put once more when the dispatch moves"
    );
    device.resolve(&asked, approve(&[])).await.unwrap();
    let answered = tokio::time::timeout(WAIT, answer)
        .await
        .expect("the program is answered")
        .expect("the person allowed it");
    assert!(
        answered.values.is_empty(),
        "the question takes nothing typed"
    );
}

/// An agent that disconnects while dispatch is unavailable withdraws the
/// original question. Switching workspaces afterwards cannot revive it.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_left_while_dispatch_was_down_is_not_asked_about_again() {
    let (sender, receiver) = tilo_service::asks::channel();
    let asks = ProgramAsks::over(&receiver, tokio::runtime::Handle::current(), || {});
    asks.in_front(Some("personal".to_owned()));
    let device = Device::start(&asks);
    device.up.store(false, Ordering::SeqCst);
    let programs = crate::app_socket::Programs::new(
        Some(sender.clone()),
        tilo_capabilities::device_answers::DeviceGrants::unkept(),
    );
    let (client, stream) = std::os::unix::net::UnixStream::pair().unwrap();
    let run = peer_facts::facts(&stream).unwrap().process().unwrap();
    let card = crate::app_socket::AgentRequest {
        workspace: WORKSPACE,
        destination: Some("Studio"),
        card: crate::agent_admission::Admission::new("Project", "Editor", None),
    };
    let mut waiting = Box::pin(programs.admit(&stream, &run, None, Some(card)));
    assert!(!settled(&mut waiting));
    tokio::time::timeout(WAIT, async {
        while device.not_up.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the first question reached the unavailable dispatch");
    let abandoned = receiver.pending().pop().unwrap();
    assert_eq!(
        receiver.workspace_of(&abandoned.handle).as_deref(),
        Some(WORKSPACE)
    );
    drop(client);
    assert!(tokio::time::timeout(WAIT, waiting).await.unwrap().is_none());
    assert!(receiver.pending().is_empty());
    asks.in_front(Some(WORKSPACE.to_owned()));
    device.comes_up();
    let fresh = sender.ask(network_question(WORKSPACE, "so.tilo.tube"));
    let asked = device.asked().await;
    assert_eq!(device.puts.load(Ordering::SeqCst), 2);
    assert_eq!(device.waiting().len(), 1);
    assert!(!receiver.decline(&abandoned.handle));
    device.resolve(&asked, approve(&[])).await.unwrap();
    assert!(tokio::time::timeout(WAIT, fresh).await.unwrap().is_some());
}

#[tokio::test]
async fn declining_an_unsupported_prompt_can_reenter_the_question_list() {
    let (sender, device) = session();
    let mut unsupported = network_question(WORKSPACE, "so.tilo.tube");
    unsupported.kind = "test.unavailable".into();
    // Declining it synchronously calls the same receiver's change handler.
    assert!(sender.ask(unsupported).await.is_none());
    let answer = sender.ask(network_question(WORKSPACE, "so.tilo.tube"));
    let asked = device.asked().await;
    assert_eq!(device.puts.load(Ordering::SeqCst), 1);
    device.resolve(&asked, approve(&[])).await.unwrap();
    assert!(tokio::time::timeout(WAIT, answer).await.unwrap().is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_delayed_retry_cannot_remove_its_replacement_question() {
    let (sender, receiver) = tilo_service::asks::channel();
    let asks = ProgramAsks::over(&receiver, tokio::runtime::Handle::current(), || {});
    asks.in_front(Some(WORKSPACE.to_owned()));
    let device = Device::start(&asks);
    device.up.store(false, Ordering::SeqCst);
    let mut question = network_question(WORKSPACE, "so.tilo.tube");
    let handle = question.handle.clone();
    let first = sender.ask(question.clone());
    let refused = async |count| {
        tokio::time::timeout(WAIT, async {
            while device.not_up.load(Ordering::SeqCst) < count {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    };
    refused(1).await;
    let original = asks
        .inner
        .raised
        .lock()
        .unwrap()
        .get(&handle)
        .unwrap()
        .invocation;
    question.label = "Updated request".into();
    let current = sender.ask(question.clone());
    assert!(first.await.is_none());
    refused(2).await;
    // The old dispatch's answer cannot take back the new card.
    asks.ended(&handle, original);
    assert_eq!(receiver.question(&handle), Some(question));
    device.comes_up();
    let asked = device.asked().await;
    assert_eq!(device.puts.load(Ordering::SeqCst), 3);
    assert_eq!(device.waiting().len(), 1);
    device.resolve(&asked, approve(&[])).await.unwrap();
    assert!(tokio::time::timeout(WAIT, current).await.unwrap().is_some());
}

/// polkit asks for no workspace: its question is asked in the workspace in front, and one asked
/// while none is in front waits until one is.
#[tokio::test(flavor = "multi_thread")]
async fn a_question_of_no_workspace_is_asked_in_the_one_in_front() {
    use tilo_polkit_agent::service::Sheets as _;
    let (sender, receiver) = tilo_service::asks::channel();
    let asks = ProgramAsks::over(&receiver, tokio::runtime::Handle::current(), || {});
    let device = Device::start(&asks);
    let sheets = tilo_polkit_agent::questions::QuestionSheets::new(sender);
    let _answer = sheets.ask("polkit-4", polkit_prompt());
    tokio::task::yield_now().await;
    assert!(
        device.raised_in().is_empty(),
        "nothing is in front to ask in"
    );
    asks.in_front(Some(WORKSPACE.to_owned()));
    let asked = device.asked().await;
    assert_eq!(device.raised_in(), [WORKSPACE]);
    assert_eq!(device.store.waiting_in(WORKSPACE).len(), 1, "{asked:?}");
}

/// A program of one workspace cannot have its question asked in another: whatever it names, it
/// is raised in the workspace its sender is bound to.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_cannot_ask_in_another_workspace() {
    let (sender, device) = session();
    let _answer = sender
        .in_workspace("ours")
        .ask(network_question("theirs", "so.example.app"));
    device.asked().await;
    assert_eq!(device.raised_in(), ["ours"]);
    assert!(device.store.waiting_in("theirs").is_empty());
    assert_eq!(device.store.waiting_in("ours").len(), 1);
}

/// Opening a file starts in the person's home. Saving starts in the
/// requesting workspace's mounted folder when that folder is available.
#[tokio::test(flavor = "multi_thread")]
async fn a_files_question_opens_in_the_workspaces_folder() {
    use tilo_portal::file_chooser::{FILE_CHOOSER_QUESTION, FileChooserQuestion};

    let mount = tempfile::tempdir().expect("a mount to serve");
    let folder = mount.path().join(".workspaces").join(WORKSPACE);
    std::fs::create_dir_all(&folder).expect("the workspace's folder");
    let mut scoped = tilo_test_env::ScopedEnv::new();
    scoped.set("TILO_WORKSPACE_ROOTS", mount.path());
    for (save, expected) in [(false, tilo_paths::home()), (true, Some(folder))] {
        let (sender, device) = session();
        let _answer = sender.ask(tilo_service::Question {
            handle: "portal-files-1".into(),
            kind: FILE_CHOOSER_QUESTION.into(),
            app_id: Some("org.example.Editor".into()),
            label: "org.example.Editor".into(),
            details: serde_json::to_value(FileChooserQuestion {
                save,
                ..FileChooserQuestion::default()
            })
            .unwrap(),
        });
        let asked = device.asked().await;
        let files = asked.facts.files.as_ref().expect("a files question");
        assert_eq!(
            files.folder.as_deref(),
            expected.as_ref().and_then(|path| path.to_str()),
            "the picker opens in the right folder for save={save}"
        );
        device
            .resolve(
                &asked,
                Resolve {
                    resolution: Offer::Decline,
                    ..Resolve::default()
                },
            )
            .await
            .unwrap();
    }
}

/// A new agent's permissions wrap in the question above the role buttons. A returning
/// agent keeps its permissions and is admitted for a duration instead.
#[test]
fn the_card_admitting_an_agent_offers_presets_or_the_answers_it_already_holds() {
    use crate::agent_admission::Admission;
    use tilo_action_policy::agent_answers::Preset;
    use tilo_ui_base::i18n::I18nManager;
    let ask = |agent| {
        let question = tilo_service::Question {
            handle: "agent-program:1".into(),
            kind: crate::app_socket::PROGRAM_KIND.into(),
            app_id: None,
            label: "Claude Code".into(),
            details: serde_json::to_value(crate::app_socket::ProgramAsked {
                program: "/usr/bin/claude".into(),
                agent,
            })
            .unwrap(),
        };
        match super::kinds::put(&question, None, Some("Studio")) {
            Some(super::kinds::Put::Ask(raised)) => raised,
            _ => panic!("an admission is a question the person answers"),
        }
    };
    crate::i18n::ensure();
    let before = I18nManager::current_locale();
    for (locale, names, caveats) in [
        (
            "en-US",
            ["Observer", "Contributor", "Operator"],
            [
                "only read",
                "asks before acting outside",
                "confirmations still apply",
            ],
        ),
        (
            "de-DE",
            ["Beobachter", "Mitwirkender", "Betreiber"],
            [
                "nur lesen",
                "außerhalb von Tilo fragt er dich",
                "Bestätigungen bleiben bestehen",
            ],
        ),
    ] {
        I18nManager::set_locale(locale);
        let fresh = ask(Some(Admission::new("Studio", "Claude Code", None)));
        assert_eq!(fresh.facts.choices, names);
        let lines = &fresh.facts.facts;
        assert_eq!(lines.len(), 4, "one introduction and three permissions");
        assert!(lines.iter().all(|fact| fact.label.is_empty()));
        for (index, ((name, caveat), fact)) in names
            .into_iter()
            .zip(caveats)
            .zip(lines.iter().skip(1))
            .enumerate()
        {
            let description = &fact.value;
            assert!(
                description.contains(name) && description.contains(caveat),
                "{description}"
            );
            let answer = fresh
                .reply
                .answer(super::kinds::Answered {
                    choice: Some(index),
                    ..Default::default()
                })
                .unwrap();
            assert_eq!(answer.choice, Some(index), "{name}");
        }
    }
    I18nManager::set_locale(&before);

    let known = ask(Some(Admission::new(
        "Studio",
        "Claude Code",
        Some(Preset::Observer.answers()),
    )));
    let program = ask(None);
    assert_eq!(
        known.facts.choices, program.facts.choices,
        "an agent the workspace knows works here again for a time, no longer than any program's \
         yes, which lasts its login session at most"
    );
    let now = known
        .facts
        .facts
        .iter()
        .find(|fact| fact.label == crate::i18n::t("agent-admission-now"))
        .expect("what it may do now is said");
    assert_eq!(
        now.value,
        crate::agent_admission::preset_line(Preset::Observer)
    );
}

/// A package asks to run its native part: the person reads what that gives it (a process of its
/// own, the graphics card) and where they take it back, and may keep their yes beyond this session.
#[tokio::test(flavor = "multi_thread")]
async fn a_packages_native_part_is_asked_in_words_of_what_it_gets() {
    let (sender, device) = session();
    let answer = sender.ask(tilo_service::Question {
        handle: format!("{}:com.example.shapes", crate::native_part::KIND),
        kind: crate::native_part::KIND.into(),
        app_id: Some("com.example.shapes".into()),
        label: "Shapes".into(),
        details: serde_json::Value::Null,
    });
    let asked = device.asked().await;
    let said: Vec<&str> = std::iter::once(asked.facts.words.as_str())
        .chain(asked.facts.facts.iter().map(|fact| fact.value.as_str()))
        .collect();
    assert!(
        said[0].contains("wants to run its own native program on this device"),
        "{said:?}"
    );
    for words in [
        "a process of its own",
        "graphics card",
        "Settings, under Permissions",
    ] {
        assert!(
            said.iter().any(|line| line.contains(words)),
            "the question says {words:?}: {said:?}"
        );
    }
    let always = asked
        .facts
        .choices
        .iter()
        .position(|choice| choice == "Always allow")
        .expect("a yes may be kept");
    device
        .resolve(
            &asked,
            Resolve {
                resolution: Offer::Approve,
                choice: Some(always),
                ..Resolve::default()
            },
        )
        .await
        .unwrap();
    let answered = tokio::time::timeout(WAIT, answer)
        .await
        .expect("the package is answered")
        .expect("the person allowed it");
    assert_eq!(
        answered
            .choice
            .and_then(|choice| tilo_action_types::Lifetime::chosen(choice, 0)),
        Some(tilo_action_types::Lifetime::UntilRevoked),
        "the yes is kept until taken back"
    );
}
