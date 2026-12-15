tilo_automerge_isolate::test_worker!();

use super::*;

fn view(strip: u64) -> PersonView {
    PersonView {
        front_strip: Some(tilo_desktop_model::StripId(strip)),
        ..PersonView::default()
    }
}

tilo_test_env::scenario! {
    fn a_view_is_written_only_once_it_rests_and_between_writes;

    phase a_view_that_did_not_move_is_not_written;
    // A view that did not move is not written again: the look that finds it writes nothing.
    {
        let written = view(11);
        let mut held = Held {
            read: true,
            written: Some(Written::View(written.clone())),
            ..Held::default()
        };
        assert_eq!(rested(&mut held, &written, false), None);
    }

    phase a_view_is_written_once_it_rests;
    // A view is written once it rests, not on the look that found it move: a drag or a burst of
    // switches changes it on every look and is one write when it is over.
    {
        let mut held = Held {
            read: true,
            ..Held::default()
        };
        assert_eq!(
            rested(&mut held, &view(11), false),
            None,
            "the look that found it"
        );
        assert_eq!(
            rested(&mut held, &view(11), false),
            Some(view(11)),
            "the look after it, unchanged"
        );
        assert_eq!(
            rested(&mut held, &view(12), false),
            None,
            "a look that moved it again writes nothing yet"
        );
        assert_eq!(rested(&mut held, &view(12), false), Some(view(12)));
    }

    phase a_view_is_written_only_between_writes_and_after_a_read;
    // A write of the view under way holds the look back, and a record this device has not read is
    // not written over.
    {
        let mut held = Held::default();
        assert_eq!(
            rested(&mut held, &view(11), false),
            None,
            "the record was not read"
        );
        held.read = true;
        held.writing = Some(Going::View(Box::new(Publishing {
            writing: crate::landing::Writing::write(
                std::sync::Arc::new(|| {}) as tilo_service::Wake,
                async {
                    Err(crate::WriteRefusal::Refused(
                        "the test writes nothing".to_owned(),
                    ))
                },
            ),
            candidate: automerge::AutoCommit::new(),
            replaced: None,
            revision: None,
        })));
        assert_eq!(
            rested(&mut held, &view(11), false),
            None,
            "a write is under way"
        );
        held.writing = None;
        let _ = rested(&mut held, &view(11), false);
        assert_eq!(rested(&mut held, &view(11), false), Some(view(11)));
    }

    phase a_view_that_could_not_be_read_is_written_once_it_can;
    // A look that cannot read the view here writes nothing of it; the look that can writes the
    // person's view, the one a session ends with as well.
    {
        let mut held = Held {
            read: true,
            unreadable: true,
            ..Held::default()
        };
        assert_eq!(
            rested(&mut held, &view(13), true),
            None,
            "the view cannot be read here yet"
        );
        held.unreadable = false;
        assert_eq!(
            rested(&mut held, &view(13), true),
            Some(view(13)),
            "read here, the view is written"
        );
    }
}

fn workspace_id() -> WorkspaceId {
    WorkspaceId::parse("00000000-0000-4000-8000-000000000042").expect("an id")
}

/// A strip of one window, `title`, with ids minted by `ids`; the window's id beside it.
fn strip_of(
    ids: &mut tilo_desktop_model::IdMinter,
    title: &str,
) -> (tilo_desktop_model::Strip, u64) {
    let (strip, group, tab) = (ids.mint(), ids.mint(), ids.mint());
    let mut held = tilo_desktop_model::Strip::new(tilo_desktop_model::StripId(strip), title);
    held.window_groups.push(tilo_desktop_model::WindowGroup {
        id: group,
        tabs: vec![tilo_desktop_model::Tab {
            id: tab,
            title: title.to_owned(),
            tile: tilo_desktop_model::TileContent::Stub {
                kind: tilo_desktop_model::AppKind::Other(title.to_owned()),
                label: title.to_owned(),
            },
            app_title: None,
            view: String::new(),
            pinned: false,
        }],
        active_tab: tab,
        width: tilo_desktop_model::WindowWidth::Normal,
        maximized: false,
        focus_history: Vec::new(),
    });
    (held, tab)
}

/// Write `strips` as the layout of the workspace into `doc`, as another device does.
fn lay_out(doc: &mut automerge::AutoCommit, strips: Vec<tilo_desktop_model::Strip>) {
    laid_out_as(doc, strips, |doc| {
        shared_resource::change_message("ada", doc)
    });
}

/// [`lay_out`], committed with the message `message` writes for the layout as written. The
/// record is founded first, as the workspace's store founds it
/// (`tilo_desktop_model::record::founding`): its containers stand before the first entry, so
/// taking back the step that placed a window leaves the strip it stood in.
fn laid_out_as(
    doc: &mut automerge::AutoCommit,
    strips: Vec<tilo_desktop_model::Strip>,
    message: impl FnOnce(&automerge::AutoCommit) -> String,
) {
    tilo_desktop_model::record::found_into(&workspace_id().to_string(), doc)
        .expect("the layout's record is founded");
    let mut workspace = Workspace::new(workspace_id(), "Layout");
    workspace.strips = strips;
    let desktop = tilo_desktop_model::ownership::SharedDesktop {
        tree: Layout {
            active: workspace_id(),
            workspaces: vec![workspace],
            ..Layout::default()
        },
        ..tilo_desktop_model::ownership::SharedDesktop::default()
    };
    shared_resource::write(doc, &desktop).expect("the layout is written");
    let message = message(doc);
    doc.commit_with(automerge::transaction::CommitOptions::default().with_message(message));
}

/// The windows of each strip of the layout `doc` holds, by the strip's name.
fn strips_in(doc: &automerge::AutoCommit) -> Vec<(String, BTreeSet<u64>)> {
    let layout = shared_resource::read(doc, None).expect("a layout");
    let workspace = layout.tree.workspaces.first().expect("the workspace");
    let strips = workspace.strips.iter();
    strips
        .map(|strip| {
            let tabs = strip.window_groups.iter().flat_map(|group| &group.tabs);
            (strip.name.clone(), tabs.map(|tab| tab.id).collect())
        })
        .collect()
}

/// Ada makes a strip with her window in it and Bob opens his in that strip: when she takes her
/// step back, her window goes and the strip stays with his.
#[test]
fn an_undo_never_takes_another_persons_window_from_the_strip() {
    let as_person = |person: &str, device: u8| {
        automerge::ActorId::from(ui::history_source::authors::device_actor(
            person.as_bytes(),
            &automerge::ActorId::from(vec![device; 32]),
        ))
    };
    let mut adas = tilo_desktop_model::IdMinter::new(7);
    let main = tilo_desktop_model::Strip::new(tilo_desktop_model::StripId(adas.mint()), "Main");
    let mut doc = automerge::AutoCommit::new().with_actor(as_person("ada", 1));
    laid_out_as(&mut doc, vec![main.clone()], |doc| {
        shared_resource::housekeeping_message("ada", doc)
    });
    let (made, hers) = strip_of(&mut adas, "Made");
    laid_out_as(&mut doc, vec![main.clone(), made.clone()], |doc| {
        shared_resource::step_message(&shared_resource::step_context("ada"), "ada", doc)
    });

    let mut bobs = doc.fork().with_actor(as_person("bob", 2));
    let (his_strip, his) = strip_of(&mut tilo_desktop_model::IdMinter::new(9), "His");
    let mut shared = made;
    shared.window_groups.extend(his_strip.window_groups);
    laid_out_as(&mut bobs, vec![main, shared], |doc| {
        shared_resource::step_message(&shared_resource::step_context("bob"), "bob", doc)
    });
    tilo_desktop_model::merge::merge_into(&mut doc, &bobs).expect("Bob's change merges");
    assert_eq!(
        strips_in(&doc),
        vec![
            ("Main".to_owned(), BTreeSet::new()),
            ("Made".to_owned(), BTreeSet::from([hers, his])),
        ]
    );

    let mut log = history(&mut doc);
    assert!(
        log.undo_as(&mut doc, Some(&user("ada")), None, None)
            .is_some(),
        "Ada has a step to take back"
    );
    doc.commit();
    assert_eq!(
        strips_in(&doc),
        vec![
            ("Main".to_owned(), BTreeSet::new()),
            ("Made".to_owned(), BTreeSet::from([his])),
        ],
        "her window goes, his stays in the strip"
    );
}

/// The session's history of a layout begins when it first reads it and is kept for every step
/// after: a step Ada takes on her other device that reaches this one later is her newest, so her
/// undo here takes that back before her older step made here.
#[test]
fn a_step_from_the_persons_other_device_is_the_next_one_taken_back() {
    let as_person = |person: &str, device: u8| {
        automerge::ActorId::from(ui::history_source::authors::device_actor(
            person.as_bytes(),
            &automerge::ActorId::from(vec![device; 32]),
        ))
    };
    let step = |doc: &automerge::AutoCommit| {
        shared_resource::step_message(&shared_resource::step_context("ada"), "ada", doc)
    };
    let mut ids = tilo_desktop_model::IdMinter::new(7);
    let main = tilo_desktop_model::Strip::new(tilo_desktop_model::StripId(ids.mint()), "Main");
    let mut doc = automerge::AutoCommit::new().with_actor(as_person("ada", 1));
    laid_out_as(&mut doc, vec![main.clone()], |doc| {
        shared_resource::housekeeping_message("ada", doc)
    });
    // The session reads the layout: its history begins.
    let mut log = history(&mut doc);

    // Her step here, closed as the session closes the steps of its own write.
    let before = doc.get_heads();
    let (strip_here, here) = strip_of(&mut ids, "Here");
    laid_out_as(&mut doc, vec![main.clone(), strip_here.clone()], step);
    let after = doc.get_heads();
    log.record_committed_span(&doc, before, after, None, None, Some(user("ada")), None);

    // Her other device opens a strip of its own, and its change reaches this one.
    let mut other = doc.fork().with_actor(as_person("ada", 2));
    let (strip_elsewhere, _) = strip_of(&mut tilo_desktop_model::IdMinter::new(9), "There");
    laid_out_as(&mut other, vec![main, strip_here, strip_elsewhere], step);
    let there = other.get_heads();
    tilo_desktop_model::merge::merge_into(&mut doc, &other).expect("her change merges");

    let (next, _) = next_step(&log, &doc, "ada", false).expect("Ada has a step to take back");
    assert_eq!(
        next.after, there,
        "her newest step is the one from her other device"
    );
    log.undo_as(&mut doc, Some(&user("ada")), None, None)
        .expect("she takes it back");
    doc.commit();
    assert_eq!(
        strips_in(&doc),
        vec![
            ("Main".to_owned(), BTreeSet::new()),
            ("Here".to_owned(), BTreeSet::from([here])),
        ],
        "the strip her other device opened goes, the one she opened here stays"
    );
}

/// A window this device opened before it read the workspace's layout stays on its layout when the
/// layout is laid out, and when another member's change arrives before this device wrote it.
#[test]
fn a_window_opened_before_the_layout_is_read_stays() {
    let (here, there) = (7, 9);
    let mut theirs = tilo_desktop_model::IdMinter::new(there);
    let (chat, sent) = strip_of(&mut theirs, "Chat");
    let mut doc = automerge::AutoCommit::new();
    lay_out(&mut doc, vec![chat.clone()]);

    let mut ours = tilo_desktop_model::IdMinter::new(here);
    let (notes, opened) = strip_of(&mut ours, "Notes");
    let mut layout = Workspace::new(workspace_id(), "Layout");
    layout.strips = vec![notes];
    let desktops = Layouts::default();
    let fold = |layout: &mut Workspace, doc: &automerge::AutoCommit| {
        let record = shared_resource::read(doc, None).expect("the layout");
        desktops.fold_into(workspace_id(), doc, &record.tree, layout, here, "");
    };
    fold(&mut layout, &doc);
    assert_eq!(
        windows_of(&layout),
        BTreeSet::from([sent, opened]),
        "the layout's window, and the one opened here before it was read"
    );

    let (files, later) = strip_of(&mut theirs, "Files");
    lay_out(&mut doc, vec![chat, files]);
    fold(&mut layout, &doc);
    assert_eq!(
        windows_of(&layout),
        BTreeSet::from([sent, later, opened]),
        "another member's later change takes nothing of this layout's away"
    );
}

/// A window the workspace's layout no longer holds, closed on another device of the person's, is
/// off this shell when it reads the record again: one window in the layout, and closing it
/// anywhere closes it everywhere.
#[test]
fn a_window_the_layout_no_longer_holds_leaves_this_shell_too() {
    let (here, there) = (7, 9);
    let mut theirs = tilo_desktop_model::IdMinter::new(there);
    let (chat, sent) = strip_of(&mut theirs, "Chat");
    let mut doc = automerge::AutoCommit::new();
    lay_out(&mut doc, vec![chat]);

    let desktops = Layouts::default();
    let mut layout = Workspace::new(workspace_id(), "Layout");
    let fold = |layout: &mut Workspace, doc: &automerge::AutoCommit| {
        let record = shared_resource::read(doc, None).expect("the layout");
        desktops.fold_into(workspace_id(), doc, &record.tree, layout, here, "");
    };
    fold(&mut layout, &doc);
    assert!(
        windows_of(&layout).contains(&sent),
        "the layout's window is on this shell"
    );

    // The other device closes it: the layout it writes no longer holds the window.
    lay_out(&mut doc, vec![]);
    fold(&mut layout, &doc);
    assert!(
        !windows_of(&layout).contains(&sent),
        "the window the layout no longer holds left this shell: {:?}",
        windows_of(&layout)
    );
}

/// A write of the layout under way holds the session open.
#[test]
fn a_layout_write_under_way_holds_the_session_open() {
    let desktops = Layouts::default();
    let key = (workspace_id(), Route::layout());
    desktops.held(&key, |held| {
        held.read = true;
        held.writing = Some(Going::View(Box::new(Publishing {
            writing: crate::landing::Writing::write(
                std::sync::Arc::new(|| {}) as tilo_service::Wake,
                async { std::future::pending::<crate::landing::Written>().await },
            ),
            candidate: automerge::AutoCommit::new(),
            replaced: None,
            revision: None,
        })));
    });
    assert!(
        !desktops.settle_publishing(),
        "a write that has not answered leaves the session unsettled"
    );
    assert!(
        desktops.held(&key, |held| held.writing.is_some()),
        "the write is still under way"
    );
}

/// A record a look skipped while its write was under way, or whose write finished since, is
/// read again: what reached it meanwhile moved the workspaces' standing before the skip, so only
/// the record's own read state says it is behind.
#[test]
fn a_record_skipped_for_its_write_is_read_once_the_write_is_done() {
    let workspace = workspace_id();
    let tree = Layout {
        workspaces: vec![Workspace::new(workspace, "Layout")],
        active: workspace,
        ..Layout::default()
    };
    let (wake, heard) = woken();
    let desktops = Layouts {
        wake,
        ..Layouts::default()
    };
    let key = (workspace, Route::layout());
    let at = |revision: u64| revision;
    // A look that reads the records lays the tree out too: what it left is what the next look
    // compares the tree with.
    let read_at = |revision| {
        desktops.held(&key, |held| {
            held.read = true;
            held.read_at = Some(at(revision));
        });
        *desktops.shown.borrow_mut() = tree
            .workspaces
            .iter()
            .map(|kept| (kept.id(), (kept.strips.clone(), kept.layout.clone())))
            .collect();
    };
    assert!(
        !desktops.settled(at(7), &tree),
        "the first look reads the records"
    );
    read_at(7);
    assert!(desktops.settled(at(7), &tree), "nothing moved since");
    // Another device's write moves the record, and this look starts a write of its own, which
    // it skips reading the record for.
    assert!(!desktops.settled(at(8), &tree), "the record moved");
    let (answer, answered) = tokio::sync::oneshot::channel::<()>();
    let wake = desktops.wake.handle();
    desktops.held(&key, |held| {
        held.writing = Some(Going::View(Box::new(Publishing {
            writing: crate::landing::Writing::write(wake, async {
                let _ = answered.await;
                Err(crate::WriteRefusal::Refused("refused".to_owned()))
            }),
            candidate: automerge::AutoCommit::new(),
            replaced: None,
            revision: None,
        })));
    });
    assert!(!desktops.settle_publishing(), "the write is under way");
    let _ = answer.send(());
    heard
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("the write wakes the loop once it is done");
    assert!(
        !desktops.settled(at(8), &tree),
        "the look after the write reads the record again"
    );
    read_at(8);
    assert!(
        desktops.settled(at(8), &tree),
        "and the one after that has nothing to read"
    );
}

/// A key whose signatures wait for the test to let them go: a write that signs through it is
/// under way until then, whatever the machine's speed.
#[derive(Default)]
struct Hold {
    held: std::sync::atomic::AtomicBool,
    waiting: std::sync::Mutex<Vec<std::task::Waker>>,
    /// How many writes it let through the workspace's service has taken.
    landed: std::sync::atomic::AtomicUsize,
}

impl Hold {
    fn held(&self) -> bool {
        self.held.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn hold(&self) {
        self.held.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    fn open(&self) {
        self.held.store(false, std::sync::atomic::Ordering::SeqCst);
        let waiting = std::mem::take(&mut *self.waiting.lock().expect("the hold"));
        for waker in waiting {
            waker.wake();
        }
    }
}

/// A device's workspace service whose every write waits on `hold` before the service takes it.
struct HeldWrites {
    hold: Arc<Hold>,
    inner: Arc<dyn crate::documents_api::DeviceWrites>,
}

impl crate::documents_api::DeviceWrites for HeldWrites {
    fn write(
        &self,
        workspace: &str,
        changes: &[u8],
        writing: crate::documents_api::DocumentWriting<'_>,
    ) -> crate::documents_api::DocumentWrite {
        let hold = Arc::clone(&self.hold);
        let inner = Arc::clone(&self.inner);
        let (workspace, app, kind, record, changes) = (
            workspace.to_owned(),
            writing.app.to_owned(),
            writing.kind.map(str::to_owned),
            writing.record.to_owned(),
            changes.to_vec(),
        );
        let landed = Arc::clone(&self.hold);
        Box::pin(async move {
            std::future::poll_fn(move |context| {
                if hold.held() {
                    hold.waiting
                        .lock()
                        .expect("the hold")
                        .push(context.waker().clone());
                    if hold.held() {
                        return std::task::Poll::Pending;
                    }
                }
                std::task::Poll::Ready(())
            })
            .await;
            let took = inner
                .write(
                    &workspace,
                    &changes,
                    crate::documents_api::DocumentWriting {
                        app: &app,
                        kind: kind.as_deref(),
                        record: &record,
                    },
                )
                .await;
            landed
                .landed
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            took
        })
    }
}

/// Look at the layouts as the session's loop does: a look asks for what it reads, and the look
/// after the reads answered lays it in. Whether either changed anything.
fn look(layouts: &Layouts, tree: &mut Layout) -> bool {
    let asked = layouts.follow("", tree);
    layouts.read_through(std::time::Duration::from_secs(30));
    layouts.follow("", tree) | asked
}

/// The wake that says a record's write is done, as a channel.
fn woken() -> (tilo_service::LoopWake, std::sync::mpsc::Receiver<()>) {
    struct Rings(std::sync::Mutex<std::sync::mpsc::Sender<()>>);
    impl std::task::Wake for Rings {
        fn wake(self: std::sync::Arc<Self>) {
            let _ = self.0.lock().map(|rings| rings.send(()));
        }
    }
    let (rings, heard) = std::sync::mpsc::channel();
    let wake = tilo_service::LoopWake::default();
    wake.bind(std::task::Waker::from(std::sync::Arc::new(Rings(
        std::sync::Mutex::new(rings),
    ))));
    (wake, heard)
}

/// The shell's link disappears after the layout has settled. Leave the
/// fixture's writer available so a premature write would actually land.
/// Replacing the link must deliver both the earlier edit and the gesture.
#[test]
fn an_offline_layout_and_its_authored_view_wait_for_the_shell_link() {
    let service = crate::daemon_fixture::TestDaemon::start();
    let cert = service.certificate();
    let salt = tilo_desktop_model::ids::device_salt_of_key(&cert.device_public_key);
    let person = hex::encode(cert.user_public_key);
    let workspace = WorkspaceId::new();
    service.found(workspace, "Layout");
    let mut tree = one_window_of_notes(workspace, salt);
    let records = tilo_session_client::device_records::DeviceRecords::held();
    let (wake, _heard) = woken();
    let mut layouts = Layouts::new(Arc::default(), wake, person.clone(), Some(&records));
    let hold = Arc::new(Hold::default());
    let writes: Arc<dyn crate::documents_api::DeviceWrites> = Arc::new(HeldWrites {
        hold: Arc::clone(&hold),
        inner: service.writes(),
    });
    let link = service.shell_client();
    layouts.link = Some(link.clone());
    service.attach_as(&layouts, &service.reads(), &writes);
    let patience = std::time::Duration::from_secs(30);
    look(&layouts, &mut tree);
    layouts.finish_writes(&tree, patience);
    look(&layouts, &mut tree);
    let count = || hold.landed.load(std::sync::atomic::Ordering::SeqCst);
    let saved = count();
    assert!(saved > 0);
    let kept = layouts.kept_pending.borrow().clone();
    let pending = records.record(PENDING);
    let prior = pending.read().unwrap();
    link.end();
    tilo_test_env::wait_until("the shell link ended", || layouts.disconnected());

    tree.workspaces[0].strips[0].name = "Moved".into();
    let before = tree.clone();
    let group = &mut tree.workspaces[0].strips[0].window_groups[0];
    group.maximized = true;
    let action = tilo_session_core::layout::LayoutAction::Maximize {
        strip: group.id,
        maximized: true,
    };
    tree.external_revision += 1;
    layouts.performed(
        &before,
        &tree,
        &tilo_actions::Actor::Member(user(&person)),
        &action,
        &[],
    );
    assert!(layouts.settled(layouts.standing(), &tree));
    layouts.capture(&tree);
    layouts.wait_writes(patience);
    assert_eq!(
        count(),
        saved,
        "no request reached the writer while disconnected"
    );
    assert_eq!(pending.read().unwrap(), prior);
    assert_eq!(*layouts.kept_pending.borrow(), kept);
    assert_eq!(layouts.take_refusal(), None);
    let layout = (workspace, Route::layout());
    let view = (workspace, Route::view(&person));
    let gesture = layouts.held(&layout, |held| {
        held.pending_steps.last()?.acted.as_ref()?.context.gesture
    });
    assert!(gesture.is_some());
    assert_eq!(
        layouts.held(&view, |held| {
            held.pending_view.last()?.acted.as_ref()?.context.gesture
        }),
        gesture
    );

    layouts.link = Some(service.shell_client());
    assert!(!layouts.settled(layouts.standing(), &tree));
    layouts.finish_writes(&tree, patience);
    assert_eq!(layouts.take_refusal(), None);
    assert_eq!(strips_in(&layouts.layout(workspace).unwrap())[0].0, "Moved");
    let written = layouts.view_of(workspace, &person).unwrap();
    assert!(
        PersonView::read(&written)
            .maximized
            .contains(&tree.workspaces[0].strips[0].window_groups[0].id)
    );
    let resumed = count();
    assert!(resumed > saved);
    layouts.finish_writes(&tree, patience);
    assert_eq!(count(), resumed, "a settled look sends no second edit");
}

/// A layout save runs off the loop: folding the record into the layout, committing this device's
/// change and the workspace's answer are the task's; the look only hands the save over.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one save from the look that hands it over to the record the task wrote"
)]
fn a_layout_save_is_made_and_written_off_the_loop() {
    use tilo_desktop_model::{Strip, StripId, WindowGroup, WindowWidth};

    let hold = Arc::new(Hold::default());
    let service = crate::daemon_fixture::TestDaemon::start();
    let cert = service.certificate();
    let salt = tilo_desktop_model::ids::device_salt_of_key(&cert.device_public_key);
    let person = hex::encode(cert.user_public_key);
    let workspace = WorkspaceId::new();
    service.found(workspace, "Layout");

    // The layout: one workspace with one window of this device's.
    let mut ids = tilo_desktop_model::IdMinter::new(salt);
    let (strip, group, tab) = (ids.mint(), ids.mint(), ids.mint());
    let mut workspace_view = Workspace::new(workspace, "Layout");
    let mut strip_view = Strip::new(StripId(strip), "Main");
    strip_view.window_groups.push(WindowGroup {
        id: group,
        tabs: vec![tilo_desktop_model::Tab {
            id: tab,
            title: "Notes".to_owned(),
            tile: tilo_desktop_model::TileContent::Stub {
                kind: tilo_desktop_model::AppKind::Other("Notes".to_owned()),
                label: "Notes".to_owned(),
            },
            app_title: None,
            view: String::new(),
            pinned: false,
        }],
        active_tab: tab,
        width: WindowWidth::Wide,
        maximized: false,
        focus_history: Vec::new(),
    });
    workspace_view.strips = vec![strip_view];
    let tree = Layout {
        workspaces: vec![workspace_view],
        active: workspace,
        salt,
        ..Layout::default()
    };

    let (wake, heard) = woken();
    let desktops = Layouts::new(
        Arc::new(crate::continuations::Continuations::default()),
        wake,
        person.clone(),
        None,
    );
    let writes = Arc::new(HeldWrites {
        hold: Arc::clone(&hold),
        inner: service.writes(),
    }) as Arc<dyn crate::documents_api::DeviceWrites>;
    let reads: Arc<collab_types::document_read::SharedPort> = service.reads();
    service.attach_as(&desktops, &reads, &writes);
    // The workspace's keys, as the key service hands them to this device.
    let layout = (workspace, Route::layout());
    // A save is made on what the workspace has of the layout: the session's first look asks for
    // it, off the loop, and the look after its answer saves.
    let _ = desktops.reached(&layout);
    desktops.read_through(std::time::Duration::from_secs(30));
    // The write's signature waits for the test: it is under way, so nothing of it can have been
    // taken in here.
    hold.hold();
    desktops.capture(&tree);
    assert!(
        desktops.held(&layout, |held| matches!(
            held.writing,
            Some(Going::Layout(_))
        )),
        "the look hands the save to the task that makes it"
    );
    assert!(
        desktops.held(&layout, |held| held.written.is_none()),
        "the loop decides nothing of what the save came to"
    );
    assert!(
        desktops.held(&layout, |held| held.kept.is_none() && held.undo.is_none()),
        "the loop folds no record and begins no history"
    );
    assert!(
        desktops.reached(&layout).doc.is_none(),
        "the loop writes nothing into the workspace"
    );
    assert!(
        !desktops.settle_publishing(),
        "the save is the task's, and has not answered yet"
    );

    // The task answers, and the change it wrote is one step of the person's in the layout's
    // history, on any of their devices.
    // The loop is woken for each answer that lands, a read's among them: the write's is one.
    hold.open();
    while !desktops.settle_publishing() {
        heard
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("the write wakes the loop once it is done");
    }
    assert!(
        desktops.held(&layout, |held| held.written.is_some()),
        "the look takes what the write came to"
    );
    let record = desktops
        .layout(workspace)
        .expect("the record this device holds");
    assert_eq!(
        shared_resource::read(&record, None).map(|layout| windows_of(
            layout
                .tree
                .workspaces
                .first()
                .expect("the record's workspace")
        )),
        Some(std::collections::BTreeSet::from([tab])),
        "the record holds the window this layout shows"
    );
    assert!(
        desktops.last_step(workspace, &person).is_some(),
        "the change the task wrote is one step of the person's"
    );

    // A change can reach the record while this device's next write is under way: the look that handed the write noted how the workspaces stood, and its follow skipped the
    // record. The write's answer need not move the revision again (one that finds nothing to
    // write does not), and the look after it still reads the record.
    let mut tree = tree;
    look(&desktops, &mut tree);
    tree.external_revision += 1;
    let strip = tree.workspaces.iter_mut().flat_map(|held| &mut held.strips);
    strip
        .take(1)
        .for_each(|strip| strip.name = "Moved".to_owned());
    let version = desktops.standing();
    let _ = desktops.settled(version, &tree);
    hold.hold();
    desktops.capture(&tree);
    desktops.follow("", &mut tree.clone());
    hold.open();
    while !desktops.settle_publishing() {
        heard
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("the write wakes the loop once it is done");
    }
    assert!(
        !desktops.settled(version, &tree),
        "the look after a write reads the record its follow skipped"
    );
}

/// The name of each strip of a workspace, and its groups with the windows in them.
type Strips = Vec<(String, Vec<(u64, Vec<u64>)>)>;

/// The strips of `workspace`, each with its groups and their windows: what a session shows.
fn strips_of(workspace: &Workspace) -> Strips {
    workspace
        .strips
        .iter()
        .map(|strip| {
            (
                strip.name.clone(),
                strip
                    .window_groups
                    .iter()
                    .map(|group| (group.id, group.tabs.iter().map(|tab| tab.id).collect()))
                    .collect(),
            )
        })
        .collect()
}

/// A layout step this device keeps while the workspace cannot hold it yet is where the windows
/// stood, not what shows in them: a window that maps after the step was kept stays the live window
/// it is when the session shows the step, and is never again a window still to be opened.
#[test]
fn a_step_kept_for_the_workspace_leaves_a_window_that_came_since_as_it_shows() {
    use tilo_desktop_model::{Strip, StripId, Tab, TileContent, WindowGroup, WindowWidth};

    let records = tilo_session_client::device_records::DeviceRecords::held();
    let service = crate::daemon_fixture::TestDaemon::start();
    let cert = service.certificate();
    let salt = tilo_desktop_model::ids::device_salt_of_key(&cert.device_public_key);
    let person = hex::encode(cert.user_public_key);
    let workspace = WorkspaceId::new();
    service.found(workspace, "Layout");

    // The person opens Settings: its place waits for the app's window.
    let mut ids = tilo_desktop_model::IdMinter::new(salt);
    let (strip, group, tab) = (ids.mint(), ids.mint(), ids.mint());
    let mut home = Workspace::new(workspace, "Home");
    home.strips = vec![Strip {
        id: StripId(strip),
        name: "Writing".to_owned(),
        window_groups: vec![WindowGroup {
            id: group,
            active_tab: tab,
            tabs: vec![Tab {
                id: tab,
                title: "Settings".to_owned(),
                tile: TileContent::LocalApp {
                    app_id: "so.tilo.settings".to_owned(),
                    label: "Settings".to_owned(),
                    note: String::new(),
                },
                app_title: None,
                view: String::new(),
                pinned: false,
            }],
            width: WindowWidth::Normal,
            maximized: false,
            focus_history: Vec::new(),
        }],
    }];
    let mut shown = Layout {
        workspaces: vec![home],
        active: workspace,
        salt,
        ..Layout::default()
    };
    let (wake, _heard) = woken();
    let desktops = Layouts::new(
        Arc::new(crate::continuations::Continuations::default()),
        wake,
        person.clone(),
        Some(&records),
    );
    service.attach(&desktops);
    look(&desktops, &mut shown);
    // The workspace cannot take the layout yet: the step that opened Settings is kept.
    desktops.held(&(workspace, Route::layout()), |held| {
        held.pending_steps.push(
            LayoutStep {
                workspace: shown.workspaces[0].clone(),
                step: shared_resource::step_context(&person),
            },
            None,
        );
    });

    // Settings' window maps into its place.
    let live = TileContent::Foreign {
        app_id: "so.tilo.settings".to_owned(),
        surface_id: 7,
    };
    shown.workspaces[0].strips[0].window_groups[0].tabs[0].tile = live.clone();
    shown.external_revision += 1;
    look(&desktops, &mut shown);
    let tile = shown.workspaces[0]
        .tabs()
        .find(|shown| shown.id == tab)
        .map(|shown| shown.tile.clone());
    assert_eq!(
        tile,
        Some(live),
        "the window that came is still the one shown: {:?}",
        shown.workspaces[0].strips
    );
}

/// A view whose write does not answer before the session ends is kept for the session after, the
/// person's own windows with it: a desktop that ends cannot wait for its last write.
#[test]
fn a_view_the_session_cannot_write_before_it_ends_is_kept() {
    use tilo_desktop_model::{Strip, StripId, Tab, TileContent, WindowGroup, WindowWidth};

    let records = tilo_session_client::device_records::DeviceRecords::held();
    let hold = Arc::new(Hold::default());
    let service = crate::daemon_fixture::TestDaemon::start();
    let cert = service.certificate();
    let salt = tilo_desktop_model::ids::device_salt_of_key(&cert.device_public_key);
    let person = hex::encode(cert.user_public_key);
    let workspace = WorkspaceId::new();
    service.found(workspace, "Layout");

    // One strip of one window of the person's own: what the workspace's layout never holds.
    let mut ids = tilo_desktop_model::IdMinter::new(salt);
    let (strip, group, tab) = (ids.mint(), ids.mint(), ids.mint());
    let window = Tab {
        id: tab,
        title: "Settings".to_owned(),
        tile: TileContent::LocalApp {
            app_id: "so.tilo.settings".to_owned(),
            label: "Settings".to_owned(),
            note: String::new(),
        },
        app_title: None,
        view: String::new(),
        pinned: false,
    };
    let mut workspace_layout = Workspace::new(workspace, "Home");
    workspace_layout.strips = vec![Strip {
        id: StripId(strip),
        name: "Main".to_owned(),
        window_groups: vec![WindowGroup {
            id: group,
            tabs: vec![window],
            active_tab: tab,
            width: WindowWidth::Normal,
            maximized: false,
            focus_history: Vec::new(),
        }],
    }];
    let mut layout = Layout {
        workspaces: vec![workspace_layout],
        active: workspace,
        salt,
        ..Layout::default()
    };
    layout.active_strip.insert(workspace, StripId(strip));

    let (wake, _heard) = woken();
    let desktops = Layouts::new(
        Arc::new(crate::continuations::Continuations::default()),
        wake,
        person.clone(),
        Some(&records),
    );
    service.attach_as(
        &desktops,
        &service.reads(),
        &(Arc::new(HeldWrites {
            hold: Arc::clone(&hold),
            inner: service.writes(),
        }) as Arc<dyn crate::documents_api::DeviceWrites>),
    );
    let mut shown = layout.clone();
    look(&desktops, &mut shown);
    let view_key = (workspace, Route::view(&person));
    let own = || {
        desktops.held(&view_key, |held| {
            held.pending_view
                .last()
                .map(|step| step.changed.own.keys().copied().collect::<Vec<_>>())
        })
    };
    assert_eq!(own(), None, "nothing of the view waits yet");

    // The write of the view waits behind a hold the test never opens: it does not answer while
    // the session ends, and the view it held is kept for the session after.
    hold.hold();
    desktops.capture(&shown);
    desktops.finish_writes(&shown, std::time::Duration::from_millis(1));
    assert_eq!(
        own(),
        Some(vec![tab]),
        "the view, the person's own window with it, waits for the session after"
    );
    hold.open();
}

/// A desktop with an outstanding write keeps its arrangement for the next
/// session without keeping private windows, page titles or opening targets.
#[test]
fn a_pending_layout_forgets_private_windows_and_page_details() {
    let records = tilo_session_client::device_records::DeviceRecords::held();
    let session = || {
        let (wake, _heard) = woken();
        Layouts::new(
            Arc::new(crate::continuations::Continuations::default()),
            wake,
            "ada".into(),
            Some(&records),
        )
    };
    let workspace = WorkspaceId::new();
    let mut layout = one_window_of_notes(workspace, 7);
    let group = &mut layout.workspaces[0].strips[0].window_groups[0];
    let note = group.active_tab;
    let ordinary = tilo_desktop_model::ids::compose_id(7, 101);
    let private = tilo_desktop_model::ids::compose_id(7, 102);
    for id in [ordinary, private] {
        let mut page = group.tabs[0].clone();
        page.id = id;
        page.title = "Receipt for Ada".into();
        page.tile = TileContent::LocalApp {
            app_id: "so.tilo.browser".into(),
            label: "Receipt for Ada".into(),
            note: "https://example.org/receipt".into(),
        };
        group.tabs.push(page);
    }
    group.active_tab = private;
    layout.exclude_from_reopen(private);
    let first = session();
    first.remember(
        &(workspace, Route::layout()),
        &layout.workspaces[0],
        Some(Acted {
            context: shared_resource::step_context("ada"),
            shows: vec![
                (ordinary, "ordinary target".into()),
                (private, "private target".into()),
            ],
            was: None,
        }),
        "ada",
    );
    let saved = records
        .record(PENDING)
        .read()
        .unwrap()
        .expect("the pending step")
        .to_string();
    for secret in [
        "Receipt for Ada",
        "example.org",
        "ordinary target",
        "private target",
    ] {
        assert!(!saved.contains(secret), "{secret} was saved");
    }
    assert_eq!(layout.tab(private).unwrap().title, "Receipt for Ada");
    drop(first);
    let mut resumed = Workspace::new(workspace, "Home");
    assert!(session().owed(workspace, &mut resumed));
    assert_eq!(
        resumed.tabs().map(|tab| tab.id).collect::<Vec<_>>(),
        [note, ordinary]
    );
    assert_eq!(resumed.tabs().last().unwrap().title, "Browser");
    assert_ne!(resumed.strips[0].window_groups[0].active_tab, private);
}

/// A layout whose write does not answer before the session ends is kept for the session after,
/// which shows it and writes it: a desktop that ends cannot wait for its last write.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the session that cannot write the layout, and the one after it that does"
)]
fn a_layout_the_session_cannot_write_before_it_ends_is_kept() {
    use tilo_desktop_model::{Strip, StripId, Tab, TileContent, WindowGroup, WindowWidth};

    let records = tilo_session_client::device_records::DeviceRecords::held();
    let hold = Arc::new(Hold::default());
    let service = crate::daemon_fixture::TestDaemon::start();
    let cert = service.certificate();
    let salt = tilo_desktop_model::ids::device_salt_of_key(&cert.device_public_key);
    let person = hex::encode(cert.user_public_key);
    let workspace = WorkspaceId::new();
    service.found(workspace, "Layout");

    // One strip of one window: the person names the strip.
    let mut ids = tilo_desktop_model::IdMinter::new(salt);
    let (strip, group, tab) = (ids.mint(), ids.mint(), ids.mint());
    let window = Tab {
        id: tab,
        title: "Notes".to_owned(),
        tile: TileContent::LocalApp {
            app_id: "so.tilo.notes".to_owned(),
            label: "Notes".to_owned(),
            note: String::new(),
        },
        app_title: None,
        view: String::new(),
        pinned: false,
    };
    let mut workspace_layout = Workspace::new(workspace, "Home");
    workspace_layout.strips = vec![Strip {
        id: StripId(strip),
        name: "Main".to_owned(),
        window_groups: vec![WindowGroup {
            id: group,
            tabs: vec![window],
            active_tab: tab,
            width: WindowWidth::Normal,
            maximized: false,
            focus_history: Vec::new(),
        }],
    }];
    let mut layout = Layout {
        workspaces: vec![workspace_layout],
        active: workspace,
        salt,
        ..Layout::default()
    };
    layout.active_strip.insert(workspace, StripId(strip));

    let (wake, heard) = woken();
    let desktops = Layouts::new(
        Arc::new(crate::continuations::Continuations::default()),
        wake,
        person.clone(),
        Some(&records),
    );
    service.attach_as(
        &desktops,
        &service.reads(),
        &(Arc::new(HeldWrites {
            hold: Arc::clone(&hold),
            inner: service.writes(),
        }) as Arc<dyn crate::documents_api::DeviceWrites>),
    );
    let mut shown = layout.clone();
    look(&desktops, &mut shown);
    let layout_key = (workspace, Route::layout());
    assert!(
        desktops.held(&layout_key, |held| held.pending_steps.is_empty()),
        "nothing of the layout waits yet"
    );

    // The write of the renamed strip waits behind a hold the test never opens: it does not answer
    // while the session ends, and the step it held is kept for the session after.
    hold.hold();
    shown.workspaces[0].strips[0].name = "Moved".to_owned();
    desktops.capture(&shown);
    desktops.wait_writes(std::time::Duration::from_millis(1));
    assert_eq!(
        desktops.held(&layout_key, |held| {
            held.pending_steps
                .last()
                .map(|step| strips_of(&step.changed.workspace))
        }),
        Some(strips_of(&shown.workspaces[0])),
        "the layout, the renamed strip with it, waits for the session after"
    );
    drop(desktops);
    // The write the session gave up on finishes now the hold is open: the next session starts from
    // the copy it left, not from a write still under way. The loop is woken for the reads before
    // too, so a wake alone does not say the write is in: each wake asks whether the service has
    // taken it.
    let landed = hold.landed.load(std::sync::atomic::Ordering::SeqCst);
    hold.open();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while hold.landed.load(std::sync::atomic::Ordering::SeqCst) == landed {
        heard
            .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
            .expect("the write wakes the loop once it is done");
    }

    // The session after reads what the one before could not write, shows it, and writes it.
    let (wake, _heard) = woken();
    let next = Layouts::new(
        Arc::new(crate::continuations::Continuations::default()),
        wake,
        person,
        Some(&records),
    );
    service.attach(&next);
    assert!(
        !next.held(&layout_key, |held| held.pending_steps.is_empty()),
        "the layout is back"
    );
    let mut reopened = Layout {
        workspaces: vec![Workspace::new(workspace, "Home")],
        active: workspace,
        salt,
        ..Layout::default()
    };
    look(&next, &mut reopened);
    assert_eq!(
        strips_of(&reopened.workspaces[0]),
        strips_of(&shown.workspaces[0]),
        "the session after shows the renamed strip"
    );
    next.capture(&reopened);
    next.finish_writes(&reopened, std::time::Duration::from_secs(30));
    assert!(
        next.held(&layout_key, |held| held.pending_steps.is_empty()),
        "and writes it"
    );
    let written = next
        .held(&layout_key, |held| held.kept.clone())
        .expect("the layout this device wrote");
    let kept = shared_resource::read(&written, None).expect("the layout reads");
    let shown_then = kept
        .tree
        .workspaces
        .first()
        .expect("the layout's workspace");
    assert_eq!(
        strips_of(shown_then),
        strips_of(&shown.workspaces[0]),
        "the workspace's layout holds the renamed strip"
    );
}

/// A login reads a workspace's saved layout before the device's daemon can open it (its keys or
/// its checkpoint are on their way): the layout is not read yet, so the restore waits for it and
/// no look writes the empty shell over it; once the daemon reads it the next look lays its
/// windows out.
#[test]
fn a_layout_whose_keys_arrive_late_is_waited_for_and_never_written_over() {
    use tilo_desktop_model::{Strip, StripId, Tab, TileContent, WindowGroup, WindowWidth};

    let records = tilo_session_client::device_records::DeviceRecords::held();
    let service = crate::daemon_fixture::TestDaemon::start();
    let cert = service.certificate();
    let salt = tilo_desktop_model::ids::device_salt_of_key(&cert.device_public_key);
    let person = hex::encode(cert.user_public_key);
    let workspace = WorkspaceId::new();
    service.found(workspace, "Layout");

    // The session before saves one window in the workspace.
    let mut ids = tilo_desktop_model::IdMinter::new(salt);
    let (strip, group, tab) = (ids.mint(), ids.mint(), ids.mint());
    let mut laid = Workspace::new(workspace, "Layout");
    laid.strips = vec![Strip {
        id: StripId(strip),
        name: "Main".to_owned(),
        window_groups: vec![WindowGroup {
            id: group,
            tabs: vec![Tab {
                id: tab,
                title: "Notes".to_owned(),
                tile: TileContent::Stub {
                    kind: tilo_desktop_model::AppKind::Other("Notes".to_owned()),
                    label: "Notes".to_owned(),
                },
                app_title: None,
                view: String::new(),
                pinned: false,
            }],
            active_tab: tab,
            width: WindowWidth::Wide,
            maximized: false,
            focus_history: Vec::new(),
        }],
    }];
    let saved = Layout {
        workspaces: vec![laid],
        active: workspace,
        salt,
        ..Layout::default()
    };
    let notes = Arc::new(crate::continuations::Continuations::default());
    let (wake, _heard) = woken();
    let before = Layouts::new(Arc::clone(&notes), wake, person.clone(), Some(&records));
    service.attach(&before);
    let mut shown = saved;
    look(&before, &mut shown);
    before.capture(&shown);
    before.finish_writes(&shown, std::time::Duration::from_secs(30));
    assert!(
        before.layout(workspace).is_some(),
        "the session before saved its layout"
    );
    drop(before);

    // The login after: the daemon holds the workspace, and cannot open its records yet.
    let (wake, _heard) = woken();
    let after = Layouts::new(notes, wake, person, Some(&records));
    let opening = Arc::new(Opening {
        open: std::sync::atomic::AtomicBool::new(false),
        inner: service.reads(),
    });
    service.attach_as(
        &after,
        &(Arc::clone(&opening) as Arc<collab_types::document_read::SharedPort>),
        &service.writes(),
    );
    let layout_key = (workspace, Route::layout());
    let mut login = Layout {
        workspaces: vec![Workspace::new(workspace, "Layout")],
        active: workspace,
        salt,
        ..Layout::default()
    };
    look(&after, &mut login);
    assert!(
        windows_of(&login.workspaces[0]).is_empty(),
        "nothing of the layout is readable yet"
    );
    assert!(
        !after.all_read(&login),
        "a layout the daemon cannot open yet is not read: the restore waits for it"
    );
    after.capture(&login);
    assert!(
        after.held(&layout_key, |held| held.writing.is_none()
            && held.written.is_none()),
        "the empty shell of the login is not written over the saved layout"
    );

    // The daemon opens the record, and the next look lays the saved window out.
    opening
        .open
        .store(true, std::sync::atomic::Ordering::SeqCst);
    look(&after, &mut login);
    assert_eq!(
        windows_of(&login.workspaces[0]),
        std::collections::BTreeSet::from([tab]),
        "the saved window is back in its workspace"
    );
    assert!(after.all_read(&login), "and the layout is read");
}

/// The daemon's reads of the documents it holds, each answered as on its way until `open`: what
/// it says of a record whose keys or checkpoint have not arrived.
struct Opening {
    open: std::sync::atomic::AtomicBool,
    inner: Arc<collab_types::document_read::SharedPort>,
}

impl tilo_peer_state::workspace_documents::DocumentPort for Opening {
    fn read(
        &self,
        workspace: &str,
        app: &str,
        resource: &str,
        since: Option<&[[u8; 32]]>,
    ) -> Result<crate::documents_api::DocumentRead, String> {
        if self.open.load(std::sync::atomic::Ordering::SeqCst) {
            self.inner.read(workspace, app, resource, since)
        } else {
            Ok(crate::documents_api::DocumentRead::Pending)
        }
    }

    fn readable(&self, workspace: &str, app: &str, resource: &str) -> bool {
        self.open.load(std::sync::atomic::Ordering::SeqCst)
            && self.inner.readable(workspace, app, resource)
    }

    fn listing(
        &self,
        workspace: &str,
    ) -> Result<Vec<tilo_actions::remote::ListedResource>, String> {
        self.inner.listing(workspace)
    }

    fn holds(&self, workspace: &str, app: &str, resource: &str) -> bool {
        self.inner.holds(workspace, app, resource)
    }

    fn workspaces(&self) -> Vec<String> {
        self.inner.workspaces()
    }
}

/// A device's workspace service that takes a record's first write and answers every write after it
/// that the writes wait for changes it does not hold yet, counting the writes it was handed.
struct WaitingWrites {
    inner: Arc<dyn crate::documents_api::DeviceWrites>,
    waited: Arc<std::sync::atomic::AtomicUsize>,
    written: std::sync::atomic::AtomicUsize,
}

impl crate::documents_api::DeviceWrites for WaitingWrites {
    fn write(
        &self,
        workspace: &str,
        changes: &[u8],
        writing: crate::documents_api::DocumentWriting<'_>,
    ) -> crate::documents_api::DocumentWrite {
        if self
            .written
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            == 0
        {
            return self.inner.write(workspace, changes, writing);
        }
        self.waited
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Box::pin(std::future::ready(Err(crate::WriteRefusal::Waiting(
            tilo_peer_state::MissingPrerequisite::CausalDependencies,
        ))))
    }
}

/// A change of the person's view the workspace says waits for changes it does not hold yet is no
/// refusal: the person hears nothing of it, the change stays this device's, and it is not written
/// again until the record moves.
#[test]
fn a_view_write_that_waits_is_no_refusal_and_waits_for_the_record_to_move() {
    let records = tilo_session_client::device_records::DeviceRecords::held();
    let service = crate::daemon_fixture::TestDaemon::start();
    let cert = service.certificate();
    let salt = tilo_desktop_model::ids::device_salt_of_key(&cert.device_public_key);
    let person = hex::encode(cert.user_public_key);
    let workspace = WorkspaceId::new();
    service.found(workspace, "Layout");

    let mut shown = one_window_of_notes(workspace, salt);

    let (wake, _heard) = woken();
    let desktops = Layouts::new(
        Arc::new(crate::continuations::Continuations::default()),
        wake,
        person,
        Some(&records),
    );
    let waited = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let writes: Arc<dyn crate::documents_api::DeviceWrites> = Arc::new(WaitingWrites {
        inner: service.writes(),
        waited: Arc::clone(&waited),
        written: std::sync::atomic::AtomicUsize::new(0),
    });
    service.attach_as(&desktops, &service.reads(), &writes);
    let patience = std::time::Duration::from_secs(10);
    // The session's looks read the view off the loop before anything of it is written.
    look(&desktops, &mut shown);
    // The view's first write founds its record, which the workspace takes.
    desktops.finish_view(&shown, patience);
    assert_eq!(
        waited.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "the founding write is taken"
    );

    // The person makes the window as large as its display: a change of the view the record holds,
    // which the workspace says waits.
    shown.workspaces[0].strips[0].window_groups[0].maximized = true;
    desktops.finish_view(&shown, patience);
    assert_eq!(
        waited.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the change is written on the record its founding made"
    );
    assert_eq!(
        desktops.take_refusal(),
        None,
        "a write that waits is not said to have been refused"
    );

    // The record did not move: a look writes nothing, and the person still hears nothing.
    desktops.finish_view(&shown, patience);
    assert_eq!(
        waited.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the change is not written again while the record stands"
    );
    assert_eq!(
        desktops.take_refusal(),
        None,
        "nor said to have been refused"
    );
}

/// One strip of one Notes window in `workspace`, the strip in front, as a device of `salt` shows it.
fn one_window_of_notes(workspace: WorkspaceId, salt: u16) -> Layout {
    use tilo_desktop_model::{Strip, StripId, Tab, TileContent, WindowGroup, WindowWidth};

    let mut ids = tilo_desktop_model::IdMinter::new(salt);
    let (strip, group, tab) = (ids.mint(), ids.mint(), ids.mint());
    let mut workspace_layout = Workspace::new(workspace, "Home");
    workspace_layout.strips = vec![Strip {
        id: StripId(strip),
        name: "Main".to_owned(),
        window_groups: vec![WindowGroup {
            id: group,
            tabs: vec![Tab {
                id: tab,
                title: "Notes".to_owned(),
                tile: TileContent::LocalApp {
                    app_id: "so.tilo.notes".to_owned(),
                    label: "Notes".to_owned(),
                    note: String::new(),
                },
                app_title: None,
                view: String::new(),
                pinned: false,
            }],
            active_tab: tab,
            width: WindowWidth::Normal,
            maximized: false,
            focus_history: Vec::new(),
        }],
    }];
    let mut layout = Layout {
        workspaces: vec![workspace_layout],
        active: workspace,
        salt,
        ..Layout::default()
    };
    layout.active_strip.insert(workspace, StripId(strip));

    layout
}

/// A workspace whose layout this device's service cannot read, one it does not hold, fails again
/// until the workspaces move: the looks in between have nothing to read and are settled, rather
/// than folding every layout again on each pass of the loop.
#[test]
fn a_layout_that_cannot_be_read_settles_the_looks_until_the_workspaces_move() {
    let records = tilo_session_client::device_records::DeviceRecords::held();
    let service = crate::daemon_fixture::TestDaemon::start();
    let cert = service.certificate();
    let elsewhere = WorkspaceId::new();
    let mut tree = Layout {
        workspaces: vec![Workspace::new(elsewhere, "Elsewhere")],
        active: elsewhere,
        salt: tilo_desktop_model::ids::device_salt_of_key(&cert.device_public_key),
        ..Layout::default()
    };
    let (wake, _heard) = woken();
    let layouts = Layouts::new(
        Arc::new(crate::continuations::Continuations::default()),
        wake,
        hex::encode(cert.user_public_key),
        Some(&records),
    );
    service.attach(&layouts);
    look(&layouts, &mut tree);
    let key = (elsewhere, Route::layout());
    assert!(
        layouts.held(&key, |held| held.failed.is_some() && !held.read),
        "the service holds no layout of a workspace it does not hold"
    );
    let version = layouts.standing();
    // The first of these takes in the answers the look read.
    let _ = layouts.settled(version, &tree);
    assert!(
        layouts.settled(version, &tree),
        "a layout that failed to read fails again until something moves: nothing to read"
    );
    assert!(
        !layouts.settled(version.saturating_add(1), &tree),
        "once the workspaces move it is read again"
    );
}

/// A write that landed elsewhere (another workspace's layout) reads no layout again: only a write
/// that reached the layout does, as the daemon's notice of it asks for it.
#[test]
fn a_layout_is_read_again_for_a_write_of_it_not_for_a_write_elsewhere() {
    use tilo_desktop_model::{Strip, StripId};

    let service = crate::daemon_fixture::TestDaemon::start();
    let cert = service.certificate();
    let person = hex::encode(cert.user_public_key);
    let salt = tilo_desktop_model::ids::device_salt_of_key(&cert.device_public_key);
    let workspace = WorkspaceId::new();
    service.found(workspace, "Studio");
    let elsewhere = WorkspaceId::new();
    service.found(elsewhere, "Elsewhere");
    let laid = |id: WorkspaceId, name: &str| {
        let mut shown = Workspace::new(id, name);
        shown.strips = vec![Strip::new(
            StripId(tilo_desktop_model::IdMinter::new(salt).mint()),
            "Main",
        )];
        Layout {
            workspaces: vec![shown],
            active: id,
            salt,
            ..Layout::default()
        }
    };
    let session = |tree: Layout| {
        let (wake, heard) = woken();
        let layouts = Layouts::new(
            Arc::new(crate::continuations::Continuations::default()),
            wake,
            person.clone(),
            None,
        );
        service.attach(&layouts);
        let mut shown = tree;
        look(&layouts, &mut shown);
        // The first of these takes in the answers the look read.
        let _ = layouts.settled(layouts.standing(), &shown);
        assert!(
            layouts.settled(layouts.standing(), &shown),
            "a look that read everything has nothing more to read"
        );
        (layouts, shown, heard)
    };
    let (following, shown, heard) = session(laid(workspace, "Studio"));
    // Another session of the person's renames a strip of another workspace, then one of this
    // workspace's: only the second reaches the layout read here.
    let rename = |tree: Layout| {
        let (other, mut moved, _) = session(tree);
        moved.external_revision += 1;
        moved.workspaces[0].strips[0].name = "Moved".to_owned();
        other.capture(&moved);
        other.finish_writes(&moved, std::time::Duration::from_secs(30));
    };
    rename(laid(elsewhere, "Elsewhere"));
    assert!(
        following.settled(following.standing(), &shown),
        "a write that landed elsewhere reads no layout again"
    );
    rename(laid(workspace, "Studio"));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while following.settled(following.standing(), &shown) {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        assert!(
            heard.recv_timeout(left).is_ok(),
            "the write of the layout is read again, and its new answer wakes the loop"
        );
    }
}

/// The device's daemon, whose every read waits while it is `busy`: a daemon under load.
struct Busy {
    busy: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    inner: Arc<collab_types::document_read::SharedPort>,
}

impl Busy {
    fn set(busy: &(std::sync::Mutex<bool>, std::sync::Condvar), now: bool) {
        *busy.0.lock().expect("the daemon's load") = now;
        busy.1.notify_all();
    }

    fn wait(&self) {
        let (load, eased) = &*self.busy;
        let mut busy = load.lock().expect("the daemon's load");
        while *busy {
            busy = eased.wait(busy).expect("the daemon's load");
        }
        drop(busy);
    }
}

impl tilo_peer_state::workspace_documents::DocumentPort for Busy {
    fn read(
        &self,
        workspace: &str,
        app: &str,
        resource: &str,
        since: Option<&[[u8; 32]]>,
    ) -> Result<crate::documents_api::DocumentRead, String> {
        self.wait();
        self.inner.read(workspace, app, resource, since)
    }

    fn readable(&self, workspace: &str, app: &str, resource: &str) -> bool {
        self.wait();
        self.inner.readable(workspace, app, resource)
    }

    fn listing(
        &self,
        workspace: &str,
    ) -> Result<Vec<tilo_actions::remote::ListedResource>, String> {
        self.wait();
        self.inner.listing(workspace)
    }

    fn holds(&self, workspace: &str, app: &str, resource: &str) -> bool {
        self.wait();
        self.inner.holds(workspace, app, resource)
    }

    fn workspaces(&self) -> Vec<String> {
        self.wait();
        self.inner.workspaces()
    }
}

/// A daemon that answers slowly holds up no look: the loop takes what its reads last answered,
/// and a layout another device wrote since is not known here yet, so the empty shell this one
/// shows is not written over it.
#[test]
fn a_look_never_waits_on_a_busy_daemon_and_writes_nothing_over_what_it_has_not_read() {
    let service = crate::daemon_fixture::TestDaemon::start();
    let cert = service.certificate();
    let salt = tilo_desktop_model::ids::device_salt_of_key(&cert.device_public_key);
    let person = hex::encode(cert.user_public_key);
    let workspace = WorkspaceId::new();
    service.found(workspace, "Layout");
    let layout = (workspace, Route::layout());

    let busy = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let (wake, _heard) = woken();
    let here = Layouts::new(
        Arc::new(crate::continuations::Continuations::default()),
        wake,
        person.clone(),
        None,
    );
    service.attach_as(
        &here,
        &(Arc::new(Busy {
            busy: Arc::clone(&busy),
            inner: service.reads(),
        }) as Arc<collab_types::document_read::SharedPort>),
        &service.writes(),
    );
    // The first read answers while the daemon is idle: the workspace holds no layout yet.
    let mut shown = Layout {
        workspaces: vec![Workspace::new(workspace, "Layout")],
        active: workspace,
        salt,
        ..Layout::default()
    };
    look(&here, &mut shown);
    assert_eq!(
        here.holds_layout(workspace),
        Some(false),
        "the daemon said it holds no layout"
    );

    // The daemon is busy from here on; were a look to wait for it, the test opens it after a
    // while, and the wait shows as the time the look took.
    Busy::set(&busy, true);
    let (ease, eased) = std::sync::mpsc::channel::<()>();
    let easing = {
        let busy = Arc::clone(&busy);
        std::thread::spawn(move || {
            let _ = eased.recv_timeout(std::time::Duration::from_secs(10));
            Busy::set(&busy, false);
        })
    };

    // Another device of the person's writes the workspace's layout meanwhile.
    let (wake, _heard) = woken();
    let there = Layouts::new(
        Arc::new(crate::continuations::Continuations::default()),
        wake,
        person,
        None,
    );
    service.attach(&there);
    let mut theirs = one_window_of_notes(workspace, salt);
    look(&there, &mut theirs);
    there.capture(&theirs);
    there.finish_writes(&theirs, std::time::Duration::from_secs(30));
    assert!(
        there.layout(workspace).is_some(),
        "the other device wrote its layout"
    );

    // The write is told here: what was read before it is no longer known to be what the
    // workspace holds.
    let told = std::time::Instant::now();
    while here.holds_layout(workspace).is_some() {
        assert!(
            told.elapsed() < std::time::Duration::from_secs(5),
            "the daemon tells of the write"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    // This device's shell changes while the daemon is busy: the look and the write it would make
    // take no time, and write nothing over the layout the daemon has not answered yet.
    let mut mine = one_window_of_notes(workspace, salt);
    let looked = std::time::Instant::now();
    here.follow("", &mut mine);
    here.capture(&mine);
    let took = looked.elapsed();
    assert!(
        took < std::time::Duration::from_secs(2),
        "a look waited {took:?} for a busy daemon"
    );
    assert!(
        here.held(&layout, |held| held.writing.is_none()
            && held.written.is_none()),
        "nothing is written over a layout this device has not read"
    );

    // The daemon answers again, and the layout the other device wrote is what is read here.
    drop(ease);
    easing.join().expect("the daemon eases");
    let eased = std::time::Instant::now();
    while here.holds_layout(workspace) != Some(true) {
        assert!(
            eased.elapsed() < std::time::Duration::from_secs(30),
            "the layout the other device wrote is read here"
        );
        here.read_through(std::time::Duration::from_secs(1));
    }
}

/// A shell starts on one empty strip in the person's workspace, before the workspace's layout
/// reached it. When the layout arrives, its own strip is the row: the empty one stays behind
/// rather than standing beside it, and the strip in front is one the workspace holds.
#[test]
fn the_empty_strip_a_shell_started_on_is_no_second_row_once_the_layout_arrives() {
    use tilo_desktop_model::{Strip, StripId};

    let service = crate::daemon_fixture::TestDaemon::start();
    let cert = service.certificate();
    let person = hex::encode(cert.user_public_key);
    let salt = tilo_desktop_model::ids::device_salt_of_key(&cert.device_public_key);
    let workspace = WorkspaceId::new();
    service.found(workspace, "Studio");
    let session = || {
        let (wake, _heard) = woken();
        let layouts = Layouts::new(
            Arc::new(crate::continuations::Continuations::default()),
            wake,
            person.clone(),
            None,
        );
        service.attach(&layouts);
        layouts
    };
    // Another session lays the workspace out: one strip with a window in it.
    let writer = session();
    let mut laid = one_window_of_notes(workspace, salt);
    look(&writer, &mut laid);
    laid.external_revision += 1;
    writer.capture(&laid);
    writer.finish_writes(&laid, std::time::Duration::from_secs(30));
    let held = laid.workspaces[0].strips[0].id;

    // A fresh shell shows the workspace with the one empty strip it starts on.
    let mut ids = tilo_desktop_model::IdMinter::new(salt);
    let started = StripId(std::iter::repeat_with(|| ids.mint()).nth(8).expect("an id"));
    let mut shown = Workspace::new(workspace, "");
    shown.strips = vec![Strip::new(started, "")];
    let mut tree = Layout {
        workspaces: vec![shown],
        active: workspace,
        salt,
        ..Layout::default()
    };
    tree.active_strip.insert(workspace, started);
    assert!(look(&session(), &mut tree), "the layout is laid in");
    let strips: Vec<StripId> = tree.workspaces[0]
        .strips
        .iter()
        .map(|strip| strip.id)
        .collect();
    assert_eq!(strips, vec![held], "one row, the workspace's own");
    assert_ne!(
        tree.active_strip.get(&workspace),
        Some(&started),
        "the strip in front is none the workspace dropped"
    );
}

/// A window closed here, on this device, is the layout's to write: the look after the close is not
/// settled, so the close reaches the workspace rather than waiting for another device's change.
#[test]
fn a_close_strip_here_is_the_layout_s_to_write() {
    let desktops = Layouts::default();
    let mut ids = tilo_desktop_model::IdMinter::new(7);
    let (main, tab) = strip_of(&mut ids, "Main");
    let mut workspace = Workspace::new(workspace_id(), "Layout");
    workspace.strips = vec![main];
    let mut tree = Layout {
        workspaces: vec![workspace],
        ..Layout::default()
    };
    let shown: HashMap<_, _> = tree
        .workspaces
        .iter()
        .map(|kept| (kept.id(), (kept.strips.clone(), kept.layout.clone())))
        .collect();
    *desktops.shown.borrow_mut() = shown;
    let key = (tree.workspaces[0].id(), Route::layout());
    desktops.held(&key, |held| {
        held.read = true;
        held.read_at = Some(0);
    });
    desktops.seen.set(Some(tree.external_revision));
    assert!(
        desktops.settled(0, &tree),
        "the tree as the look left it is settled"
    );
    assert!(tree.close_tab(tab).is_some(), "the window closes here");
    assert!(
        !desktops.settled(0, &tree),
        "a close made here is not settled: the look after it writes the layout"
    );
}
