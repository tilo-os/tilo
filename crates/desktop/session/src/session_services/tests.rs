use super::*;
use tilo_actions::remote::ResourceCopy;

/// An agent's `open` and `place` naming nothing to stand beside stand beside the conversation
/// of its turn; one that names its own anchor, and every other action, keep their arguments.
#[test]
fn a_turns_open_and_place_stand_beside_its_conversation() {
    let conversation = "chat.workspace/channels/c1";
    let address = |action: &str| {
        tilo_actions::ActionAddress::new(tilo_session_core::layout::RESOURCE, action)
    };
    let resource = serde_json::json!({"resource": "tl:so.tilo.tasks:root-t"});
    let resource = resource.as_object().expect("an object");
    for action in ["open", "place"] {
        let filled = with_turn_beside(&address(action), resource, conversation);
        assert_eq!(filled["beside"], conversation, "{action}");
    }
    let own = serde_json::json!({"resource": "r", "beside": "shell:place:3"});
    let own = own.as_object().expect("an object");
    assert_eq!(
        with_turn_beside(&address("place"), own, conversation)["beside"],
        "shell:place:3"
    );
    assert!(
        !with_turn_beside(&address("place-found"), resource, conversation).contains_key("beside")
    );
}

/// An agent works in one workspace: the shell's windows of another, and windows the shell no
/// longer knows, are not its; the windows of its own are, and so is anything not a window.
#[test]
fn a_window_of_another_workspace_is_not_an_agents() {
    let services = SessionServices::new(Arc::new(|| {}));
    services
        .tabs
        .lock_recover()
        .extend([(7, "studio".to_owned()), (9, "garden".to_owned())]);
    assert!(
        !services.window_elsewhere("desktop:tab:7", "studio"),
        "its own"
    );
    assert!(
        services.window_elsewhere("desktop:tab:9", "studio"),
        "another's"
    );
    assert!(
        services.window_elsewhere("desktop:tab:11", "studio"),
        "one no longer on the shell"
    );
    assert!(
        !services.window_elsewhere("notes.notebook", "studio"),
        "a resource that is no window"
    );
}

/// A workspace app's record is read without waiting on the session's pass, which the loop
/// answers only between frames: only the apps the session's services keep are asked there.
#[test]
fn a_workspace_apps_record_is_read_without_the_sessions_pass() {
    use tilo_actions::remote::{ResourceAddress, ResourceReads as _};
    // A session that never answers, and no broker: a read asking the session waits it out.
    let records = ServiceRecords {
        state: None,
        session: Arc::new(SessionServices::new(Arc::new(|| {}))),
    };
    let started = std::time::Instant::now();
    let read = tilo_rt::block_on(records.read(
        &Caller::local_person("person"),
        &ResourceAddress {
            workspace: "workspace".to_owned(),
            app: "so.tilo.chat".to_owned(),
            record: String::new(),
        },
    ))
    .expect("a runtime to read on");
    assert!(
        matches!(&read, Err(ActionCallError::Unavailable { reason })
            if reason == runtime_collab::TILO_NOT_ANSWERING),
        "answered by the device's daemon, which this session reaches none of: {read:?}"
    );
    assert!(started.elapsed() < WAIT, "nothing waited on the session");
    assert!(records.session.asks.lock_recover().is_empty());
}

/// A service publishing the one style the person may switch to, as the device's does.
struct Styles {
    offered: serde_json::Value,
}

impl tilo_service::Service for Styles {
    fn resources(&self) -> Vec<tilo_actions::ResourceSpec> {
        Vec::new()
    }

    fn read(&self, resource: &str) -> Option<serde_json::Value> {
        (resource == crate::device_lists::STYLES_RESOURCE).then(|| self.offered.clone())
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        _: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<tilo_service::Started, tilo_actions::ApiError> {
        Err(tilo_actions::ApiError::Unknown(
            tilo_actions::ActionAddress::new(resource, action),
        ))
    }
}

/// `read`, run on a thread of its own while `pass`, the loop's pass where the services are,
/// answers what it asks of them: the one reader of what the session's services publish.
fn answered<T: Send>(
    mut pass: impl FnMut(),
    read: impl std::future::Future<Output = T> + Send,
) -> T {
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| tilo_rt::block_on(read).expect("a runtime to read on"));
        let deadline = std::time::Instant::now()
            .checked_add(WAIT)
            .expect("a deadline");
        while !reader.is_finished() {
            pass();
            assert!(
                std::time::Instant::now() < deadline,
                "the read was not answered"
            );
            std::thread::yield_now();
        }
        reader.join().expect("the reader")
    })
}

/// `record` of the app `app` as the person reads it from what `services` publish.
fn published_reading(
    services: &mut tilo_service::Services,
    app: &str,
    record: &str,
) -> Option<Result<ResourceCopy, ActionCallError>> {
    let link = crate::app_wire::Link::new(Arc::new(|| {}));
    let address = tilo_actions::remote::ResourceAddress {
        workspace: "studio".to_owned(),
        app: app.to_owned(),
        record: record.to_owned(),
    };
    let person = Caller::local_person("person");
    answered(
        || link.serve(services),
        super::records::published_read(&*link, &person, &address),
    )
}

/// A program's read of a resource the session publishes (the device's styles, as this session
/// shows them) is answered from the session's own services on the loop's pass, where they are:
/// one `tilo` call reads `styles.installed.offered` with no record and no app, as the shell's own
/// parts read it.
#[test]
fn a_program_reads_the_reading_a_session_service_publishes() {
    let offered = serde_json::json!({
        "offered": [{"style": "so.tilo.shell:strips", "package": "so.tilo.shell",
                     "name": "strips", "line": "The shell's strips", "loads": true, "reason": ""}],
    });
    let mut services = tilo_service::Services::default();
    services.add(Box::new(Styles {
        offered: offered.clone(),
    }));
    assert_eq!(
        published_reading(
            &mut services,
            tilolang_tilo::platform::STYLES_APP,
            crate::device_lists::STYLES_RESOURCE
        ),
        Some(Ok(ResourceCopy::reading(offered, None))),
        "the reading its service publishes"
    );
    // A device resource no service of this device serves is published empty, as the shell's
    // parts are handed it: a program reads its fields as absent and goes on.
    assert_eq!(
        published_reading(&mut services, tilolang_tilo::platform::DEVICE_APP, "power"),
        Some(Ok(ResourceCopy::reading(serde_json::json!({}), None))),
        "a resource no service serves is published empty"
    );
    // The session's own roots (`device.windows`) are published as its own app's.
    assert_eq!(
        published_reading(
            &mut services,
            tilolang_tilo::platform::DEVICE_APP,
            "session:windows",
        ),
        Some(Ok(ResourceCopy::reading(serde_json::json!({}), None))),
        "a resource of the session's own, read as it stands here"
    );
    // A view names the device's own settings by the device's key, read at this device's.
    let section = "devices/{device}/settings/appearance";
    assert_eq!(
        super::records::published_here(tilo_actions::remote::settings_resources::APP, section),
        Some(tilolang_tilo::platform::on_device(
            section,
            &ui::settings_device::settings_device()
        )),
        "the device's key is this device's"
    );
}

/// A resource the session does not publish itself is no reading of its, whatever app names it:
/// an app's record is read through the record API, never from a service.
#[test]
fn what_the_session_does_not_publish_is_no_reading_of_its() {
    let mut services = tilo_service::Services::default();
    services.add(Box::new(Styles {
        offered: serde_json::json!({"offered": []}),
    }));
    // An app whose records are read, by the id its own record's resource has, is no reading the
    // session publishes: none of `platform_roots` names it.
    assert_eq!(
        published_reading(&mut services, "so.tilo.notes", "notes.notebook"),
        None,
        "no reading of an app's record"
    );
    // Nor is a session resource asked of an app that does not publish it.
    assert_eq!(
        published_reading(
            &mut services,
            tilo_actions::remote::settings_resources::APP,
            crate::device_lists::STYLES_RESOURCE,
        ),
        None,
        "the device publishes the styles, not Settings"
    );
}

/// A follow of a reading is woken by the pass that moves what the services publish, once for a
/// revision: a pass that published nothing new wakes none, and the follow reads again by itself.
#[test]
fn a_pass_that_moves_the_readings_wakes_the_follows() {
    use tilo_actions::remote::ResourceWake;
    let services = SessionServices::new(Arc::new(|| {}));
    let (wake, woken) = ResourceWake::new();
    services.watch_reading(&wake);
    services.readings_moved(1);
    assert!(
        woken.wait_timeout(WAIT).is_ok(),
        "what the services publish moved, so the follow woke"
    );
    let (wake, woken) = ResourceWake::new();
    services.watch_reading(&wake);
    services.readings_moved(1);
    let Err(woken) = woken.wait_timeout(std::time::Duration::from_millis(50)) else {
        panic!("a pass at the revision the follow already saw wakes none");
    };
    services.readings_moved(2);
    assert!(
        woken.wait_timeout(WAIT).is_ok(),
        "the next revision wakes the follow that was still watching"
    );
}

/// A device list the session publishes changes on its own pass, and the record read a program
/// follows shows the new reading: the pass that moved what the services publish wakes the follow,
/// which reads again, rather than a timer asking.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one test's whole flow, from its setup to what it proves"
)]
fn a_live_reading_that_changes_reaches_its_follower() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use tilo_action_calls::read_resources;
    use tilo_actions::remote::{ResourceAddress, ResourceAsk, ResourceWake};

    /// A device list whose reading the test moves, as its device would on its own pass.
    struct LiveStyles {
        offered: Arc<std::sync::Mutex<serde_json::Value>>,
        moved: Arc<AtomicBool>,
    }

    impl tilo_service::Service for LiveStyles {
        fn resources(&self) -> Vec<tilo_actions::ResourceSpec> {
            vec![tilo_actions::ResourceSpec::new(
                crate::device_lists::STYLES_RESOURCE,
                "session.styles",
                "Styles",
            )]
        }

        fn read(&self, resource: &str) -> Option<serde_json::Value> {
            (resource == crate::device_lists::STYLES_RESOURCE)
                .then(|| self.offered.lock().unwrap().clone())
        }

        fn invoke(
            &mut self,
            resource: &str,
            action: &str,
            _: &serde_json::Map<String, serde_json::Value>,
        ) -> Result<tilo_service::Started, tilo_actions::ApiError> {
            Err(tilo_actions::ApiError::Unknown(
                tilo_actions::ActionAddress::new(resource, action),
            ))
        }

        fn poll(&mut self) -> bool {
            self.moved.swap(false, Ordering::SeqCst)
        }
    }

    /// One of the loop's passes, where the services are: what moved wakes the follows waiting on
    /// it, and every reading a connection asks for is answered from the services as it stands.
    fn pass(
        services: &mut tilo_service::Services,
        session: &SessionServices,
        link: &crate::app_wire::Link,
    ) {
        if services.poll() {
            session.readings_moved(services.revision());
        }
        link.serve(services);
    }

    let offered = Arc::new(std::sync::Mutex::new(serde_json::json!({"offered": []})));
    let moved = Arc::new(AtomicBool::new(false));
    let session = Arc::new(SessionServices::new(Arc::new(|| {})));
    let link = crate::app_wire::Link::new(Arc::new(|| {}));
    session.keep_published(Arc::clone(&link) as _);
    let mut services = tilo_service::Services::default();
    services.add(Box::new(LiveStyles {
        offered: Arc::clone(&offered),
        moved: Arc::clone(&moved),
    }));
    let records = super::records::ServiceRecords {
        state: None,
        session: Arc::clone(&session),
    };
    let caller = Caller::local_person("person");
    let asks = [ResourceAsk {
        address: ResourceAddress {
            workspace: "studio".to_owned(),
            app: tilolang_tilo::platform::STYLES_APP.to_owned(),
            record: crate::device_lists::STYLES_RESOURCE.to_owned(),
        },
        joined: false,
    }];
    let first = answered(
        || pass(&mut services, &session, &link),
        read_resources(&records, &caller, &asks, None, tilo_clock::now()),
    )
    .expect("the reading the device publishes");
    assert_eq!(
        first.records.first().and_then(|(_, copy)| copy.clone()),
        Some(ResourceCopy::reading(
            serde_json::json!({"offered": []}),
            None
        )),
        "a program reads the device's styles"
    );
    // Only the follow's watch is woken from here on, never the first read's.
    session.readings_woken.lock_recover().clear();
    // The loop's pass, where the services are: what moved wakes the follows waiting on it, and
    // every reading a connection asks for is answered from the services as this pass reads them.
    // The device moves its list once the follow watches, and the pass that takes the move in
    // wakes it.
    let mut moved_device = false;
    let changed = answered(
        || {
            pass(&mut services, &session, &link);
            let woken = session
                .readings_woken
                .lock_recover()
                .iter()
                .any(ResourceWake::waiting);
            if !moved_device && woken {
                *offered.lock().unwrap() = serde_json::json!({"offered": ["warm"]});
                moved.store(true, Ordering::SeqCst);
                moved_device = true;
            }
        },
        read_resources(
            &records,
            &caller,
            &asks,
            Some(&first.revision),
            tilo_clock::now().checked_add(WAIT).expect("a deadline"),
        ),
    )
    .expect("the changed reading");
    assert!(moved_device, "the follow watched its reading");
    assert_eq!(
        changed.records.first().and_then(|(_, copy)| copy.clone()),
        Some(ResourceCopy::reading(
            serde_json::json!({"offered": ["warm"]}),
            None
        )),
        "the changed reading reached the follower"
    );
    assert_ne!(changed.revision, first.revision);
}

/// A program's reading of a resource the session publishes is the session's to answer only for the
/// person at this device, who reads their own: an agent's read goes to the device's daemon, which
/// decides it as the agent, and never to the session's copy. With no daemon to reach, the agent
/// reads none of it, and the session is never asked.
#[test]
fn a_reading_is_the_callers_only_where_the_read_is_theirs() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tilo_actions::remote::ResourceReads as _;
    let asked = Arc::new(AtomicUsize::new(0));
    let link = crate::app_wire::Link::new({
        let asked = Arc::clone(&asked);
        Arc::new(move || {
            asked.fetch_add(1, Ordering::SeqCst);
        })
    });
    let session = Arc::new(SessionServices::new(Arc::new(|| {})));
    session.keep_published(Arc::clone(&link) as _);
    let records = super::records::ServiceRecords {
        state: None,
        session: Arc::clone(&session),
    };
    let offered = serde_json::json!({"offered": []});
    let mut services = tilo_service::Services::default();
    services.add(Box::new(Styles {
        offered: offered.clone(),
    }));
    let address = |app: &str, record: &str| tilo_actions::remote::ResourceAddress {
        workspace: "studio".to_owned(),
        app: app.to_owned(),
        record: record.to_owned(),
    };
    let styles = address(
        tilolang_tilo::platform::STYLES_APP,
        crate::device_lists::STYLES_RESOURCE,
    );
    let person = Caller::local_person("person");
    assert_eq!(
        answered(|| link.serve(&mut services), records.read(&person, &styles)),
        Ok(ResourceCopy::reading(offered, None)),
        "the person's own device"
    );
    // A root no service of this device serves reads empty for the person, as the shell's views
    // are handed it, rather than absent.
    let power = address(tilolang_tilo::platform::DEVICE_APP, "power");
    assert_eq!(
        answered(|| link.serve(&mut services), records.read(&person, &power)),
        Ok(ResourceCopy::reading(serde_json::json!({}), None)),
        "no service, an empty reading"
    );
    let before = asked.load(Ordering::SeqCst);
    let read = tilo_rt::block_on(records.read(
        &Caller::local_agent("helper", "person").in_workspace("studio"),
        &styles,
    ))
    .expect("a runtime to read on");
    assert!(
        matches!(&read, Err(ActionCallError::Unavailable { reason })
            if reason == runtime_collab::TILO_NOT_ANSWERING),
        "an agent's read goes to the device's daemon, which this session reaches none of: {read:?}"
    );
    assert_eq!(
        asked.load(Ordering::SeqCst),
        before,
        "the session's copy is never asked for an agent"
    );
}

/// A catalogue is asked as a workspace: what it lists is decided by that workspace's grants. A
/// workspace this session is founding on its own service answers nothing yet, so the ask waits for
/// the founding and is delivered once it lands — never refused for a workspace this device is
/// making. A person's very first session asks for it while their first workspace is still being
/// founded, and a refusal there leaves them with no actions at all.
#[test]
fn a_catalogue_asked_as_a_workspace_being_founded_waits_for_it() {
    let session = Arc::new(SessionServices::new(Arc::new(|| {})));
    let host = Host::new(None, Arc::clone(&session));
    let workspace = "6e86cad3-c941-404a-9a19-8ac0ffbe908d";
    session.keep_founding(std::collections::BTreeSet::from([workspace.to_owned()]));
    let caller = Caller::local_person("person").in_workspace(workspace);
    let mut page = host.query(&caller, CatalogueQuery::default());
    assert!(
        matches!(
            page.poll_ready(),
            tilo_actions::remote::PendingPoll::Waiting
        ),
        "an ask of a workspace this session is founding waits"
    );
    assert_eq!(
        session.held_catalogues.lock_recover().len(),
        1,
        "the catalogue is held, not refused"
    );
    // The founding landed: the ask is delivered, and answered by what this session reaches.
    session.keep_founding(std::collections::BTreeSet::new());
    session.release_founding();
    assert!(
        session.held_catalogues.lock_recover().is_empty(),
        "the held catalogue is delivered once the workspace is the service's"
    );
    let deadline = std::time::Instant::now() + WAIT;
    loop {
        match page.poll_ready() {
            tilo_actions::remote::PendingPoll::Waiting => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "the delivered catalogue was never answered"
                );
                std::thread::yield_now();
            }
            tilo_actions::remote::PendingPoll::Ready(answer) => {
                assert!(
                    matches!(answer, Err(ActionCallError::Unavailable { .. })),
                    "a session reaching no dispatch answers no apps' catalogue: {answer:?}"
                );
                return;
            }
            tilo_actions::remote::PendingPoll::Abandoned => {
                panic!("the held catalogue was dropped, not answered")
            }
        }
    }
}

/// The person's devices — their labels, which are here now, and what each can take — are a
/// personal reading: an app reads them only by declaring the `session.devices` kind, and the
/// action that answers the reading is held to the same gate, refused with the same words.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the read, the action, the shells and agents, one gate, read top to bottom"
)]
fn an_app_reads_the_persons_devices_only_by_declaring_them() {
    use tilo_actions::remote::{
        ActionCallError, InvokeArgument, InvokeRequest, RemoteActionTarget,
    };
    use tilo_app_host::services::PublishedResources as _;

    const SETTINGS: &str = "so.tilo.settings";
    const MAIL: &str = "so.tilo.mail";
    const DEVICES: &str = "session:devices";
    const KIND: &str = "session.devices";

    /// The person's devices, as the session serves them: a personal reading with a `read`.
    struct PersonalDevices;

    impl tilo_service::Service for PersonalDevices {
        fn resources(&self) -> Vec<tilo_actions::ResourceSpec> {
            vec![tilo_actions::ResourceSpec::new(DEVICES, KIND, "Devices").with_personal_reading()]
        }

        fn read(&self, resource: &str) -> Option<serde_json::Value> {
            (resource == DEVICES).then(|| serde_json::json!({"devices": []}))
        }

        fn invoke(
            &mut self,
            resource: &str,
            action: &str,
            _: &serde_json::Map<String, serde_json::Value>,
        ) -> Result<tilo_service::Started, tilo_actions::ApiError> {
            Err(tilo_actions::ApiError::Unknown(
                tilo_actions::ActionAddress::new(resource, action),
            ))
        }

        fn poll(&mut self) -> bool {
            false
        }
    }

    /// An app's own resource, no reading of the person's: `session:apps` and its `open-app`.
    struct Apps;

    impl tilo_service::Service for Apps {
        fn resources(&self) -> Vec<tilo_actions::ResourceSpec> {
            vec![
                tilo_actions::ResourceSpec::new("session:apps", "session.apps", "Apps")
                    .with_action(tilo_actions::ActionSpec::typed_operation(
                        "open-app",
                        "",
                        "",
                        tilo_actions::OperationKind::Effect,
                        "session.apps.open",
                        Vec::new(),
                        |_| {
                            tilo_actions::EncodedAction::encode_operation("session.apps.open", &())
                                .unwrap_or_else(|error| tilo_actions::EncodedAction {
                                    type_id: tilo_actions::resource::INVALID_ARGUMENTS_TYPE
                                        .to_owned(),
                                    payload: error.to_string().into_bytes(),
                                })
                        },
                    )),
            ]
        }

        fn read(&self, resource: &str) -> Option<serde_json::Value> {
            (resource == "session:apps").then(|| serde_json::json!({"apps": []}))
        }

        fn invoke(
            &mut self,
            resource: &str,
            action: &str,
            _: &serde_json::Map<String, serde_json::Value>,
        ) -> Result<tilo_service::Started, tilo_actions::ApiError> {
            if resource == "session:apps" && action == "open-app" {
                return Ok(tilo_service::Started::Done(
                    tilo_actions::ActionOutput::default(),
                ));
            }
            Err(tilo_actions::ApiError::Unknown(
                tilo_actions::ActionAddress::new(resource, action),
            ))
        }

        fn poll(&mut self) -> bool {
            false
        }
    }

    let link = crate::app_wire::Link::new(Arc::new(|| {}));
    let launches = Arc::new(crate::launches::Launches::default());
    launches.watching(crate::lists::Lists::fixed(crate::lists::AppLists {
        resource_kinds: [
            (SETTINGS.to_owned(), vec![KIND.to_owned()]),
            (MAIL.to_owned(), vec!["tilo.mail.message".to_owned()]),
        ]
        .into(),
        ..crate::lists::AppLists::default()
    }));
    link.admitting(Arc::clone(&launches));
    let mut services = tilo_service::Services::default();
    services.add(Box::new(PersonalDevices));
    services.add(Box::new(Apps));
    link.serve(&mut services);
    // The shell the session runs itself: its own program, recorded as the session started it.
    launches.started_surface(std::process::id(), "so.tilo.shell", "");
    let session = Arc::new(SessionServices::new(Arc::new(|| {})));
    session.keep_published(Arc::clone(&link) as _);
    session.keep_readings(Arc::clone(&link) as _);
    let host = Host::new(None, Arc::clone(&session));

    // The read: an app that declares the kind reads it; one that does not is told why.
    let app = |app: &str| tilo_app_host::services::Caller {
        app_id: app.to_owned(),
        workspace: String::new(),
        opened_for: None,
    };
    let refused_read = answered(
        || link.serve(&mut services),
        link.snapshot(&app(MAIL), DEVICES),
    )
    .expect("the reading is answered")
    .expect_err("Mail declares no read of the devices");
    assert!(
        refused_read.contains(KIND),
        "the refusal names what it does not declare: {refused_read}"
    );
    answered(
        || link.serve(&mut services),
        link.snapshot(&app(SETTINGS), DEVICES),
    )
    .expect("the reading is answered")
    .expect("Settings declares the devices reading");

    // The action: refused with the same words, admitted by the same gate.
    let action = |provider: &str, resource: &str, action: &str| InvokeRequest {
        asks: false,
        on_behalf_of: None,
        invocation: tilo_actions::InvocationId::new(),
        target: RemoteActionTarget {
            provider: provider.to_owned(),
            address: tilo_actions::ActionAddress::new(resource, action),
        },
        argument: InvokeArgument::None,
        context: None,
        confirmation: None,
        revision: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    };
    let mail = Caller::local_app(MAIL);
    let refused = answered(
        || {},
        host.invoke_within(&mail, action(super::wire_provider(), DEVICES, "read")),
    )
    .expect("the action is answered")
    .expect_err("Mail reads no devices by the action either");
    let ActionCallError::Refused { reason } = refused else {
        panic!("the action is refused in words: {refused:?}");
    };
    assert_eq!(reason, refused_read, "the read's words are the action's");
    // The app that declares the kind passes the gate: it is not refused for the kind it declares.
    let settings = Caller::local_app(SETTINGS);
    let answered_settings = answered(
        || {},
        host.invoke_within(&settings, action(super::wire_provider(), DEVICES, "read")),
    );
    let refused_for_the_kind = matches!(
        &answered_settings,
        Some(Err(ActionCallError::Refused { reason })) if reason == &refused_read
    );
    assert!(
        !refused_for_the_kind,
        "Settings declares the kind and is not refused for it: {answered_settings:?}"
    );
    // A resource that is not a personal reading is untouched by the gate: Mail's own app action
    // is not refused for a reading it never asks.
    assert_eq!(
        link.reading_granted(&app(MAIL), "session:apps"),
        Ok(()),
        "an app resource is no personal reading"
    );
    let answered_app = answered(
        || {},
        host.invoke_within(
            &mail,
            action(super::wire_provider(), "session:apps", "open-app"),
        ),
    );
    let refused_for_a_reading = matches!(
        &answered_app,
        Some(Err(ActionCallError::Refused { reason })) if reason.contains(KIND)
    );
    assert!(
        !refused_for_a_reading,
        "Mail's own app action is not refused for the devices reading: {answered_app:?}"
    );
    // The shell the session runs itself reads the person's devices as its own program, through
    // the same action path: no manifest declares the kind for it.
    let shell = Caller::local_app("so.tilo.shell");
    let answered_shell = answered(
        || {},
        host.invoke_within(&shell, action(super::wire_provider(), DEVICES, "read")),
    );
    let refused_shell = matches!(
        &answered_shell,
        Some(Err(ActionCallError::Refused { reason })) if reason == &refused_read
    );
    assert!(
        !refused_shell,
        "the shell reads the devices as the session's own program: {answered_shell:?}"
    );
    // An agent with no app is refused in words that name it; one acting through an app that
    // declares the kind passes the gate.
    let person = tilo_member_types::PersonId::from_root([7; 32]);
    let agent = Caller::local_agent("claude", person.clone());
    let refused_agent = answered(
        || {},
        host.invoke_within(&agent, action(super::wire_provider(), DEVICES, "read")),
    )
    .expect("the action is answered")
    .expect_err("an agent with no app reads no devices");
    let ActionCallError::Refused { reason } = refused_agent else {
        panic!("the agent is refused in words: {refused_agent:?}");
    };
    assert!(
        reason.contains("claude"),
        "the refusal names the agent: {reason}"
    );
    let through_settings = Caller::local_agent("claude", person).through_app(SETTINGS);
    let answered_agent = answered(
        || {},
        host.invoke_within(
            &through_settings,
            action(super::wire_provider(), DEVICES, "read"),
        ),
    );
    let refused_agent_for_kind = matches!(
        &answered_agent,
        Some(Err(ActionCallError::Refused { reason })) if reason == &refused_read
    );
    assert!(
        !refused_agent_for_kind,
        "an agent through an app that declares the kind passes the gate: {answered_agent:?}"
    );
}

/// What a fake daemon on the other end of the session's link was asked: each read with who the
/// link said asks it.
#[cfg(target_os = "linux")]
type Asked = Arc<
    std::sync::Mutex<
        Vec<(
            Option<Box<tilo_actions::remote::Named>>,
            tilo_actions::remote::ResourceReadRequest,
        )>,
    >,
>;

/// The session's records over a link to a fake daemon whose every frame `answers` answers, with the
/// session's end of the link and what resolves once that end has heard the link end.
#[cfg(target_os = "linux")]
struct Linked {
    records: Arc<ServiceRecords>,
    /// The daemon's end: dropping it ends the link.
    daemon: tilo_action_line::link::Link,
    /// Kept for as long as the records are read: they hold it weakly, as the session does.
    dispatch: Arc<runtime_collab::ShellDispatch>,
    shell: runtime_collab::ShellClient,
    end: runtime_collab::ConnectionEnd,
}

#[cfg(target_os = "linux")]
fn linked(answers: tilo_action_line::link::Answers) -> Linked {
    let (near, far) = std::os::unix::net::UnixStream::pair().expect("a socket pair");
    let daemon = tilo_action_line::link::Link::answering(far, answers, Box::new(|| {}))
        .expect("the daemon's end of the link");
    let (shell, end) = {
        let _entered = tilo_rt::app().handle().enter();
        near.set_nonblocking(true).expect("a nonblocking link");
        let stream = tokio::net::UnixStream::from_std(near).expect("the session's end");
        runtime_collab::ShellClient::open(stream, tilo_action_calls::serve)
    };
    let dispatch = Arc::new(shell.dispatch());
    let records = Arc::new(ServiceRecords {
        state: Some(Arc::downgrade(&dispatch)),
        session: Arc::new(SessionServices::new(Arc::new(|| {}))),
    });
    Linked {
        records,
        daemon,
        dispatch,
        shell,
        end,
    }
}

/// The session's records over a link to a fake daemon that answers each read with `answer`, given
/// who the link said asks it (`None`: the person it was made for), and what it was asked. The link
/// and the dispatch are kept for as long as the records are read.
#[cfg(target_os = "linux")]
fn linked_to_a_daemon(
    answer: impl Fn(
        Option<&Caller>,
        &tilo_actions::remote::ResourceReadRequest,
    ) -> Result<String, ActionCallError>
    + Send
    + Sync
    + 'static,
) -> (
    Arc<ServiceRecords>,
    Asked,
    tilo_action_line::link::Link,
    Arc<runtime_collab::ShellDispatch>,
) {
    use tilo_actions::remote::{RemoteActionFrame, RemoteActionMessage};
    let asked: Asked = Arc::default();
    let answers: tilo_action_line::link::Answers = Arc::new({
        let asked = Arc::clone(&asked);
        move |frame: RemoteActionFrame| {
            let (answered, pending) = tilo_actions::remote::pending();
            match frame.message {
                RemoteActionMessage::ResourceRead {
                    correlation, read, ..
                } => {
                    let asking = frame
                        .named
                        .as_ref()
                        .and_then(|named| named.caller.as_deref().cloned())
                        .map(tilo_actions::remote::KeptCaller::restored);
                    let result = answer(asking.as_ref(), &read);
                    asked.lock_recover().push((frame.named, read));
                    answered.complete(RemoteActionMessage::ResourceReading {
                        correlation,
                        result,
                    });
                }
                other => panic!("the daemon is asked nothing like {other:?}"),
            }
            pending
        }
    });
    let linked = linked(answers);
    (linked.records, asked, linked.daemon, linked.dispatch)
}

/// A read of a workspace's record, held past the revision a view last read, is handed to the
/// device's daemon as it was asked, and as the app that asked it: the daemon decides it at the
/// record's own gate as that app, holds it until the record's next write, and its answer, with
/// the revision it names, is the reader's.
#[cfg(target_os = "linux")]
#[test]
fn a_held_read_of_a_workspace_record_is_the_daemons() {
    use tilo_actions::remote::{
        ReadAnswer, RemoteActionMessage, ResourceReadRequest, ResourceReads as _,
    };
    /// The app whose read this is.
    const APP: &str = "so.tilo.tasks";
    const READING: &str = r#"{"revision":"kept-by-the-daemon","value":{"tasks":[]}}"#;
    let (records, asked, _daemon, _dispatch) = linked_to_a_daemon(|_, _| Ok(READING.to_owned()));
    let read = ResourceReadRequest {
        workspace: "studio".to_owned(),
        app: APP.to_owned(),
        record: "root-t".to_owned(),
        joined: false,
        after: Some("read-before".to_owned()),
        wait_ms: Some(10_000),
        answer: ReadAnswer::Reading,
    };
    let caller = Caller::local_app(APP).in_workspace("studio");
    let answer = tilo_rt::block_on(records.answer_read(&caller, 7, read.clone()))
        .expect("a runtime to read on");
    let (named, asked_read) = {
        let asked = asked.lock_recover();
        let [(named, asked_read)] = asked.as_slice() else {
            panic!("the daemon is asked once, not {} times", asked.len());
        };
        let (named, asked_read) = (named.clone(), asked_read.clone());
        drop(asked);
        (named, asked_read)
    };
    assert_eq!(
        asked_read, read,
        "the read the view gave, at its revision and with its wait"
    );
    let named = named
        .and_then(|named| named.caller.as_deref().cloned())
        .expect("the daemon is told who asks when it is not the person the link was made for");
    assert_eq!(
        named
            .restored()
            .acting()
            .app()
            .map(tilo_member_types::AppId::as_str),
        Some(APP),
        "the daemon decides the read as the app that asked it"
    );
    assert!(
        matches!(&answer, RemoteActionMessage::ResourceReading { result: Ok(answered), .. }
            if answered == READING),
        "the daemon's answer is the reader's: {answer:?}"
    );
}

/// Whether a caller may change a workspace's record is the daemon's decision, asked of it as a
/// decision alone: a caller the daemon lets read the record but not change it is refused the
/// change through the session, and one it lets change the record still may.
#[cfg(target_os = "linux")]
#[test]
fn a_workspace_records_write_decision_is_the_daemons() {
    use tilo_actions::remote::{ReadAnswer, ResourceAddress, ResourceReads as _};
    /// The daemon lets every caller read; it lets them change only this record.
    const CHANGED: &str = "root-t";
    let refusal = || ActionCallError::Refused {
        reason: "the caller's grant reads this record alone".to_owned(),
    };
    let (records, asked, _daemon, _dispatch) =
        linked_to_a_daemon(move |_, read| match read.answer {
            ReadAnswer::WriteDecision if read.record != CHANGED => Err(refusal()),
            ReadAnswer::WriteDecision | ReadAnswer::Decision => Ok("null".to_owned()),
            _ => Ok(r#"{"records":[{"value":{}}]}"#.to_owned()),
        });
    let caller = Caller::local_app("so.tilo.tasks").in_workspace("studio");
    let decide = |record: &str| {
        let address = ResourceAddress {
            workspace: "studio".to_owned(),
            app: "so.tilo.tasks".to_owned(),
            record: record.to_owned(),
        };
        tilo_rt::block_on(async { records.may_write(&caller, &address).await })
            .expect("a runtime to decide on")
    };
    assert_eq!(
        decide("read-alone"),
        Err(refusal()),
        "a caller that may read the record but not change it is refused the change"
    );
    assert_eq!(
        decide(CHANGED),
        Ok(()),
        "a caller that may change the record still may"
    );
    let answers: Vec<_> = asked
        .lock_recover()
        .iter()
        .map(|(_, read)| read.answer)
        .collect();
    assert_eq!(
        answers,
        [ReadAnswer::WriteDecision, ReadAnswer::WriteDecision],
        "each change is decided by the daemon as a change"
    );
}

/// A read of `studio`'s tasks record `record` asked of the session's records as `answer`.
#[cfg(target_os = "linux")]
fn a_tasks_read(
    record: &str,
    answer: tilo_actions::remote::ReadAnswer,
) -> tilo_actions::remote::ResourceReadRequest {
    tilo_actions::remote::ResourceReadRequest {
        workspace: "studio".to_owned(),
        app: "so.tilo.tasks".to_owned(),
        record: record.to_owned(),
        joined: false,
        after: None,
        wait_ms: None,
        answer,
    }
}

/// What the session's records answer `read` as `caller`: the reading, or why there is none. An
/// answer that is no reading of this read is its own error, which no assertion here takes for one.
#[cfg(target_os = "linux")]
fn read_through(
    records: &Arc<ServiceRecords>,
    caller: &Caller,
    read: tilo_actions::remote::ResourceReadRequest,
) -> Result<String, ActionCallError> {
    use tilo_actions::remote::{RemoteActionMessage, ResourceReads as _};
    match tilo_rt::block_on(Arc::clone(records).answer_read(caller, 9, read))
        .expect("a runtime to read on")
    {
        RemoteActionMessage::ResourceReading {
            correlation: 9,
            result,
        } => result,
        other => Err(ActionCallError::Unavailable {
            reason: format!("a read answered with {other:?}"),
        }),
    }
}

/// A caller that may read a workspace's record but not change it, asking through the read API
/// whether it may change it, is refused as the daemon refused it: the session gives no answer of
/// its own that a reader could keep as leave to write.
#[cfg(target_os = "linux")]
#[test]
fn a_read_only_callers_write_decision_asked_as_a_read_is_refused() {
    use tilo_actions::remote::ReadAnswer;
    let refusal = || ActionCallError::Refused {
        reason: "the caller's grant reads this record alone".to_owned(),
    };
    let (records, asked, _daemon, _dispatch) =
        linked_to_a_daemon(move |_, read| match read.answer {
            ReadAnswer::WriteDecision => Err(refusal()),
            ReadAnswer::Decision => Ok("null".to_owned()),
            _ => Ok(r#"{"records":[{"value":{}}]}"#.to_owned()),
        });
    let caller = Caller::local_app("so.tilo.tasks").in_workspace("studio");
    assert_eq!(
        read_through(
            &records,
            &caller,
            a_tasks_read("read-alone", ReadAnswer::WriteDecision)
        ),
        Err(refusal()),
        "a caller that may only read the record is refused the change it asks about"
    );
    let answers: Vec<_> = asked
        .lock_recover()
        .iter()
        .map(|(_, read)| read.answer)
        .collect();
    assert_eq!(
        answers,
        [ReadAnswer::WriteDecision],
        "the daemon is asked the change's decision, once"
    );
}

/// An agent and a person's foreign device each list a workspace's records through the session,
/// and each reaches the daemon as itself, never as the person the session's link was made for.
/// The daemon lists what each may read; the session answers that list as it is: a record a caller
/// may not read is missing from its list, never listed as refused or as an error.
///
/// The daemon's filter itself, each listed record decided as its read is, is the device's record
/// reader's (`tilo-workspace-service`'s `record_reads` `listing`); here it is stood in for by a
/// daemon that lists the agent one record and the foreign device another.
#[cfg(target_os = "linux")]
#[test]
fn an_agent_and_a_foreign_device_list_only_what_each_may_read() {
    use tilo_actions::remote::ReadAnswer;
    /// The person the agent works for and the foreign device belongs to.
    const PERSON: &str = "ada";
    const AGENT: &str = "helper";
    let listing = |records: &[&str]| {
        serde_json::json!({
            "records": records
                .iter()
                .map(|record| serde_json::json!({"app": "so.tilo.tasks", "record": record}))
                .collect::<Vec<_>>(),
        })
        .to_string()
    };
    let (records, asked, _daemon, _dispatch) = linked_to_a_daemon(move |caller, read| {
        assert_eq!(read.answer, ReadAnswer::Listing, "only listings are asked");
        let caller = caller.expect("the daemon is told who lists when it is not the person");
        if caller.agent_called() == Some(AGENT) {
            Ok(listing(&["groceries"]))
        } else if caller.is_foreign_device() {
            Ok(listing(&["chores"]))
        } else {
            panic!("the daemon is asked to list as {caller:?}")
        }
    });
    let agent = Caller::local_agent(AGENT, PERSON).in_workspace("studio");
    let foreign = Caller::local_person(PERSON)
        .from_foreign_device(true)
        .in_workspace("studio");
    for (caller, only, hidden) in [
        (&agent, "groceries", "chores"),
        (&foreign, "chores", "groceries"),
    ] {
        let list = read_through(&records, caller, a_tasks_read("", ReadAnswer::Listing))
            .unwrap_or_else(|error| panic!("{caller:?} lists the records it may read: {error}"));
        let list: serde_json::Value = serde_json::from_str(&list).expect("a listing is JSON");
        let listed = list["records"].as_array().expect("a listing names records");
        assert_eq!(
            listed,
            &[serde_json::json!({"app": "so.tilo.tasks", "record": only})],
            "{caller:?} is listed only what it may read: {list}"
        );
        assert!(
            !list.to_string().contains(hidden),
            "a record {caller:?} may not read is missing from its list, not listed refused: {list}"
        );
    }
    let asked = asked.lock_recover();
    assert_eq!(asked.len(), 2, "each list is asked of the daemon once");
    for ((named, _), foreign_device) in asked.iter().zip([false, true]) {
        let asking = named
            .as_ref()
            .and_then(|named| named.caller.as_deref().cloned())
            .expect("the daemon is told who lists")
            .restored();
        assert_eq!(
            (asking.agent_called(), asking.is_foreign_device()),
            ((!foreign_device).then_some(AGENT), foreign_device),
            "the daemon lists as the agent, then as the foreign device"
        );
    }
}

/// Whether `error` says why in words a person could be shown: a sentence, with none of the names
/// the parts of Tilo call each other by.
#[cfg(target_os = "linux")]
fn in_plain_words(error: &ActionCallError) -> bool {
    let ActionCallError::Unavailable { reason } = error else {
        return false;
    };
    reason.starts_with(char::is_uppercase)
        && reason.ends_with('.')
        && [
            "daemon",
            "provider",
            "link",
            "dispatch",
            "outside their apps",
        ]
        .iter()
        .all(|jargon| !reason.contains(jargon))
}

/// Each read of a workspace's record a view asks while the daemon cannot be asked: plain, held,
/// whether it may change it, and the list of what it may read.
#[cfg(target_os = "linux")]
fn every_kind_of_read() -> Vec<tilo_actions::remote::ResourceReadRequest> {
    use tilo_actions::remote::ReadAnswer;
    let held = tilo_actions::remote::ResourceReadRequest {
        after: Some("read-before".to_owned()),
        wait_ms: Some(10_000),
        ..a_tasks_read("root-t", ReadAnswer::Reading)
    };
    vec![
        a_tasks_read("root-t", ReadAnswer::Reading),
        held,
        a_tasks_read("root-t", ReadAnswer::WriteDecision),
        a_tasks_read("", ReadAnswer::Listing),
    ]
}

/// With no daemon to ask, a read of a workspace's record fails, and says why in words a person
/// could be shown: the session answers none of it itself.
#[cfg(target_os = "linux")]
#[test]
fn a_workspace_read_with_no_daemon_fails_in_plain_words() {
    let records = Arc::new(ServiceRecords {
        state: None,
        session: Arc::new(SessionServices::new(Arc::new(|| {}))),
    });
    let caller = Caller::local_app("so.tilo.tasks").in_workspace("studio");
    for read in every_kind_of_read() {
        let answer = read_through(&records, &caller, read.clone());
        assert!(
            answer.as_ref().is_err_and(in_plain_words),
            "{read:?} fails in plain words with no daemon: {answer:?}"
        );
    }
}

/// A fake daemon that asks nothing of a read but holds it, unanswered, handing the test what would
/// answer it: the daemon holding a read until its record's next write.
#[cfg(target_os = "linux")]
fn holding() -> (
    tilo_action_line::link::Answers,
    std::sync::mpsc::Receiver<
        tilo_actions::remote::Completer<tilo_actions::remote::RemoteActionMessage>,
    >,
) {
    let (to_test, held) = std::sync::mpsc::channel();
    let to_test = std::sync::Mutex::new(to_test);
    let answers: tilo_action_line::link::Answers =
        Arc::new(move |_: tilo_actions::remote::RemoteActionFrame| {
            let (answer, pending) = tilo_actions::remote::pending();
            to_test
                .lock_recover()
                .send(answer)
                .expect("the test hears the daemon hold the read");
            pending
        });
    (answers, held)
}

/// A read held at the daemon when the daemon's end of the link goes is answered, at once, in
/// words a person could be shown: the daemon is gone, never what the line calls its end.
#[cfg(target_os = "linux")]
#[test]
fn a_read_held_at_the_daemon_when_its_link_drops_fails_in_plain_words() {
    use tilo_actions::remote::ReadAnswer;
    let (answers, held) = holding();
    let linked = linked(answers);
    let read = tilo_actions::remote::ResourceReadRequest {
        after: Some("read-before".to_owned()),
        wait_ms: Some(tilo_actions::remote::MAX_REMOTE_WAIT_MS),
        ..a_tasks_read("root-t", ReadAnswer::Reading)
    };
    let reading = std::thread::spawn({
        let records = Arc::clone(&linked.records);
        move || {
            let caller = Caller::local_app("so.tilo.tasks").in_workspace("studio");
            read_through(&records, &caller, read)
        }
    });
    // The daemon holds the read, and its answer is kept unanswered while its end of the link goes.
    let _holding = held
        .recv_timeout(tilo_test_env::hang_left())
        .expect("the read reaches the daemon, which holds it");
    drop(linked.daemon);
    let answer = reading.join().expect("the held read is answered");
    assert!(
        answer.as_ref().is_err_and(in_plain_words),
        "a read held when the link dropped fails in plain words: {answer:?}"
    );
}

/// Once the session's end of the link has heard the daemon's end go, a read of a workspace's
/// record fails, and says why in words a person could be shown: the session answers none of it
/// itself.
#[cfg(target_os = "linux")]
#[test]
fn a_workspace_read_over_a_dropped_link_fails_in_plain_words() {
    let (answers, held) = holding();
    let linked = linked(answers);
    drop(linked.daemon);
    tilo_rt::block_on(linked.end).expect("the session hears its link end");
    let caller = Caller::local_app("so.tilo.tasks").in_workspace("studio");
    for read in every_kind_of_read() {
        let answer = read_through(&linked.records, &caller, read.clone());
        assert!(
            answer.as_ref().is_err_and(in_plain_words),
            "{read:?} fails in plain words once the link dropped: {answer:?}"
        );
    }
    assert!(held.try_recv().is_err(), "nothing reached the daemon");
}

/// While the session follows its link and the device's daemon takes no new one, a read of a
/// workspace's record fails in words a person could be shown, never with the error the dial to
/// the daemon's socket met.
#[cfg(target_os = "linux")]
#[test]
fn a_workspace_read_while_the_daemon_takes_no_new_link_fails_in_plain_words() {
    let (answers, _held) = holding();
    let linked = linked(answers);
    let (told, moves) = std::sync::mpsc::channel();
    let told = std::sync::Mutex::new(told);
    // No daemon listens here: every new link asked of it is refused.
    let socket = std::path::PathBuf::from("/nonexistent/tilo-daemon/socket");
    linked.shell.following(
        linked.end,
        socket,
        Some(Arc::new(move || {
            let _ = told.lock_recover().send(());
        })),
    );
    drop(linked.daemon);
    while !matches!(
        linked.shell.link_status(),
        runtime_collab::ShellLink::Unreachable { .. }
    ) {
        moves
            .recv_timeout(tilo_test_env::hang_left())
            .expect("the session's link moves until the daemon is found unreachable");
    }
    let caller = Caller::local_app("so.tilo.tasks").in_workspace("studio");
    for read in every_kind_of_read() {
        let answer = read_through(&linked.records, &caller, read.clone());
        assert!(
            answer.as_ref().is_err_and(in_plain_words),
            "{read:?} fails in plain words while the daemon takes no link: {answer:?}"
        );
    }
}

/// The session never watches a workspace's record: its held reads are the daemon's. It refuses
/// the watch, never calls it unavailable, which a reader holding a read itself takes for a record
/// still arriving and waits on for good.
#[cfg(target_os = "linux")]
#[test]
fn a_workspace_record_is_refused_a_watch_at_the_session() {
    use tilo_actions::remote::{ResourceAddress, ResourceReads as _, ResourceWake};
    let records = ServiceRecords {
        state: None,
        session: Arc::new(SessionServices::new(Arc::new(|| {}))),
    };
    let (wake, _woken) = ResourceWake::new();
    let watched = tilo_rt::block_on(records.watch(
        &Caller::local_app("so.tilo.tasks").in_workspace("studio"),
        &ResourceAddress {
            workspace: "studio".to_owned(),
            app: "so.tilo.tasks".to_owned(),
            record: "root-t".to_owned(),
        },
        &wake,
    ))
    .expect("a runtime to watch on");
    assert!(
        matches!(watched, Err(ActionCallError::Refused { .. })),
        "a workspace's record is refused a watch here: {watched:?}"
    );
}
