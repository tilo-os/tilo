//! What the host answers itself in a workspace through the device's dispatch it answers for
//! whoever the asking device's certificate acts as.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "in a test these are the assertion"
)]

use tilo_actions::InvocationId;
use tilo_actions::remote::{
    ActionCallError, Caller, InvokeArgument, InvokeRequest, ReceiptStatus, RemoteActionTarget,
    WORKSPACE_GOVERNANCE_PROVIDER,
};

use crate::workspaces::fixtures::{hosting_device, test_host};

/// The real asked store can answer synchronously as soon as its record
/// becomes visible, while the dispatch still has only a reservation.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_early_decline_or_withdrawal_ends_only_the_matching_question() {
    use tilo_actions::InvocationUpdate;
    use tilo_actions::remote::asked::{AskedDispatch as _, AskedFacts, Offer, Resolve};
    use tilo_actions::remote::{InvocationState, PendingPoll};
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let host = test_host(dir.path(), &key, &cert).await;
    let workspaces = host.workspaces();
    let workspace = workspaces.create("Studio").await.unwrap().workspace;
    let person = crate::workspaces::fixtures::caller(&cert).in_workspace(&workspace);
    let caller = person.clone().in_new_execution();
    let other = person.clone().in_new_execution();
    let records = workspaces.device_call_records().unwrap();
    let store = workspaces.asked_store().unwrap();
    let work = &workspaces.inner.jobs;
    let request = || {
        InvokeRequest::plain(
            tilo_server_protocol::device_tickets::target("issue"),
            serde_json::Map::new(),
        )
    };
    let unrelated = request();
    let separate = unrelated.invocation;
    work.log
        .lock()
        .unwrap()
        .reserve_keeping(&caller, &unrelated, |_| true)
        .unwrap();
    work.withdrawn(&caller, separate, "does not own a question");
    assert!(matches!(
        work.log.lock().unwrap().admitted(&caller, &separate),
        Some(None)
    ));
    work.log.lock().unwrap().complete(
        &separate,
        InvocationState::new(
            separate,
            InvocationUpdate::Accepted {
                invocation: separate,
            },
        ),
    );
    work.withdrawn(&caller, separate, "already running");
    assert!(matches!(
        work.logged(&caller, &separate).unwrap().update,
        InvocationUpdate::Accepted { .. }
    ));

    for decline in [true, false] {
        let call = request();
        let id = call.invocation;
        let receipt = work
            .keep_question(&caller, &call, || {
                let record =
                    records.write_asked(&workspace, &caller, &call, &AskedFacts::default())?;
                work.withdrawn(&other, id, "another execution");
                if work.logged(&caller, &id).is_some() {
                    return Err("a different run was allowed to end the question".into());
                }
                if decline {
                    let no = Resolve {
                        resolution: Offer::Decline,
                        ..Resolve::default()
                    };
                    if !matches!(
                        store.resolve(&record, &person, &no).poll_ready(),
                        PendingPoll::Ready(Ok(()))
                    ) {
                        return Err("the person could not decline the published question".into());
                    }
                } else {
                    store.withdraw(&record, "request closed");
                }
                Ok(record)
            })
            .unwrap();
        let message = if decline {
            tilo_actions::remote::asked::DECLINED
        } else {
            "request closed"
        };
        assert!(
            matches!(receipt.status, ReceiptStatus::Cancelled { message: Some(why) } if why == message)
        );
        work.withdrawn(&caller, id, "a second withdrawal");
        let observed = workspaces.device_actions().observe(&caller, &id).unwrap();
        assert!(
            matches!(observed.update, InvocationUpdate::Cancelled { message: Some(why), .. } if why == message)
        );
        assert!(!work.asking.lock().unwrap().contains_key(&id));
    }
    host.shutdown().await;
}

/// The person on her own device lists the invitations; a caller on that same device acting as
/// anyone else (a bot, an agent the device handed its requests to) is not answered as her.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_hosts_own_answers_go_to_whoever_the_device_acts_as() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let host = test_host(dir.path(), &key, &owner).await;
    let workspaces = host.workspaces();
    let workspace = workspaces.create("Team").await.unwrap().workspace;
    let members = || InvokeRequest {
        asks: false,
        invocation: InvocationId::new(),
        target: RemoteActionTarget::workspace_governance(
            &workspace,
            crate::workspaces::actions::INVITATIONS,
        ),
        argument: InvokeArgument::None,
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    };
    let asked = |caller: Caller, request: InvokeRequest| {
        let dispatch = workspaces.device_actions();
        async move {
            dispatch
                .invoke(&caller, request)
                .await
                .expect("the device's dispatch answers")
                .map(|receipt| receipt.status)
        }
    };
    let (person, device) = (owner.user_public_key, owner.device_public_key);
    let hers = Caller::authenticated(person, device).in_workspace(&workspace);
    assert!(
        matches!(
            asked(hers, members()).await,
            Ok(ReceiptStatus::Completed { .. })
        ),
        "the person on her own device lists the invitations"
    );
    assert_eq!(members().target.provider, WORKSPACE_GOVERNANCE_PROVIDER);
    let bot = Caller::bot("so.tilo.bots.reminder", person, device).in_workspace(&workspace);
    let handed = Caller::authenticated(person, device)
        .delegated_to(tilo_actions::remote::device_agent_id(&person, "editor"))
        .named("editor")
        .in_agent_session("session-1".to_owned())
        .in_workspace(&workspace);
    for (who, caller) in [("a bot", bot), ("an agent her device handed to", handed)] {
        assert_eq!(
            asked(caller, members()).await,
            Err(ActionCallError::NotPermitted),
            "{who} on her device is not answered as her"
        );
    }
}

/// Read through the actual device dispatcher in a workspace the browser and
/// computer share. Only a device of the person gets a verifiable question.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_persons_device_reads_the_pending_agent() {
    use crate::workspaces::fixtures::{admit, member_device};
    use tilo_actions::remote::asked::AskedFacts;
    use tilo_server_protocol::agent_requests::{DISPATCH, SignedQuestion, let_in, pending};

    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let host = test_host(dir.path(), &key, &owner).await;
    let workspaces = host.workspaces();
    let own = crate::workspaces::person_workspace::found_named_by_the_fixture(workspaces)
        .await
        .unwrap();
    let workspace = workspaces.create("Team").await.unwrap().workspace;
    let (_, tab) = member_device(workspaces, &workspace, &owner, 43).await;
    let guest = admit(workspaces, &workspace, &owner, 44).await;
    let person = owner.user_public_key;
    let here = Caller::authenticated(person, owner.device_public_key);
    let browser = Caller::authenticated(person, tab.device_public_key)
        .from_another_device()
        .in_workspace(&workspace);
    let store = workspaces.asked_store().unwrap();
    let dispatch: std::sync::Arc<dyn tilo_actions::remote::asked::AskedDispatch> =
        workspaces.inner.jobs.clone();
    let records = store.for_dispatch(DISPATCH, std::sync::Arc::downgrade(&dispatch));
    let ask = |target, words: &str| {
        let request = InvokeRequest::plain(target, serde_json::Map::new());
        let at = records
            .write_asked(
                &own,
                &here,
                &request,
                &AskedFacts {
                    words: words.into(),
                    ..AskedFacts::default()
                },
            )
            .unwrap();
        (at, request.invocation)
    };
    let (other, _) = ask(tilo_server_protocol::device_tickets::target("sign"), "Sign");
    let (agent, id) = ask(let_in(), "Allow this program?");
    let read = |caller: Caller| {
        let dispatch = workspaces.device_actions();
        async move {
            let request = InvokeRequest::plain(pending(), serde_json::Map::new());
            let receipt = dispatch.invoke(&caller, request).await.unwrap()?;
            let ReceiptStatus::Completed { output } = receipt.status else {
                panic!("unanswered")
            };
            Ok::<_, ActionCallError>((receipt.invocation, output.value))
        }
    };
    for denied in [
        Caller::authenticated(guest.user_public_key, guest.device_public_key)
            .in_workspace(&workspace),
        browser
            .clone()
            .delegated_to(tilo_actions::remote::device_agent_id(&person, "editor")),
        browser.clone().forwarded_by(guest.device_public_key),
    ] {
        assert_eq!(read(denied).await, Err(ActionCallError::NotPermitted));
    }
    let (query, answer) = read(browser.clone()).await.unwrap();
    let mut value = answer.unwrap();
    let proof = |value: &serde_json::Value| {
        serde_json::from_value::<SignedQuestion>(value.clone()).unwrap()
    };
    assert!(
        proof(&value)
            .verified(InvocationId::new(), &owner.device_public_key)
            .is_none()
    );
    assert!(
        proof(&value)
            .verified(query, &guest.device_public_key)
            .is_none()
    );
    let question = proof(&value)
        .verified(query, &owner.device_public_key)
        .unwrap();
    assert_eq!(question.record, id);
    assert_eq!(question.words, "Allow this program?");
    value["question"]["words"] = "Something else".into();
    assert!(
        proof(&value)
            .verified(query, &owner.device_public_key)
            .is_none()
    );
    store.withdraw(&agent, "exited");
    assert!(read(browser).await.unwrap().1.is_none());
    store.withdraw(&other, "exited");
    host.shutdown().await;
}
