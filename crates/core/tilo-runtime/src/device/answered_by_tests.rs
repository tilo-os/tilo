#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test fixtures: a failed step is the assertion"
)]

//! Only the person's press on the system's card answers an asked record: an app the daemon
//! started answers none, on the line its launcher hands it or from its window, whatever the
//! record asks. Another device's boot that waits for its unlock half, and a key another device
//! asks the person's root to certify, are answered in the person's shell alone.

use std::sync::{Arc, Mutex, Weak};

use tilo_action_line::LineClient;
use tilo_actions::ActionAddress;
use tilo_actions::InvocationId;
use tilo_actions::remote::asked::{AskedDispatch, AskedFacts, CONFIRMED_BY_THE_SYSTEM, RESOLVE};
use tilo_actions::remote::{
    ActionCallError, ActionProvider as _, Caller, InvocationReceipt, InvokeArgument, InvokeRequest,
    ReceiptStatus, RemoteActionTarget,
};

use crate::RuntimeServices as _;
use crate::device::services::Daemon;
use crate::device::services::tests::isolated_root;

const APP: &str = "so.tilo.example.shared-checklist";

/// A dispatch that keeps a question for the person, and notes the calls an answer handed back.
#[derive(Default)]
struct Kept {
    approved: Mutex<Vec<InvocationId>>,
}

impl AskedDispatch for Kept {
    fn context(&self, _: InvocationId) -> serde_json::Value {
        serde_json::Value::Null
    }

    fn readmit(
        &self,
        _: &Caller,
        request: InvokeRequest,
        _: &serde_json::Value,
    ) -> Result<(), ActionCallError> {
        self.approved.lock().unwrap().push(request.invocation);
        Ok(())
    }

    fn declined(&self, _: &Caller, _: InvocationId) -> Result<(), ActionCallError> {
        Ok(())
    }
}

fn call(provider: &str, resource: &str, action: &str) -> InvokeRequest {
    InvokeRequest {
        asks: false,
        on_behalf_of: None,
        invocation: InvocationId::new(),
        target: RemoteActionTarget {
            provider: provider.to_owned(),
            address: ActionAddress::new(resource, action),
        },
        argument: InvokeArgument::None,
        context: None,
        confirmation: None,
        revision: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// Another device's boot, waiting for its unlock half.
fn unlock() -> (&'static str, InvokeRequest) {
    (
        "device-unlock",
        call(
            tilo_device_identity::login::PROVIDER,
            tilo_device_identity::login::RESOURCE,
            tilo_device_identity::login::RELEASE_HALF,
        ),
    )
}

/// A key another device asks the person's root to certify.
fn certify() -> (&'static str, InvokeRequest) {
    (
        "a-key-to-certify",
        call(
            tilo_device_identity::login::PROVIDER,
            tilo_device_identity::login::RESOURCE,
            tilo_device_identity::login::CERTIFY_KEY,
        ),
    )
}

/// An ordinary call another device asks the person about.
fn plain() -> (&'static str, InvokeRequest) {
    (
        "a-note-to-delete",
        call("so.tilo.example.notes", "note-1", "delete"),
    )
}

/// Who answers, and how: handed the daemon, its person's workspace and the resolve, it answers
/// what the daemon told them.
type Answerer =
    fn(&Arc<Daemon>, &str, &InvokeRequest) -> Result<InvocationReceipt, ActionCallError>;

/// The app's own line, as the daemon hands it to the process it launched.
fn the_apps_line(
    daemon: &Arc<Daemon>,
    workspace: &str,
    resolve: &InvokeRequest,
) -> Result<InvocationReceipt, ActionCallError> {
    let app = LineClient::of_stream(
        daemon
            .app_connection_for_test(APP, workspace)
            .expect("the daemon hands the app its connection"),
    )
    .expect("the app's connection reads");
    app.invoke(
        &Caller::launched(APP).in_workspace(workspace),
        resolve.clone(),
    )
    .wait()
    .expect("the daemon answers the app")
}

/// The app's window (a tilolang app's `host.resolve`): its connection hands the call to the
/// device's app broker as the person at the window, as every way the window's call is decided
/// there does for an answer to an asked record.
fn the_apps_window(
    daemon: &Arc<Daemon>,
    workspace: &str,
    resolve: &InvokeRequest,
) -> Result<InvocationReceipt, ActionCallError> {
    let person = hex::encode(daemon.workspaces.device_cert().user_public_key);
    daemon
        .broker
        .app_action_broker()
        .expect("the device's app broker")
        .state()
        .action_invoke(
            &Caller::local_person(person).in_workspace(workspace),
            None,
            None,
            resolve,
        )
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the broker answers the window")
}

/// The person's own shell, where Tilo asks them.
fn the_persons_shell(
    daemon: &Arc<Daemon>,
    workspace: &str,
    resolve: &InvokeRequest,
) -> Result<InvocationReceipt, ActionCallError> {
    let (shell, caller) = daemon.own_shell_in(workspace).expect("the person's shell");
    shell
        .invoke(&caller, resolve.clone())
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the shell is answered")
}

/// Keep each of `questions` for the daemon's person, asked by another of their devices, and have
/// `answerer` approve it. For each: what the answerer was told, and whether the question's
/// dispatch was handed the person's yes.
fn answered(
    test: &str,
    answerer: Answerer,
    questions: &[fn() -> (&'static str, InvokeRequest)],
) -> Option<Vec<(String, bool)>> {
    let root = isolated_root(test)?;
    // The daemon as it starts on a computer, with everything its start wires to the person's part.
    let running = crate::daemon::Running::start(&root).unwrap();
    let daemon = running.services(tilo_test_env::hang_bound()).unwrap();
    let workspace = daemon.workspace().expect("the person's workspace");
    let person = daemon.workspaces.device_cert().user_public_key;
    let store = daemon
        .workspaces
        .copies()
        .asked_store()
        .expect("the device keeps the calls that wait");
    let other_device = [7_u8; 32];
    let answers = questions
        .iter()
        .map(|question| {
            let (dispatch, asked) = question();
            let kept = Arc::new(Kept::default());
            let held: Weak<dyn AskedDispatch> = Arc::downgrade(&kept) as Weak<dyn AskedDispatch>;
            let at = store
                .for_dispatch(dispatch, held)
                .write_asked(
                    &workspace,
                    &Caller::authenticated(person, other_device),
                    &asked,
                    &AskedFacts::default(),
                )
                .expect("the question is kept for the person");
            let mut resolve = call(
                tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER,
                &at.record,
                RESOLVE,
            );
            resolve.argument = InvokeArgument::Json(serde_json::Map::from_iter([(
                "resolution".to_owned(),
                serde_json::Value::from("approve"),
            )]));
            let told = match answerer(&daemon, &workspace, &resolve) {
                Ok(receipt) => match receipt.status {
                    ReceiptStatus::Rejected { error } => format!("rejected: {error}"),
                    other => format!("accepted: {other:?}"),
                },
                Err(error) => format!("refused: {error}"),
            };
            let approved = kept.approved.lock().unwrap().contains(&asked.invocation);
            (told, approved)
        })
        .collect();
    Some(answers)
}

/// Every answer refused with what only the person answers, and none handed to its question.
fn assert_refused(answers: Option<Vec<(String, bool)>>) {
    let answers = answers.into_iter().flatten().collect::<Vec<_>>();
    assert!(
        answers
            .iter()
            .all(|(told, approved)| !approved && told.contains(CONFIRMED_BY_THE_SYSTEM)),
        "an app's approve is refused, and runs none of the person's questions: {answers:?}"
    );
}

/// On the line its launcher hands it, an app's approve of another device's boot unlock, of a key
/// it asks the person's root to certify, or of an ordinary call runs none of them.
#[test]
fn an_apps_line_answers_no_question() {
    assert_refused(answered(
        "device::services::answered_by_tests::an_apps_line_answers_no_question",
        the_apps_line,
        &[unlock, certify, plain],
    ));
}

/// From its window, as a tilolang app's `host.resolve` sends it, an app's approve runs none of
/// them either.
#[test]
fn an_apps_window_answers_no_question() {
    assert_refused(answered(
        "device::services::answered_by_tests::an_apps_window_answers_no_question",
        the_apps_window,
        &[unlock, certify, plain],
    ));
}

/// The person's own shell, where Tilo asks them, answers another device's boot unlock and the key
/// it asks to be certified: their yes is handed to the question's dispatch.
#[test]
fn the_persons_shell_answers_another_devices_questions() {
    for (told, approved) in answered(
        "device::services::answered_by_tests::the_persons_shell_answers_another_devices_questions",
        the_persons_shell,
        &[unlock, certify],
    )
    .into_iter()
    .flatten()
    {
        assert!(
            approved,
            "the person's yes runs what it answers: told {told}"
        );
    }
}

/// A plain connection of the person's own account to the daemon (`tilo do` on a computer with no
/// desktop), which reaches the person's own dispatch.
fn the_persons_own_connection(
    daemon: &Arc<Daemon>,
    workspace: &str,
    resolve: &InvokeRequest,
) -> Result<InvocationReceipt, ActionCallError> {
    let (own, caller) = daemon
        .own_connection_in(workspace)
        .expect("the person's own connection");
    own.invoke(&caller, resolve.clone())
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the connection is answered")
}

/// A plain connection of the person's account without their shell answers no question either:
/// another device's boot unlock and key certification are answered in the person's shell alone.
#[test]
fn the_persons_own_connection_answers_no_question() {
    assert_refused(answered(
        "device::services::answered_by_tests::the_persons_own_connection_answers_no_question",
        the_persons_own_connection,
        &[unlock, certify, plain],
    ));
}

/// The Store reads the installed versions and registry offers through the
/// broker. A launched app without a member's invocation cannot do either.
#[test]
fn a_member_can_list_apps_but_an_app_cannot() {
    use tilo_actions::remote::{
        RemoteActionMessage, WORKSPACE_GOVERNANCE_PROVIDER, workspace_governance_child,
    };

    let Some(root) = isolated_root(
        "device::services::answered_by_tests::a_member_can_list_apps_but_an_app_cannot",
    ) else {
        return;
    };
    let running = crate::daemon::Running::start(&root).unwrap();
    let daemon = running.services(tilo_test_env::hang_bound()).unwrap();
    let workspace = daemon.workspace().unwrap();
    let target = workspace_governance_child(&workspace, Some("apps"));
    let named = workspace.clone();
    let workspaces = Arc::clone(&daemon.workspaces);
    let signed = crate::device::workspaces::block_on_owned(async move {
        let person = hex::encode(workspaces.device_cert().user_public_key);
        workspaces.admit_execution(&named, &person).await
    })
    .unwrap();
    let broker = daemon.broker.app_action_broker().unwrap();
    let provider = broker
        .certified_local_action_provider(signed.caller(), signed.presentation(), true)
        .unwrap();
    for action in ["installed", "offers"] {
        let request = || {
            let mut request = call(WORKSPACE_GOVERNANCE_PROVIDER, &target, action);
            request.argument = InvokeArgument::Json(serde_json::Map::new());
            request.wait_ms = Some(10_000);
            request
        };
        let answer = tilo_action_calls::serve(
            &provider,
            signed.caller(),
            RemoteActionMessage::Invoke(request()),
        )
        .unwrap()
        .wait()
        .unwrap();
        assert!(
            matches!(
                answer,
                RemoteActionMessage::Receipt(InvocationReceipt {
                    status: ReceiptStatus::Completed { .. },
                    ..
                })
            ),
            "{action}: {answer:?}"
        );

        let refused = the_apps_line(&daemon, &workspace, &request()).unwrap();
        assert!(
            matches!(
                refused.status,
                ReceiptStatus::Rejected {
                    error: ActionCallError::UnknownAction
                }
            ),
            "an app asking on its own for {action}: {refused:?}"
        );
    }
}
