/// An on-demand record the store holds nothing of shows as unavailable at once, and becomes
/// readable when it arrives: the store's notice of the record is what wakes the read, with no
/// clock asking again.
#[test]
#[cfg(unix)]
fn an_absent_record_shows_unavailable_and_is_read_when_it_arrives() {
    let workspace = Uuid::new_v4();
    let route = RouteSpec::document(
        "so.tilo.notes",
        workspace,
        "derived:on-demand@derived:notes@workspace",
    );
    let (peer, changes) = tokio_mpsc::unbounded_channel();
    let broker = FakeBroker {
        captures: Arc::new(std::sync::Mutex::new(Captures {
            record_read_absent_channels: vec![route.channel_id()],
            ..Captures::default()
        })),
        peer_changes: Some(changes),
        ..FakeBroker::default()
    };
    let (fd, captures, thread) = stand_up_fake_broker(broker);
    let mut manager = CollaborationManager::from_sdk_fd_for_test(fd, "so.tilo.notes", workspace);
    manager.join_route(route.clone(), collab_types::document::ResourceType::new(""));
    poll_until(&mut manager, |events| {
        events
            .iter()
            .any(|event| matches!(event, CollabEvent::ResourceUnavailable { route: said } if *said == route))
    });
    // Nothing asks again on a clock: the read waits for the record's own notice. The join's
    // own notices settle first.
    thread::sleep(Duration::from_millis(300));
    let asked = captures.lock().unwrap().record_reads.len();
    thread::sleep(Duration::from_millis(300));
    assert_eq!(
        captures.lock().unwrap().record_reads.len(),
        asked,
        "an absent record is not asked again on a clock"
    );
    // The workspace delivers the record and says so: the route reads it without being asked.
    captures.lock().unwrap().record_read_absent_channels.clear();
    peer.send(change("the on-demand record arrived"))
        .expect("the fake host follows peer changes");
    let events = poll_until(&mut manager, |events| {
        events.iter().any(
            |event| matches!(event, CollabEvent::Document { route: read, .. } if *read == route),
        )
    });
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, CollabEvent::Document { mutation, .. } if mutation.data().is_empty())),
        "the arriving record's changes are delivered"
    );
    drop(manager);
    thread.join().unwrap();
}
