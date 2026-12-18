#![allow(
    clippy::significant_drop_tightening,
    reason = "each test's workspace outlives the endpoints it serves; dropping it early would close them"
)]

use super::*;
use crate::test_support::WorkspaceTree;
use ed25519_dalek::SigningKey;
use std::sync::atomic::Ordering;
use tokio::sync::oneshot;

struct Workspace {
    state: Arc<AppBrokerState>,
    route: CrdtRoute,
    membership: crate::test_support::WorkspaceTreeHandle,
    directories: Rc<LocalActionDirectoryRegistry>,
    fanout: Arc<FanoutState>,
}

impl Workspace {
    /// A workspace whose members are the roots seeded with `members`.
    fn new(members: &[u8]) -> Self {
        Self::serving(members, |services| services)
    }

    /// A workspace like [`Self::new`]'s, served what `serve` adds to its services.
    fn serving(members: &[u8], serve: impl FnOnce(ProcessServices) -> ProcessServices) -> Self {
        let mut workspace = crate::test_support::Workspace::new(
            crate::test_support::WorkspaceId::from_u128(9),
            "Wire",
        );
        for seed in members {
            workspace
                .policy
                .add_member(actor(*seed), crate::test_support::Role::Editor);
        }
        let route = CrdtRoute::record("so.tilo.notes", workspace.id().to_string(), "meeting-notes");
        let mut tree = WorkspaceTree::default();
        tree.workspaces.push(workspace);
        let membership = tree.shared();
        let fanout = Arc::new(FanoutState::new());
        let (state, bridge_rx) = AppBrokerState::new_configured(
            &fanout,
            PeerPublisher::disabled(),
            Some(membership.clone().authority()),
            Some(Arc::new(
                members
                    .iter()
                    .map(|seed| device(*seed).verifying_key().to_bytes())
                    .collect(),
            )),
            None,
            serve(membership.services()),
        );
        fanout.attach_app_broker(state.clone());
        state.ensure_channel(&route.channel_key());
        Self {
            state,
            route,
            membership,
            directories: Rc::new(LocalActionDirectoryRegistry::new(bridge_rx)),
            fanout,
        }
    }

    /// An endpoint of `seed`'s person on its own wire connection, holding
    /// the workspace's route.
    fn endpoint(&self, seed: u8) -> Endpoint {
        let (connection, outgoing, channel) = self.connection(seed);
        Endpoint::serve(connection, outgoing, channel)
    }

    /// A connection of `seed`'s person holding the workspace's route, not yet
    /// served.
    fn connection(
        &self,
        seed: u8,
    ) -> (
        Rc<WireConnection>,
        mpsc::UnboundedReceiver<HostFrame>,
        Record,
    ) {
        self.connection_of(seed, None)
    }

    /// [`Self::connection`], its record of the resource kind `resource_type`.
    fn connection_of(
        &self,
        seed: u8,
        resource_type: Option<&str>,
    ) -> (
        Rc<WireConnection>,
        mpsc::UnboundedReceiver<HostFrame>,
        Record,
    ) {
        let root = SigningKey::from_bytes(&[seed; 32]);
        let admitted = admit_verified_join(
            &self.membership.read(),
            &self.route,
            VerifiedJoinIdentity {
                user_public_key: root.verifying_key().to_bytes(),
                device_public_key: device(seed).verifying_key().to_bytes(),
                capped: false,
            },
        )
        .unwrap();
        let (connection, outgoing) = WireConnection::new(None);
        let hold = self.state.next_peer_id();
        let key = connection.open(ChannelSession::new(Rc::new(JoinedChannel {
            state: self.state.clone(),
            directories: self.directories.clone(),
            channel_id: self.route.channel_key(),
            peer_id: hold,
            connection_id: hold,
            verified_identity: admitted,
            resource_type: resource_type.map(str::to_owned),
            lease: None,
            _hold: None,
        })));
        (connection, outgoing, Record::new(key, ""))
    }

    /// A connection of an app acting as `seed`'s person on `device`, served to an endpoint
    /// naming the workspace's record, which the connection opens on its first call about it.
    fn opening_endpoint(&self, seed: u8, device: &SigningKey) -> Endpoint {
        let peer_id = self.fanout.next_peer_id();
        let service = Rc::new(AppConnection {
            worker: None,
            app_worker: None,
            identity: Some(session::ConnectionIdentity::certified(
                crate::collab_app_broker::tests::device_certificate(
                    &SigningKey::from_bytes(&[seed; 32]),
                    device,
                ),
                None,
            )),
            state: self.state.clone(),
            directories: self.directories.clone(),
            peer_id,
            lease: Rc::new(ConnectionLease {
                local_media: None,
                state: self.state.clone(),
                directories: self.directories.clone(),
                peer_id,
            }),
            holds: route_holds::ConnectionHolds::default(),
        });
        let (connection, outgoing) = WireConnection::new(Some(service));
        Endpoint::serve(
            connection,
            outgoing,
            Record::new(self.route.channel_key(), ""),
        )
    }
}

fn device(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed.wrapping_add(100); 32])
}

fn actor(seed: u8) -> String {
    person_id_for_root(
        SigningKey::from_bytes(&[seed; 32])
            .verifying_key()
            .to_bytes(),
    )
}

struct Endpoint {
    channel: Record,
    stream: tokio::net::UnixStream,
    next_id: u64,
    driver: tokio::task::JoinHandle<Result<(), wire_frame::FrameError>>,
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        self.driver.abort();
    }
}

impl Endpoint {
    fn serve(
        connection: Rc<WireConnection>,
        outgoing: mpsc::UnboundedReceiver<HostFrame>,
        channel: Record,
    ) -> Self {
        let (host, endpoint) = tokio::net::UnixStream::pair().unwrap();
        let (reader, writer) = host.into_split();
        let driver = tokio::task::spawn_local(serve(connection, outgoing, reader, writer));
        Self {
            channel,
            stream: endpoint,
            next_id: 1,
            driver,
        }
    }

    async fn send(&mut self, request: Operation) -> u64 {
        use tokio::io::AsyncWriteExt as _;
        let id = self.next_id;
        self.next_id = id.wrapping_add(1);
        FRAMING
            .write_value_async(&mut self.stream, &Call { id, request })
            .await
            .unwrap();
        self.stream.flush().await.unwrap();
        id
    }

    async fn frame(&mut self) -> HostFrame {
        tilo_test_env::within("the next host frame", async {
            FRAMING.read_value_async(&mut self.stream).await
        })
        .await
        .unwrap()
        .expect("the host keeps the connection open")
    }

    async fn call(&mut self, request: Operation) -> Result<Reply, String> {
        let id = self.send(request).await;
        match self.frame().await {
            HostFrame::Reply {
                id: answered,
                result,
            } if answered == id => result,
            other => panic!("expected the reply to {id}, got {other:?}"),
        }
    }
}

/// The device's copy of the one record the test's route opened, as its workspace service keeps
/// it: an app's changes go in, each change whole, and a window reads the changes past what it
/// holds.
#[derive(Default)]
struct KeptRecord {
    record: Mutex<automerge::Automerge>,
    writes: std::sync::atomic::AtomicUsize,
}

impl crate::services::ResourceServices for KeptRecord {
    fn command(&self, decided: crate::services::Decided) -> crate::services::ResourceAnswer {
        use collab_types::store::wire::{Bytes, Command, Reply};
        let (context, command) = decided.into_parts();
        // A count of the workspace's records names none of them: none is kept of any kind.
        if let Command::Count { .. } = command {
            return Box::pin(std::future::ready(Ok(Reply::Count(0))));
        }
        assert_eq!(
            context.record(),
            Some("meeting-notes"),
            "the route's record"
        );
        let mut record = self.record.lock().unwrap();
        let answer = match command {
            Command::RecordChange {
                changes,
                more: false,
                commit: None,
                record: None,
            } => {
                self.writes.fetch_add(1, Ordering::Relaxed);
                record
                    .load_incremental(&changes.0)
                    .map(|_| Reply::Written)
                    .map_err(|error| error.to_string())
            }
            Command::RecordChanges {
                after,
                from: 0,
                record: None,
            } => {
                let after: Vec<automerge::ChangeHash> =
                    after.iter().map(|head| head.parse().unwrap()).collect();
                Ok(Reply::RecordChanges {
                    changes: Bytes(
                        record
                            .get_changes(&after)
                            .iter()
                            .flat_map(|change| change.raw_bytes().iter().copied())
                            .collect(),
                    ),
                    heads: record.get_heads().iter().map(ToString::to_string).collect(),
                    next: None,
                    pending: false,
                    absent: false,
                })
            }
            other => Err(format!("the record answers no {other:?}")),
        };
        drop(record);
        Box::pin(std::future::ready(answer))
    }
}

/// The device's one reader as the test serves it: every read and change of a record allowed
/// while `allows` says so, and refused after.
struct Decides(AtomicBool);

impl Decides {
    fn decided<'a>(&self, refusal: &str) -> tilo_actions::remote::ReadsAnswer<'a, ()> {
        Box::pin(std::future::ready(if self.0.load(Ordering::Relaxed) {
            Ok(())
        } else {
            Err(tilo_actions::remote::ActionCallError::Refused {
                reason: refusal.into(),
            })
        }))
    }
}

impl tilo_actions::remote::ResourceReads for Decides {
    fn may_read<'a>(
        &'a self,
        _: &'a tilo_actions::remote::Caller,
        _: &'a tilo_actions::remote::ResourceAddress,
    ) -> tilo_actions::remote::ReadsAnswer<'a, ()> {
        self.decided(tilo_actions::remote::RESOURCE_READ_REFUSED)
    }

    fn may_write<'a>(
        &'a self,
        _: &'a tilo_actions::remote::Caller,
        _: &'a tilo_actions::remote::ResourceAddress,
    ) -> tilo_actions::remote::ReadsAnswer<'a, ()> {
        self.decided(tilo_actions::remote::RESOURCE_WRITE_REFUSED)
    }

    fn answer_read(
        self: Arc<Self>,
        _: &tilo_actions::remote::Caller,
        correlation: u64,
        _: tilo_actions::remote::ResourceReadRequest,
    ) -> tilo_actions::remote::ReadingAnswer {
        Box::pin(std::future::ready(
            tilo_actions::remote::RemoteActionMessage::ResourceReading {
                correlation,
                result: Err(tilo_actions::remote::ActionCallError::Unavailable {
                    reason: "the test decides alone".into(),
                }),
            },
        ))
    }
}

impl Workspace {
    /// A workspace like [`Self::new`]'s whose route's record the device keeps, read and changed
    /// as `decides` lets each caller.
    fn keeping_the_record(members: &[u8]) -> (Self, Arc<Decides>, Arc<KeptRecord>) {
        let kept = Arc::new(KeptRecord::default());
        let resources = Arc::clone(&kept) as Arc<dyn crate::services::ResourceServices>;
        let workspace = Self::serving(members, |services| ProcessServices {
            resources: Some(resources),
            ..services
        });
        let decides = Arc::new(Decides(AtomicBool::new(true)));
        workspace
            .state
            .serve_records(Arc::clone(&decides) as Arc<dyn tilo_actions::remote::ResourceReads>);
        (workspace, decides, kept)
    }
}

impl Endpoint {
    /// Ask the device's one store `command` on this endpoint's channel.
    async fn record(
        &mut self,
        command: &collab_types::store::wire::Command,
    ) -> Result<collab_types::store::wire::Reply, String> {
        let channel = self.channel.clone();
        let reply = self
            .call(Operation::Command {
                record: channel.clone(),
                service: Service::Resources,
                body: serde_json::to_vec(command).unwrap(),
                on_behalf_of: Vec::new(),
            })
            .await?;
        let Reply::Answer(answer) = reply else {
            panic!("a store command is answered, not {reply:?}");
        };
        Ok(serde_json::from_slice(&answer).unwrap())
    }

    /// Subscribe this endpoint to its channel's context.
    async fn follow_context(&mut self) -> u64 {
        let channel = self.channel.clone();
        let subscription = self
            .send(Operation::Subscribe {
                record: channel.clone(),
                topic: Topic::Context,
            })
            .await;
        assert_eq!(
            self.frame().await,
            HostFrame::Reply {
                id: subscription,
                result: Ok(Reply::Subscribed),
            }
        );
        // A window opens with the context it shows: the permissions it has and the apps this
        // device installed, which every subscriber is handed as it subscribes.
        assert!(
            matches!(
                self.frame().await,
                HostFrame::Event {
                    subscription: delivered,
                    event: Event::Context(ContextUpdate::Snapshot { .. }),
                } if delivered == subscription
            ),
            "the window opens with its context"
        );
        subscription
    }
}

/// An app's change of a record, as Automerge encodes it: its title set to `title`, on top of
/// `on`.
fn titled(on: &mut automerge::AutoCommit, title: &str) -> Vec<u8> {
    use automerge::transaction::Transactable as _;
    let heads = on.get_heads();
    on.put(automerge::ROOT, "title", title).unwrap();
    on.save_after(&heads)
}

/// A change of the route's record of `changes`, whole.
fn change(changes: Vec<u8>) -> collab_types::store::wire::Command {
    collab_types::store::wire::Command::RecordChange {
        changes: collab_types::store::wire::Bytes(changes),
        more: false,
        commit: None,
        record: None,
    }
}

/// A read of the route's record's changes past `after`, from its first page.
fn changes_after(after: Vec<String>) -> collab_types::store::wire::Command {
    collab_types::store::wire::Command::RecordChanges {
        after,
        from: 0,
        record: None,
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_change_crosses_the_wire_to_the_other_windows_on_the_record() {
    use collab_types::store::wire::Reply as Store;
    tokio::task::LocalSet::new()
        .run_until(async {
            let (workspace, _, _) = Workspace::keeping_the_record(&[4, 5]);
            let mut watcher = workspace.endpoint(4);
            let mut author = workspace.endpoint(5);
            let subscription = watcher.follow_context().await;
            author.follow_context().await;

            // A newer observation request is refused on its own call.
            // The same channel can still write and the peer still follows it.
            let record = author.channel.clone();
            let unsupported = author
                .call(Operation::Command {
                    record,
                    service: Service::Resources,
                    body: br#"{"ObserveRich/999":{"kind":"Note","id":"a"}}"#.to_vec(),
                    on_behalf_of: Vec::new(),
                })
                .await;
            assert!(
                unsupported
                    .unwrap_err()
                    .contains("unknown variant `ObserveRich/999`")
            );

            let mut note = automerge::AutoCommit::new();
            let change = titled(&mut note, "Standup");
            assert!(matches!(
                author.record(&self::change(change.clone())).await,
                Ok(Store::Written)
            ));
            assert_eq!(
                watcher.frame().await,
                HostFrame::Event {
                    subscription,
                    event: Event::Context(ContextUpdate::RecordChanged),
                },
                "the watcher is told the record changed"
            );
            let Ok(Store::RecordChanges {
                changes,
                heads,
                next: None,
                ..
            }) = watcher.record(&changes_after(Vec::new())).await
            else {
                panic!("the watcher reads the record's changes");
            };
            assert_eq!(changes.0, change, "the change the author made");
            assert_eq!(
                heads,
                note.get_heads()
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
            );
            // The author is not told of its own change: the next frame it reads answers its next
            // call.
            assert!(matches!(
                author.record(&changes_after(heads)).await,
                Ok(Store::RecordChanges { changes, .. }) if changes.0.is_empty()
            ));
        })
        .await;
}

/// Whether an app may found a record is asked of what it installed only for a record's change:
/// asking it for each read had the broker read every installed app's manifest per command.
#[tokio::test(flavor = "current_thread")]
async fn only_a_change_asks_whether_the_app_may_found_its_record() {
    use collab_types::store::wire::Reply as Store;
    tokio::task::LocalSet::new()
        .run_until(async {
            let kept = Arc::new(KeptRecord::default());
            let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let workspace = Workspace::serving(&[4], |services| ProcessServices {
                resources: Some(Arc::clone(&kept) as Arc<dyn crate::services::ResourceServices>),
                record_founding: Some({
                    let asked = Arc::clone(&asked);
                    Arc::new(move |_: &str, _: &str| {
                        asked.fetch_add(1, Ordering::Relaxed);
                        true
                    })
                }),
                ..services
            });
            workspace
                .state
                .serve_records(Arc::new(Decides(AtomicBool::new(true)))
                    as Arc<dyn tilo_actions::remote::ResourceReads>);
            let (connection, outgoing, channel) = workspace.connection_of(4, Some("notes.note"));
            let mut app = Endpoint::serve(connection, outgoing, channel);
            for _ in 0..3 {
                assert!(matches!(
                    app.record(&changes_after(Vec::new())).await,
                    Ok(Store::RecordChanges { .. })
                ));
            }
            assert_eq!(asked.load(Ordering::Relaxed), 0, "a read founds nothing");
            let mut note = automerge::AutoCommit::new();
            assert!(matches!(
                app.record(&change(titled(&mut note, "Standup"))).await,
                Ok(Store::Written)
            ));
            assert_eq!(asked.load(Ordering::Relaxed), 1, "a change asks, once");
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_late_joiner_reads_the_record_from_the_device_as_its_reader_decides() {
    use collab_types::store::wire::Reply as Store;
    tokio::task::LocalSet::new()
        .run_until(async {
            let (workspace, decides, _) = Workspace::keeping_the_record(&[6, 8]);
            let mut holder = workspace.endpoint(6);
            holder.follow_context().await;
            let mut note = automerge::AutoCommit::new();
            let first = titled(&mut note, "Groceries");
            let second = titled(&mut note, "Groceries, oat milk");
            let both = [first, second].concat();
            assert!(matches!(
                holder.record(&change(both.clone())).await,
                Ok(Store::Written)
            ));

            let mut joiner = workspace.endpoint(8);
            let Ok(Store::RecordChanges { changes, heads, .. }) =
                joiner.record(&changes_after(Vec::new())).await
            else {
                panic!("the joiner reads the record from the device");
            };
            assert_eq!(changes.0, both, "every change, in order");
            assert!(
                matches!(
                    joiner.record(&changes_after(heads.clone())).await,
                    Ok(Store::RecordChanges {
                        changes,
                        heads: now,
                        next: None,
                        ..
                    })
                        if changes.0.is_empty() && now == heads
                ),
                "nothing past what it holds"
            );

            decides.0.store(false, Ordering::Relaxed);
            let refused = joiner.record(&changes_after(Vec::new())).await.unwrap_err();
            assert!(
                refused.contains(tilo_actions::remote::RESOURCE_READ_REFUSED),
                "{refused}"
            );
            let refused = joiner
                .record(&change(titled(&mut note, "Mine now")))
                .await
                .unwrap_err();
            assert!(
                refused.contains(tilo_actions::remote::RESOURCE_WRITE_REFUSED),
                "{refused}"
            );
            // No other window was asked for the record, and the refused change told nobody: the
            // holder's next frame answers its own next call.
            assert!(holder.record(&changes_after(Vec::new())).await.is_err());
        })
        .await;
}

/// A device that serves no reader of records has nobody to say an app may change or read its
/// record: a channel's change and its read of the record are refused before the store that keeps
/// the record is asked, as the app's own process is refused on its connection.
#[tokio::test(flavor = "current_thread")]
async fn a_channel_on_a_device_serving_no_reader_neither_changes_nor_reads_its_record() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let kept = Arc::new(KeptRecord::default());
            let resources = Arc::clone(&kept) as Arc<dyn crate::services::ResourceServices>;
            let workspace = Workspace::serving(&[5], |services| ProcessServices {
                resources: Some(resources),
                ..services
            });
            let mut app = workspace.endpoint(5);
            let mut note = automerge::AutoCommit::new();
            let changed = app
                .record(&change(titled(&mut note, "Nobody said I may")))
                .await
                .unwrap_err();
            assert!(
                changed.contains("this record can't be changed right now"),
                "{changed}"
            );
            let read = app.record(&changes_after(Vec::new())).await.unwrap_err();
            assert!(
                read.contains("this device serves no reader of records"),
                "{read}"
            );
            assert_eq!(
                kept.writes.load(Ordering::Relaxed),
                0,
                "the store was never asked to change the record"
            );
            assert!(
                kept.record.lock().unwrap().get_heads().is_empty(),
                "the record keeps nothing the app sent"
            );
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_change_sent_in_runs_lands_as_one_write() {
    use collab_types::store::wire::{Bytes, Command, Reply as Store};
    tokio::task::LocalSet::new()
        .run_until(async {
            let (workspace, _, kept) = Workspace::keeping_the_record(&[4, 5]);
            let mut watcher = workspace.endpoint(4);
            let mut author = workspace.endpoint(5);
            let subscription = watcher.follow_context().await;
            author.follow_context().await;
            let mut note = automerge::AutoCommit::new();
            let whole = [
                titled(&mut note, "Plan"),
                titled(&mut note, "Plan, revised"),
            ]
            .concat();

            // Runs cut anywhere, even inside one change, are kept until the last.
            let cuts = [whole.len() / 3, whole.len() * 2 / 3];
            for run in [&whole[..cuts[0]], &whole[cuts[0]..cuts[1]]] {
                assert!(matches!(
                    author
                        .record(&Command::RecordChange {
                            changes: Bytes(run.to_vec()),
                            more: true,
                            commit: None,
                            record: None,
                        })
                        .await,
                    Ok(Store::Written)
                ));
            }
            assert_eq!(
                kept.writes.load(Ordering::Relaxed),
                0,
                "no run is written alone"
            );
            assert!(matches!(
                author.record(&change(whole[cuts[1]..].to_vec())).await,
                Ok(Store::Written)
            ));
            assert_eq!(
                kept.writes.load(Ordering::Relaxed),
                1,
                "the runs are one write"
            );
            assert_eq!(
                watcher.frame().await,
                HostFrame::Event {
                    subscription,
                    event: Event::Context(ContextUpdate::RecordChanged),
                },
                "the watcher is told once, of the whole change"
            );
            assert!(matches!(
                watcher.record(&changes_after(Vec::new())).await,
                Ok(Store::RecordChanges { changes, .. }) if changes.0 == whole
            ));
        })
        .await;
}

/// An app's connection opens a record on its first call naming it, as the person its launch
/// admitted it as: a device the workspace never enrolled opens nothing, the member's own device
/// works in it.
#[tokio::test(flavor = "current_thread")]
async fn a_record_opens_on_the_first_call_naming_it() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let workspace = Workspace::new(&[3]);
            let mut endpoint = workspace.opening_endpoint(3, &device(4));
            let channel = endpoint.channel.clone();
            assert_eq!(
                endpoint
                    .call(Operation::Workspace {
                        record: workspace.route.channel_key(),
                        seen: None,
                    })
                    .await,
                Ok(Reply::Workspace(runtime_collab::WorkspaceStatus::Ready))
            );
            let refused = endpoint
                .call(Operation::Subscribe {
                    record: channel.clone(),
                    topic: Topic::Context,
                })
                .await;
            assert!(
                refused.is_err(),
                "a device the workspace never enrolled opens nothing"
            );
            let mut endpoint = workspace.opening_endpoint(3, &device(3));
            let channel = endpoint.channel.clone();
            assert_eq!(
                endpoint
                    .call(Operation::Subscribe {
                        record: channel,
                        topic: Topic::Context,
                    })
                    .await,
                Ok(Reply::Subscribed)
            );
        })
        .await;
}

/// A store that keeps the app and workspace each command came from.
#[derive(Default)]
struct CountingStore(Mutex<Vec<(String, String)>>);

impl crate::services::ResourceServices for CountingStore {
    fn command(&self, decided: crate::services::Decided) -> crate::services::ResourceAnswer {
        let (context, command) = decided.into_parts();
        let mut asked = self.0.lock().unwrap();
        asked.push((
            context.app_id().to_owned(),
            context.workspace_id().to_owned(),
        ));
        let answer = match command {
            collab_types::store::wire::Command::Count { .. } => {
                Ok(collab_types::store::wire::Reply::Count(asked.len()))
            }
            _ => Ok(collab_types::store::wire::Reply::Written),
        };
        drop(asked);
        Box::pin(std::future::ready(answer))
    }
}

#[tokio::test(flavor = "current_thread")]
async fn an_app_reads_through_its_certified_route_and_its_writes_are_decided_by_the_device_reader()
{
    use collab_types::store::wire::Command;

    tokio::task::LocalSet::new()
        .run_until(async {
            let store = Arc::new(CountingStore::default());
            let served = Arc::clone(&store);
            let workspace = Workspace::serving(&[9], move |services| ProcessServices {
                resources: Some(served),
                ..services
            });
            let decides = Arc::new(Decides(AtomicBool::new(false)));
            let reads: Arc<dyn tilo_actions::remote::ResourceReads> = decides.clone();
            workspace.state.serve_records(reads);
            let (connection, outgoing, handle) = workspace.connection(9);
            let mut endpoint = Endpoint::serve(connection, outgoing, handle.clone());
            let ask = |handle, command: &Command, on_behalf_of| Operation::Command {
                record: handle,
                service: Service::Resources,
                body: serde_json::to_vec(command).unwrap(),
                on_behalf_of,
            };

            let answer = endpoint
                .call(ask(
                    handle.clone(),
                    &Command::Count {
                        kind: "tasks.issue".to_owned(),
                        filters: Vec::new(),
                    },
                    Vec::new(),
                ))
                .await
                .unwrap();
            let Reply::Answer(bytes) = answer else {
                panic!("a command is answered: {answer:?}");
            };
            let reply: collab_types::store::wire::Reply = serde_json::from_slice(&bytes).unwrap();
            assert!(matches!(reply, collab_types::store::wire::Reply::Count(1)));

            let write = Command::Remove {
                kind: "notes.note".to_owned(),
                id: "meeting-notes".to_owned(),
                stamp: tilo_resource_store::Stamp::default(),
            };
            let denied = endpoint
                .call(ask(handle.clone(), &write, Vec::new()))
                .await
                .unwrap_err();
            assert!(denied.contains("may not change this record"), "{denied}");
            assert!(denied.contains(workspace.route.app_id.as_str()), "{denied}");
            assert_eq!(
                *store.0.lock().unwrap(),
                [(
                    workspace.route.app_id.clone(),
                    workspace.route.cluster_id.clone()
                )],
                "only the read reaches the store, under the admitted route"
            );

            // The reader allows the write: it reaches the store, whatever the route's own
            // access says, which decides no resource write.
            decides.0.store(true, Ordering::Relaxed);
            endpoint
                .call(ask(handle.clone(), &write, Vec::new()))
                .await
                .unwrap();
            assert_eq!(store.0.lock().unwrap().len(), 2);

            let (connection, outgoing, handle) = workspace.connection(9);
            let mut endpoint = Endpoint::serve(connection, outgoing, handle.clone());
            let denied = endpoint
                .call(ask(handle.clone(), &write, vec![1; 16]))
                .await
                .unwrap_err();
            assert!(denied.contains("no caller-scoped signer"));
            assert_eq!(store.0.lock().unwrap().len(), 2);
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_service_command_is_answered_or_refused_on_its_call() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let workspace = Workspace::new(&[9]);
            let mut endpoint = workspace.endpoint(9);
            let channel = endpoint.channel.clone();
            for service in [
                Service::BrowserServiceSession,
                Service::LocalFile,
                Service::Connection,
                Service::RetiredCommittedDocument,
                Service::RemoteAction,
                Service::Resources,
            ] {
                let refused = endpoint
                    .call(Operation::Command {
                        record: channel.clone(),
                        service,
                        body: b"not a command".to_vec(),
                        on_behalf_of: Vec::new(),
                    })
                    .await;
                assert!(refused.is_err(), "{service:?} refuses what it cannot read");
            }
            assert!(
                endpoint
                    .call(Operation::Command {
                        record: Record::new("so.tilo.notes/elsewhere", ""),
                        service: Service::RemoteAction,
                        body: Vec::new(),
                        on_behalf_of: Vec::new(),
                    })
                    .await
                    .is_err(),
                "a command names a record the connection holds"
            );
            for report in [
                Report::Continuation {
                    schema_version: 1,
                    metadata: Vec::new(),
                },
                Report::ClearContinuation,
                Report::Handoff(Vec::new()),
                Report::SearchIndex(b"{}".to_vec()),
            ] {
                assert!(
                    endpoint
                        .call(Operation::Publish {
                            record: channel.clone(),
                            publication: Publication::Report(report.clone()),
                        })
                        .await
                        .is_err(),
                    "{report:?}: a channel with no instance or durable workspace reports nothing"
                );
            }
            assert!(
                endpoint
                    .call(Operation::Publish {
                        record: channel.clone(),
                        publication: Publication::Effect {
                            resource: "note:1".into(),
                            action: "archive".into(),
                            update: "{}".into(),
                        },
                    })
                    .await
                    .is_err(),
                "an effect names a terminal update of an action the app publishes"
            );
            for of in [Changes::GroupKeys] {
                assert!(
                    endpoint
                        .call(Operation::Changed {
                            record: channel.clone(),
                            of,
                            after: 0,
                        })
                        .await
                        .is_err(),
                    "{of:?}: a host without the service, or a route it is not for, waits on nothing"
                );
            }
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn an_app_takes_its_invocations_and_answers_only_its_own() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let workspace = Workspace::new(&[13]);
            let mut endpoint = workspace.endpoint(13);
            let channel = endpoint.channel.clone();
            assert_eq!(
                endpoint
                    .call(Operation::Subscribe {
                        record: channel.clone(),
                        topic: Topic::Invocations { stable_ids: true },
                    })
                    .await,
                Ok(Reply::Subscribed)
            );
            for call in [
                InvocationCall::Complete {
                    code: String::new(),
                    message: String::new(),
                },
                InvocationCall::Update("{}".into()),
                InvocationCall::Cancelled,
            ] {
                assert!(
                    endpoint
                        .call(Operation::Invocation {
                            record: channel.clone(),
                            id: 404,
                            call: call.clone(),
                        })
                        .await
                        .is_err(),
                    "{call:?}: an invocation the app was never handed"
                );
            }
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn an_app_publishes_its_action_surface_as_a_change() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let workspace = Workspace::new(&[14]);
            let mut endpoint = workspace.endpoint(14);
            let channel = endpoint.channel.clone();
            let reset = serde_json::to_string(&runtime_collab::SurfaceDelta {
                reset: true,
                ..runtime_collab::SurfaceDelta::default()
            })
            .unwrap();
            assert_eq!(
                endpoint
                    .call(Operation::Publish {
                        record: channel.clone(),
                        publication: Publication::Surface(reset),
                    })
                    .await,
                Ok(Reply::Done)
            );
            assert!(
                endpoint
                    .call(Operation::Publish {
                        record: channel.clone(),
                        publication: Publication::Surface("{}".into()),
                    })
                    .await
                    .is_err(),
                "a surface change that does not read is refused"
            );
        })
        .await;
}

/// What the device's own services publish (`device:server`), as the shell link reads it: a
/// reading and an action only for the Settings app, and a count of what asked it.
#[derive(Default)]
struct DeviceServer {
    readings: std::sync::atomic::AtomicUsize,
    actions: std::sync::atomic::AtomicUsize,
}

impl crate::services::PublishedResources for DeviceServer {
    fn snapshot(
        &self,
        caller: &crate::services::Caller,
        resource: &str,
    ) -> oneshot::Receiver<Result<crate::services::Reading, String>> {
        let (reply, answered) = oneshot::channel();
        let answer = if resource != "device:server" {
            Ok((0, None))
        } else if caller.app_id == "so.tilo.settings" {
            self.readings.fetch_add(1, Ordering::Relaxed);
            Ok((1, Some(br#"{"work":{"from":"nobody"}}"#.to_vec())))
        } else {
            Err("this device's server settings are Settings' to show".to_owned())
        };
        let _ = reply.send(answer);
        answered
    }

    fn watch(
        &self,
        _: &crate::services::Caller,
        _: &str,
        _: mpsc::UnboundedSender<runtime_collab::wire::Event>,
    ) -> Result<crate::services::ResourceWatch, String> {
        Err("nothing watches the device's own resources here".to_owned())
    }

    fn unwatch(&self, _: crate::services::ResourceWatch) {}

    fn invoke(
        &self,
        caller: &crate::services::Caller,
        resource: &str,
        _: &str,
        _: Vec<u8>,
    ) -> oneshot::Receiver<runtime_collab::wire::Receipt> {
        let (reply, answered) = oneshot::channel();
        let receipt = if resource == "device:server" && caller.app_id == "so.tilo.settings" {
            self.actions.fetch_add(1, Ordering::Relaxed);
            runtime_collab::wire::Receipt::Done(Vec::new())
        } else {
            runtime_collab::wire::Receipt::Refused {
                code: "refused".to_owned(),
                message: "this device's server settings are Settings' to show".to_owned(),
            }
        };
        let _ = reply.send(receipt);
        answered
    }
}

/// An app's own connection names another app's id in a read and in an action: the device's own
/// services publish `device:server`, and answer it only for Settings there. The app's connection
/// is decided as the app it was admitted as, and the device's published resource is never asked.
#[tokio::test(flavor = "current_thread")]
async fn an_apps_own_connection_is_never_answered_as_another_app() {
    use tilo_actions::api::ActionAddress;
    use tilo_actions::remote::{
        InvokeRequest, RemoteActionFrame, RemoteActionMessage, ResourceReadRequest,
    };

    tokio::task::LocalSet::new()
        .run_until(async {
            let device = Arc::new(DeviceServer::default());
            let workspace = Workspace::serving(&[9], {
                let device = Arc::clone(&device);
                move |services| ProcessServices {
                    published: Some(
                        Arc::clone(&device) as Arc<dyn crate::services::PublishedResources>
                    ),
                    ..services
                }
            });
            let mut endpoint = workspace.endpoint(9);
            let channel = endpoint.channel.clone();

            let read = RemoteActionMessage::ResourceRead {
                correlation: 1,
                on_behalf_of: None,
                read: ResourceReadRequest {
                    workspace: workspace.route.cluster_id.clone(),
                    app: "so.tilo.settings".to_owned(),
                    record: "device:server".to_owned(),
                    joined: false,
                    after: None,
                    wait_ms: None,
                    answer: tilo_actions::remote::ReadAnswer::Reading,
                },
            };
            let answered = endpoint
                .call(Operation::Command {
                    record: channel.clone(),
                    service: Service::RemoteAction,
                    body: RemoteActionFrame::new(read).encode().unwrap(),
                    on_behalf_of: Vec::new(),
                })
                .await;
            if let Ok(Reply::Answer(bytes)) = answered
                && let Ok(frame) = RemoteActionFrame::decode(&bytes)
                && let RemoteActionMessage::ResourceReading { result, .. } = frame.message
            {
                assert!(
                    !result
                        .as_deref()
                        .is_ok_and(|reading| reading.contains("nobody")),
                    "an app's read names Settings, and is decided as the app: {result:?}"
                );
            }
            assert_eq!(
                device.readings.load(Ordering::Relaxed),
                0,
                "the device's published reading answers no app's connection on its own"
            );

            let invoke = RemoteActionMessage::Invoke(InvokeRequest::plain(
                tilo_actions::remote::RemoteActionTarget {
                    provider: "so.tilo.settings".to_owned(),
                    address: ActionAddress::new("device:server", "set-work"),
                },
                serde_json::Map::from_iter([(
                    "work".to_owned(),
                    serde_json::Value::from("anyone"),
                )]),
            ));
            let answered = endpoint
                .call(Operation::Command {
                    record: channel.clone(),
                    service: Service::RemoteAction,
                    body: RemoteActionFrame::new(invoke).encode().unwrap(),
                    on_behalf_of: Vec::new(),
                })
                .await;
            if let Ok(Reply::Answer(bytes)) = answered
                && let Ok(frame) = RemoteActionFrame::decode(&bytes)
                && let RemoteActionMessage::Receipt(receipt) = frame.message
            {
                assert!(
                    !matches!(
                        receipt.status,
                        tilo_actions::remote::ReceiptStatus::Completed { .. }
                    ),
                    "an app's action names Settings, and is decided as the app: {receipt:?}"
                );
            }
            assert_eq!(
                device.actions.load(Ordering::Relaxed),
                0,
                "the device's published action answers no app's connection on its own"
            );
        })
        .await;
}

/// The device's one reader, slow to answer a reading: a reading it takes holds the thread that
/// asked until the test lets it go, as one that waits for another app or the network does.
struct SlowReading {
    taken: mpsc::UnboundedSender<()>,
    let_go: Mutex<std::sync::mpsc::Receiver<()>>,
}

impl tilo_actions::remote::ResourceReads for SlowReading {
    fn may_read<'a>(
        &'a self,
        _: &'a tilo_actions::remote::Caller,
        _: &'a tilo_actions::remote::ResourceAddress,
    ) -> tilo_actions::remote::ReadsAnswer<'a, ()> {
        Box::pin(std::future::ready(Ok(())))
    }

    fn may_write<'a>(
        &'a self,
        _: &'a tilo_actions::remote::Caller,
        _: &'a tilo_actions::remote::ResourceAddress,
    ) -> tilo_actions::remote::ReadsAnswer<'a, ()> {
        Box::pin(std::future::ready(Ok(())))
    }

    fn answer_read(
        self: Arc<Self>,
        _: &tilo_actions::remote::Caller,
        correlation: u64,
        _: tilo_actions::remote::ResourceReadRequest,
    ) -> tilo_actions::remote::ReadingAnswer {
        let _ = self.taken.send(());
        let let_go = self
            .let_go
            .lock()
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(5));
        Box::pin(std::future::ready(
            tilo_actions::remote::RemoteActionMessage::ResourceReading {
                correlation,
                result: let_go.map(|()| "let go".to_owned()).map_err(|_| {
                    tilo_actions::remote::ActionCallError::Unavailable {
                        reason: "nobody let the reading go".into(),
                    }
                }),
            },
        ))
    }
}

/// An app's reading that holds its reader leaves the broker answering everything else: another
/// window's count of the store is answered while the reading still waits, and the reading is let
/// go only after it.
#[tokio::test(flavor = "current_thread")]
async fn a_slow_reading_leaves_the_store_answering_every_other_call() {
    use tilo_actions::remote::{RemoteActionFrame, RemoteActionMessage, ResourceReadRequest};

    tokio::task::LocalSet::new()
        .run_until(async {
            let kept = Arc::new(KeptRecord::default());
            let workspace = Workspace::serving(&[9], {
                let kept = Arc::clone(&kept) as Arc<dyn crate::services::ResourceServices>;
                move |services| ProcessServices {
                    resources: Some(kept),
                    ..services
                }
            });
            let (taken, mut reading_taken) = mpsc::unbounded_channel();
            let (let_go, held) = std::sync::mpsc::channel();
            workspace.state.serve_records(Arc::new(SlowReading {
                taken,
                let_go: Mutex::new(held),
            }));
            let mut reading = workspace.endpoint(9);
            let mut counting = workspace.endpoint(9);

            let read = RemoteActionMessage::ResourceRead {
                correlation: 1,
                on_behalf_of: None,
                read: ResourceReadRequest {
                    workspace: workspace.route.cluster_id.clone(),
                    app: "so.tilo.notes".to_owned(),
                    record: "meeting-notes".to_owned(),
                    joined: false,
                    after: None,
                    wait_ms: None,
                    answer: tilo_actions::remote::ReadAnswer::Reading,
                },
            };
            let channel = reading.channel.clone();
            let asked = reading
                .send(Operation::Command {
                    record: channel,
                    service: Service::RemoteAction,
                    body: RemoteActionFrame::new(read).encode().unwrap(),
                    on_behalf_of: Vec::new(),
                })
                .await;
            tilo_test_env::within("the reader takes the reading", reading_taken.recv())
                .await
                .expect("the reader is asked");

            let counted_from = std::time::Instant::now();
            let counted = counting
                .record(&collab_types::store::wire::Command::Count {
                    kind: "note".to_owned(),
                    filters: Vec::new(),
                })
                .await;
            let took = counted_from.elapsed();
            assert!(
                matches!(counted, Ok(collab_types::store::wire::Reply::Count(0))),
                "the store counts: {counted:?}"
            );
            eprintln!("a count beside the held reading took {took:?}");
            assert!(
                took < std::time::Duration::from_millis(100),
                "a count waits for no reading: {took:?}"
            );

            let_go.send(()).unwrap();
            let HostFrame::Reply {
                id,
                result: Ok(Reply::Answer(bytes)),
            } = reading.frame().await
            else {
                panic!("the reading is answered");
            };
            assert_eq!(id, asked);
            let RemoteActionMessage::ResourceReading { result, .. } =
                RemoteActionFrame::decode(&bytes).unwrap().message
            else {
                panic!("a reading answers a reading");
            };
            assert_eq!(
                result.as_deref(),
                Ok("let go"),
                "the reading waited until the count was answered"
            );
        })
        .await;
}

impl Workspace {
    /// A connection the launcher attested as `app`, acting as `seed`'s person, served to an
    /// endpoint naming `route`'s record, which it opens on its first call; with the launch it
    /// speaks for and the peer id its first record is held as.
    fn launched_endpoint(
        &self,
        seed: u8,
        app: &str,
        route: &CrdtRoute,
    ) -> (Endpoint, Arc<app_process::LocalAppConnection>, u64) {
        let peer_id = self.fanout.next_peer_id();
        let (host, _app) = tokio::net::UnixStream::pair().unwrap();
        let launch = app_process::LocalAppConnection::attested(
            app.to_owned(),
            route.cluster_id.clone(),
            app_process::PeerProcess::from_socket(&host).unwrap(),
            crate::services::AuthenticatedApplicationLaunch {
                continuation_instance: None,
                launch_ticket: None,
                windowless: false,
                opened_for: None,
                opened_with: None,
            },
        )
        .unwrap();
        let service = Rc::new(AppConnection {
            worker: None,
            app_worker: None,
            identity: Some(session::ConnectionIdentity::certified(
                crate::collab_app_broker::tests::device_certificate(
                    &SigningKey::from_bytes(&[seed; 32]),
                    &device(seed),
                ),
                None,
            )),
            state: self.state.clone(),
            directories: self.directories.clone(),
            peer_id,
            lease: Rc::new(ConnectionLease {
                local_media: Some(Arc::clone(&launch)),
                state: self.state.clone(),
                directories: self.directories.clone(),
                peer_id,
            }),
            holds: route_holds::ConnectionHolds::default(),
        });
        let (connection, outgoing) = WireConnection::new(Some(service));
        let endpoint = Endpoint::serve(connection, outgoing, Record::new(route.channel_key(), ""));
        (endpoint, launch, peer_id)
    }
}

/// One action on `resource`, of `kind`, as an app's window publishes it.
fn one_action(resource: &str, kind: &str) -> String {
    use runtime_collab::{SHAPE_ID_BYTES, SurfaceDelta, SurfaceResource};
    let action = ActionDescriptor {
        did: None,
        state: tilo_actions::ActionState::default(),
        semantic_identity: None,
        address: tilo_actions::ActionAddress::new(resource, "open"),
        resource_kind: kind.into(),
        resource_label: "Accounts".into(),
        action_label: "Open".into(),
        keywords: Vec::new(),
        icon: None,
        description: None,
        locus: tilo_actions::ExecutionLocus::ClientLocal,
        kind: tilo_actions::OperationKind::View,
        params: Vec::new(),
        contract: tilo_actions::ActionContract {
            kind: tilo_actions::ActionKind::Undoable,
            ..Default::default()
        },
        view: None,
        input: InputSpec::None,
    };
    let (shape, template) = ([1; SHAPE_ID_BYTES], [2; SHAPE_ID_BYTES]);
    serde_json::to_string(&SurfaceDelta {
        reset: true,
        shapes: vec![(shape, action.shape())],
        templates: vec![(template, vec![shape])],
        resources: vec![SurfaceResource {
            resource: resource.into(),
            fields: action.resource_fields(),
            template,
            unavailable: Vec::new(),
        }],
        removed: Vec::new(),
    })
    .unwrap()
}

impl Endpoint {
    /// Take the invocations of what this endpoint's app publishes.
    async fn take_invocations(&mut self) -> u64 {
        let record = self.channel.clone();
        let subscription = self
            .send(Operation::Subscribe {
                record,
                topic: Topic::Invocations { stable_ids: true },
            })
            .await;
        assert_eq!(
            self.frame().await,
            HostFrame::Reply {
                id: subscription,
                result: Ok(Reply::Subscribed),
            }
        );
        subscription
    }

    /// The id of the next invocation the broker hands this endpoint's app.
    async fn handed(&mut self, subscription: u64) -> u64 {
        match self.frame().await {
            HostFrame::Event {
                subscription: delivered,
                event: Event::Invocation(invocation),
            } if delivered == subscription => invocation.id,
            other => panic!("expected an invocation, got {other:?}"),
        }
    }

    /// Answer the invocation `id` as done.
    async fn complete(&mut self, id: u64) -> Result<Reply, String> {
        let record = self.channel.clone();
        self.call(Operation::Invocation {
            record,
            id,
            call: InvocationCall::Complete {
                code: String::new(),
                message: String::new(),
            },
        })
        .await
    }

    /// Ask the broker for the actions this endpoint's channel may call.
    async fn catalogue(&mut self) -> Result<Reply, String> {
        let record = self.channel.clone();
        let ask = tilo_actions::remote::RemoteActionMessage::CatalogueRequest {
            correlation: 1,
            query: tilo_actions::remote::CatalogueQuery::default(),
        };
        self.call(Operation::Command {
            record,
            service: Service::RemoteAction,
            body: tilo_actions::remote::RemoteActionFrame::new(ask)
                .encode()
                .unwrap(),
            on_behalf_of: Vec::new(),
        })
        .await
    }
}

/// Start the person `seed`'s call of `open` on `resource`, which the broker routes to the
/// connection `peer` that publishes it.
fn call_published(
    workspace: &Workspace,
    peer: u64,
    resource: &str,
    seed: u8,
) -> std::sync::mpsc::Receiver<InvocationCompletion> {
    workspace
        .state
        .start_invocation_confirmed_for_origin(
            peer,
            resource,
            "open",
            InvocationInputs {
                original_request: None,
                requested: None,
                caller: None,
                execution: None,
                argument: None,
                actor: &BrokerActor::person(actor(seed).as_str()),
                confirmation_token: None,
                context: None,
            },
            None,
        )
        .map_err(|refused| refused.to_string())
        .unwrap()
        .start_blocking(&workspace.state)
        .unwrap()
        .completion
}

/// An app holding a record Settings keeps for the whole workspace, which any app of the
/// workspace opens, speaks only for itself there: it publishes no action as Settings, so no call
/// of Settings' actions is routed to it and answered by it, and its own calls on that record are
/// never decided as Settings'.
#[tokio::test(flavor = "current_thread")]
async fn an_app_on_another_apps_record_never_answers_or_calls_as_that_app() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let workspace = Workspace::new(&[9]);
            let accounts = CrdtRoute::record(
                "so.tilo.settings",
                workspace.route.cluster_id.clone(),
                "derived:tilo.accounts@tab:0000000000000000",
            );
            let (mut other, _launch, peer) =
                workspace.launched_endpoint(9, "com.example.other", &accounts);

            let published = other
                .call(Operation::Publish {
                    record: other.channel.clone(),
                    publication: Publication::Surface(one_action("accounts:1", "tilo.accounts")),
                })
                .await;
            // Where the surface went up, Settings' action is routed to the other app's
            // connection: what it answers is what the person's call hears.
            let resolved = if published.is_ok() {
                let invocations = other.take_invocations().await;
                let completion = call_published(&workspace, peer, "accounts:1", 9);
                let id = other.handed(invocations).await;
                let completed = other.complete(id).await;
                Some((
                    completed,
                    completion.recv_timeout(tilo_test_env::hang_bound()),
                ))
            } else {
                None
            };
            assert_eq!(
                resolved, None,
                "com.example.other published Settings' action, and its answer resolved the \
                 person's call of it"
            );
            let refused = published.expect_err("the surface is refused");
            assert!(
                refused.contains("com.example.other speaks only for its own records"),
                "the refusal says why: {refused}"
            );
            let called = other.catalogue().await;
            assert!(
                called
                    .as_ref()
                    .is_err_and(|refused| refused.contains("never for so.tilo.settings's")),
                "the other app's call on Settings' record is not decided as Settings': {called:?}"
            );
        })
        .await;
}

/// An app's answer to a call routed to it lands only while the launch it was handed to lives:
/// once its process is gone, a connection left behind answers nothing, publishes nothing and
/// calls nothing as it.
#[tokio::test(flavor = "current_thread")]
async fn an_answer_lands_only_while_the_launch_that_took_the_call_lives() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let workspace = Workspace::new(&[9]);
            let route = workspace.route.clone();
            let (mut notes, launch, peer) = workspace.launched_endpoint(9, "so.tilo.notes", &route);
            assert_eq!(
                notes
                    .call(Operation::Publish {
                        record: notes.channel.clone(),
                        publication: Publication::Surface(one_action("note:1", "notes.note")),
                    })
                    .await,
                Ok(Reply::Done),
                "an app publishes its own actions on its own record"
            );
            let invocations = notes.take_invocations().await;
            let completion = call_published(&workspace, peer, "note:1", 9);
            let id = notes.handed(invocations).await;

            // The process the launcher released ends, as its monitor sees it.
            launch.stop();
            let completed = notes.complete(id).await;
            let heard = completion.try_recv();
            assert!(
                heard.is_err(),
                "an answer from a launch that ended resolved the person's call: {completed:?}, \
                 {heard:?}"
            );
            assert!(
                completed
                    .as_ref()
                    .is_err_and(|refused| refused.contains("so.tilo.notes has ended")),
                "the answer is refused, saying why: {completed:?}"
            );
            let republished = notes
                .call(Operation::Publish {
                    record: notes.channel.clone(),
                    publication: Publication::Surface(one_action("note:2", "notes.note")),
                })
                .await;
            assert!(
                republished.is_err(),
                "an ended launch publishes nothing: {republished:?}"
            );
            let called = notes.catalogue().await;
            assert!(called.is_err(), "an ended launch calls nothing: {called:?}");
        })
        .await;
}
