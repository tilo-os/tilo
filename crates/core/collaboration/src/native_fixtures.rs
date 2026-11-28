pub(super) fn native_history_invocation_fixture(
    history: Vec<u8>,
) -> NativeHistoryInvocationFixture {
    let (replace, updates) = tokio_mpsc::unbounded_channel();
    let broker = FakeBroker {
        record: history_changes(&history),
        history_updates: Some(updates),
        captures: Arc::new(std::sync::Mutex::new(Captures {
            invocation_fixture_enabled: true,
            invocation_execution: Some(Ok(false)),
            ..Captures::default()
        })),
        ..FakeBroker::default()
    };
    let (fd, captures, thread) = stand_up_fake_broker(broker);
    let invocation_captures = captures.clone();
    let execution_captures = captures.clone();
    let terminal_captures = captures.clone();
    let update_captures = captures.clone();
    NativeHistoryInvocationFixture {
        manager: CollaborationManager::from_sdk_fd_for_test(
            fd,
            "so.tilo.initial-history-probe",
            Uuid::new_v4(),
        ),
        refresh: Box::new(move |history, hold| {
            let _ = replace.send(history_changes(&history));
            // The read the app asks for is answered when it comes; the hold ends with the
            // fixture, as a recheck the broker no longer waits on.
            drop(hold);
        }),
        invoke: Box::new(move |id, uuid| {
            invocation_captures
                .lock()
                .unwrap()
                .invocations
                .push_back(runtime_collab::Invocation {
                    id,
                    invocation_uuid: *uuid.as_bytes(),
                    resource: "initial-probe".into(),
                    action: "inspect".into(),
                    argument: None,
                    actor: tilo_actions::MemberId::person("fixture-user").into(),
                    context_json: String::new(),
                    typed: runtime_collab::wire::Typed::default(),
                    role: None,
                })
        }),
        received: Box::new(move || captures.lock().unwrap().received_invocations),
        execution: Box::new(move |state| {
            execution_captures.lock().unwrap().invocation_execution = Some(state)
        }),
        terminals: Box::new(move || terminal_captures.lock().unwrap().terminal_updates),
        updates: Box::new(move || update_captures.lock().unwrap().invocation_updates.clone()),
        thread,
    }
}

pub(super) fn native_refresh_fixture(
    app: &str,
    workspace: Uuid,
    history: Vec<u8>,
) -> (CollaborationManager, NativeRefreshProbe) {
    let (replace, updates) = tokio_mpsc::unbounded_channel();
    let broker = FakeBroker {
        record: history_changes(&history),
        history_updates: Some(updates),
        ..FakeBroker::default()
    };
    let (fd, captures, _thread) = stand_up_fake_broker(broker);
    let probe = NativeRefreshProbe {
        committed_read_count: Box::new(move || captures.lock().unwrap().record_reads.len()),
        replace_history: Box::new(move |history| {
            let _ = replace.send(history_changes(&history));
        }),
    };
    (
        CollaborationManager::from_sdk_fd_for_test(fd, app, workspace),
        probe,
    )
}

pub(super) fn native_initial_fixture(
    app: &str,
    workspace: Uuid,
    history: Vec<u8>,
) -> (CollaborationManager, Box<dyn Fn() -> usize>) {
    native_initial_fixture_held(app, workspace, history, None)
}

pub(super) fn native_initial_fixture_held(
    app: &str,
    workspace: Uuid,
    history: Vec<u8>,
    hold: Option<tokio::sync::oneshot::Receiver<()>>,
) -> (CollaborationManager, Box<dyn Fn() -> usize>) {
    let mut captures = Captures {
        ..Captures::default()
    };
    if let Some(hold) = hold {
        captures.record_read_holds.push_back(hold);
    }
    let broker = FakeBroker {
        record: history_changes(&history),
        captures: Arc::new(std::sync::Mutex::new(captures)),
        ..FakeBroker::default()
    };
    let (fd, captures, _thread) = stand_up_fake_broker(broker);
    (
        CollaborationManager::from_sdk_fd_for_test(fd, app, workspace),
        Box::new(move || captures.lock().unwrap().joined.len()),
    )
}

pub(super) fn native_initial_invocation_fixture(
    app: &str,
    workspace: Uuid,
    history: Vec<u8>,
    refused_channels: Vec<String>,
    hold: Option<tokio::sync::oneshot::Receiver<()>>,
) -> (
    CollaborationManager,
    Box<dyn Fn() -> Vec<(tilo_actions::ActionAddress, bool)>>,
) {
    let mut captures = Captures {
        record_read_refused_channels: refused_channels,
        ..Captures::default()
    };
    if let Some(hold) = hold {
        captures.record_read_holds.push_back(hold);
    }
    let broker = FakeBroker {
        record: history_changes(&history),
        captures: Arc::new(std::sync::Mutex::new(captures)),
        ..FakeBroker::default()
    };
    let (fd, captures, _thread) = stand_up_fake_broker(broker);
    (
        CollaborationManager::from_sdk_fd_for_test(fd, app, workspace),
        Box::new(move || captures.lock().unwrap().own_invocations.clone()),
    )
}

pub(super) fn native_initial_parked_fixture(
    app: &str,
    workspace: Uuid,
    history: Vec<u8>,
    hold: tokio::sync::oneshot::Receiver<()>,
) -> (CollaborationManager, Box<dyn Fn() -> usize>) {
    let mut captures = Captures::default();
    captures.record_read_holds.push_back(hold);
    let broker = FakeBroker {
        record: history_changes(&history),
        captures: Arc::new(std::sync::Mutex::new(captures)),
        ..FakeBroker::default()
    };
    let (fd, captures, _thread) = stand_up_fake_broker(broker);
    (
        CollaborationManager::from_sdk_fd_for_test(fd, app, workspace),
        Box::new(move || captures.lock().unwrap().record_reads.len()),
    )
}
