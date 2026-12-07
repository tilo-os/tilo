#[cfg(test)]
pub(super) fn native_history_invocation_fixture(
    history: Vec<u8>,
) -> NativeHistoryInvocationFixture {
    let broker = FakeBroker {
        record: history_changes(&history),
        captures: Arc::new(std::sync::Mutex::new(Captures {
            invocation_fixture_enabled: true,
            invocation_execution: Some(Ok(false)),
            ..Captures::default()
        })),
        ..FakeBroker::default()
    };
    let (fd, captures, thread) = stand_up_fake_broker(broker);
    NativeHistoryInvocationFixture {
        manager: CollaborationManager::from_sdk_fd_for_test(
            fd,
            "so.tilo.initial-history-probe",
            Uuid::new_v4(),
        ),
        invoke: Box::new(move |id, uuid| {
            captures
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
        thread,
    }
}

pub(super) fn native_initial_invocation_fixture(
    app: &str,
    workspace: Uuid,
    history: Vec<u8>,
    refused_channels: Vec<String>,
) -> (
    CollaborationManager,
    Box<dyn Fn() -> Vec<(tilo_actions::ActionAddress, bool)>>,
) {
    let captures = Captures {
        record_read_refused_channels: refused_channels,
        ..Captures::default()
    };
    let broker = FakeBroker {
        record: history_changes(&history),
        captures: Arc::new(std::sync::Mutex::new(captures)),
        ..FakeBroker::default()
    };
    let (fd, captures, _thread) = stand_up_fake_broker(broker);
    let manager = CollaborationManager::from_sdk_fd_for_test(fd, app, workspace);
    (
        manager,
        Box::new(move || captures.lock().unwrap().own_invocations.clone()),
    )
}
