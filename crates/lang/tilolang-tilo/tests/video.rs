//! The Video app (`apps/tl/video/app.tl`) end to end: a file the person opens becomes its clip and
//! plays in the shared session, whose page the window shows.

#[cfg(test)]
mod cases {
    use std::rc::Rc;
    use std::sync::{Arc, OnceLock};

    use tilo_render_protocol::patch::local::{End, pair};
    use tilo_render_protocol::patch::{self, Level, ToUi, Transport as _};
    use tilolang_runtime::ids::MemberId;
    use tilolang_runtime::{Actor, InvokeOutcome, Meta, ResourceRef, RunOutcome, Runtime, Value};
    use tilolang_tilo::background::Waker;
    use tilolang_tilo::host::{Host, RootView};
    use tilolang_tilo::instance::{Config, Instance, Mode, Platform};

    use crate::common::{Dispatch, Files, ResourceStore};
    use crate::fixtures::{action_id, field_id};

    const APP: &str = "so.tilo.video";
    const SOURCE: &str = include_str!("../../../../apps/tl/video/app.tl");
    /// The session Video and Music play through, so its `use` resolves and opening a video plays.
    const PLAYBACK: &str = include_str!("../../../../apps/tl/playback/app.tl");

    use crate::common::ada;

    /// The ids the session and the video app compile to, once for the process: the app is built
    /// against the session it names, as an install builds it.
    fn ids() -> &'static (String, String) {
        static IDS: OnceLock<(String, String)> = OnceLock::new();
        IDS.get_or_init(|| {
            let session = tilolang::compile_package_with(
                PLAYBACK,
                &tilolang::IdsLock::new(),
                &[],
                &mut tilolang::SeededEntropy(3),
            )
            .expect("the session compiles");
            let mut imports = tilolang_tilo::platform::named_platform_packages(SOURCE)
                .expect("the platform packages read");
            imports.push(session.meta.clone());
            let app = tilolang::compile_package_with(
                SOURCE,
                &tilolang::IdsLock::new(),
                &imports,
                &mut tilolang::SeededEntropy(21),
            )
            .unwrap_or_else(|diagnostics| panic!("{diagnostics:#?}"));
            (session.ids.to_text(), app.ids.to_text())
        })
    }

    /// Ada's Video on this device, over a store of its own: the session and the app loaded, the
    /// library open, and the calls the app makes to the session answered as the session's own.
    struct Shelf {
        host: Host,
        dispatch: Dispatch,
        lib: ResourceRef,
    }

    impl Shelf {
        fn new() -> Self {
            let host = Host::open(ResourceStore::in_memory(), ada(), Some("laptop"), || None)
                .expect("the device opens");
            let (session, app) = ids();
            host.load_builtin(PLAYBACK, session)
                .expect("the session loads");
            host.load_builtin(SOURCE, app).expect("the video app loads");
            let dispatch = Dispatch::new();
            host.runtime().set_foreign_invoker(dispatch.clone());
            let lib = host.root_of(APP).expect("the library");
            Self {
                host,
                dispatch,
                lib,
            }
        }

        fn meta(&self) -> Meta {
            self.host.package(APP).expect("the app").meta
        }

        /// Runs `action`, playing through the session where it asks to: the player's own actions
        /// are the session's, so each call it waits on is answered as the session would.
        fn call(&self, action: &str, args: Vec<Value>) -> InvokeOutcome {
            let id = action_id(&self.meta(), action);
            let mut outcome = self
                .host
                .runtime()
                .invoke_action(&ada(), (id.as_str(), args))
                .unwrap_or_else(|why| panic!("{action}: {why}"));
            while let InvokeOutcome::Waits { run, .. } = outcome {
                outcome = match self.dispatch.allow(self.host.runtime(), &run) {
                    RunOutcome::Done(value) => InvokeOutcome::Done(value),
                    RunOutcome::WaitsJob { run, job } => InvokeOutcome::WaitsJob { run, job },
                    RunOutcome::Waits { run, call } => InvokeOutcome::Waits { run, call },
                };
            }
            outcome
        }

        /// The references `field` of `at` lists, as the app's package declares it.
        fn listed(&self, at: &ResourceRef, ty: &str, field: &str) -> Vec<ResourceRef> {
            match self
                .host
                .runtime()
                .read(at, &field_id(&self.meta(), ty, field))
            {
                Ok(Value::List(items)) => items
                    .into_iter()
                    .filter_map(|item| match item {
                        Value::Ref(reference) => Some((*reference.target).clone()),
                        _ => None,
                    })
                    .collect(),
                other => panic!("{ty}.{field} lists references: {other:?}"),
            }
        }

        /// What `field` of `at` reads, as the app's package declares it.
        fn read(&self, at: &ResourceRef, ty: &str, field: &str) -> Value {
            self.host
                .runtime()
                .read(at, &field_id(&self.meta(), ty, field))
                .unwrap_or_else(|why| panic!("{ty}.{field}: {why}"))
        }

        /// What the session plays, as the playback package declares it.
        fn session_field(&self, at: &ResourceRef, field: &str) -> Value {
            let meta = &self
                .host
                .package("so.tilo.playback")
                .expect("the session")
                .meta;
            self.host
                .runtime()
                .read(at, &field_id(meta, "Playback", field))
                .unwrap_or_else(|why| panic!("Playback.{field}: {why}"))
        }

        /// The id of the session's `case` of the enum `name`.
        fn variant(&self, name: &str, case: &str) -> String {
            let meta = &self
                .host
                .package("so.tilo.playback")
                .expect("the session")
                .meta;
            meta.enums
                .iter()
                .find(|declared| declared.name == name)
                .and_then(|declared| {
                    declared
                        .variants
                        .iter()
                        .find(|variant| variant.name == case)
                })
                .unwrap_or_else(|| panic!("{name}.{case}"))
                .id
                .clone()
        }

        /// The session this app plays through.
        fn playing(&self) -> ResourceRef {
            match self.read(&self.lib, "Library", "playing") {
                Value::Opt(Some(playing)) => match *playing {
                    Value::Ref(reference) => (*reference.target).clone(),
                    other => panic!("the library's playing is no resource: {other:?}"),
                },
                other => panic!("the library plays through a session: {other:?}"),
            }
        }

        /// The file a person chose: its bytes kept where the device keeps content.
        fn chosen(name: &str) -> Value {
            let files = Files::default();
            Value::file(files.keeping(name, "video/mp4", b"a video's bytes"))
        }
    }

    #[test]
    fn a_video_the_person_opens_plays_in_the_session_and_its_page_shows_that() {
        let shelf = Shelf::new();
        let opened = shelf.call(
            "open_video",
            vec![
                Value::resource(&shelf.lib),
                Shelf::chosen("Sunset Timelapse.mp4"),
            ],
        );
        assert!(
            matches!(opened, InvokeOutcome::Done(_)),
            "opening a video runs: {opened:?}"
        );

        // The file became the clip the library keeps, named the file's name.
        let clips = shelf.listed(&shelf.lib, "Library", "clips");
        let [clip] = clips.as_slice() else {
            panic!("the library keeps one clip: {clips:?}");
        };
        assert_eq!(
            shelf.read(clip, "Clip", "title"),
            Value::text("Sunset Timelapse.mp4"),
            "the clip is the file the person opened"
        );

        // Opening it plays it in the session every app and the shell share.
        let session = shelf.playing();
        assert_eq!(
            shelf.session_field(&session, "track"),
            Value::text(clip.id_string()),
            "the session plays the clip the person opened"
        );
        match shelf.session_field(&session, "state") {
            Value::Enum(case) => assert_eq!(
                case.variant,
                shelf.variant("PlaybackState", "playing"),
                "opening a video plays it"
            ),
            other => panic!("the session's state is a case: {other:?}"),
        }

        // Its page is the player the person watches, playing it.
        let page = shelf
            .host
            .runtime()
            .open_view(&ada(), &shelf.view("video"), vec![Value::resource(clip)])
            .expect("the clip's page renders");
        let tree = page.tree();
        let player = of_kind(tree, "ui.VideoPlayer")
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("the clip's page is the player: {tree:?}"));
        assert_eq!(
            player.props.get("title"),
            Some(&Value::text("Sunset Timelapse.mp4")),
            "the player names the clip it shows"
        );
        assert_eq!(
            player.props.get("playing"),
            Some(&Value::Bool(true)),
            "the player plays the video it opened"
        );
    }

    impl Shelf {
        /// The id of the app's view `name`.
        fn view(&self, name: &str) -> String {
            self.meta()
                .views
                .iter()
                .find(|view| view.name == name)
                .unwrap_or_else(|| panic!("the app has no view {name}"))
                .id
                .clone()
        }
    }

    use crate::common::Alone;

    /// Ada's window of Video, over a store of its own, and the far end the window is sent to.
    fn window() -> (Instance, End) {
        let (app_end, far) = pair();
        let mut instance = Instance::new(
            Config {
                app: APP.to_owned(),
                me: "ada".into(),
                mode: Mode::Live,
                device: Some("laptop".to_owned()),
                store: ResourceStore::in_memory(),
                root: RootView::default(),
                sink: Some(Box::new(tilolang_tilo::runtime::MemorySink::new())),
                link_home: None,
            },
            Rc::new(
                crate::common::StaticPlatform::with_loader(|host| {
                    let (session, app) = ids();
                    host.load_builtin(PLAYBACK, session)
                        .expect("the session loads");
                    host.load_builtin(SOURCE, app).expect("the video app loads");
                    0
                })
                .with_now("2026-12-01T12:00:00Z"),
            ),
            Rc::new(Alone),
            Box::new(app_end),
        );
        instance.sync();
        (instance, far)
    }

    /// What the window was sent since the last call.
    fn sent(far: &mut End) -> Vec<ToUi> {
        let mut messages = Vec::new();
        while let Ok(Some(batch)) = far.recv() {
            messages
                .extend(patch::decode_batch::<ToUi>(&batch).expect("the window is sent batches"));
        }
        messages
    }

    #[test]
    fn the_window_shows_the_page_of_the_video_the_person_opened() {
        let (mut instance, mut far) = window();
        let host = instance.host().expect("the window opened");
        let dispatch = Dispatch::new();
        host.runtime().set_foreign_invoker(dispatch.clone());
        let meta = host.package(APP).expect("the app").meta;
        let lib = host.root_of(APP).expect("the library");
        let files = Files::default();
        let file =
            Value::file(files.keeping("Sunset Timelapse.mp4", "video/mp4", b"a video's bytes"));
        let mut outcome = host
            .runtime()
            .invoke_action(
                &ada(),
                (
                    action_id(&meta, "open_video").as_str(),
                    vec![Value::resource(&lib), file],
                ),
            )
            .unwrap_or_else(|why| panic!("open_video: {why}"));
        while let InvokeOutcome::Waits { run, .. } = outcome {
            outcome = match dispatch.allow(host.runtime(), &run) {
                RunOutcome::Done(value) => InvokeOutcome::Done(value),
                RunOutcome::WaitsJob { run, job } => InvokeOutcome::WaitsJob { run, job },
                RunOutcome::Waits { run, call } => InvokeOutcome::Waits { run, call },
            };
        }
        let InvokeOutcome::Done(Value::Ref(clip)) = outcome else {
            panic!("opening a video makes its clip: {outcome:?}")
        };
        let clip = Rc::unwrap_or_clone(clip.target);
        // What the host does once the press ran: show what it made, then tell the window it ran.
        let anchor = tilolang_tilo::naming::resource_id(APP, &clip.id_string());
        instance.opens_what_it_made(0, anchor);
        instance.show_ran();
        instance.sync();

        let messages = sent(&mut far);
        let (target, tree) = messages
            .iter()
            .find_map(|message| match message {
                ToUi::Open {
                    level: Level::Detail,
                    target,
                    tree,
                    ..
                } => Some((target.clone(), tree.clone())),
                _ => None,
            })
            .expect("the window opens the clip's page");
        assert_eq!(
            target.id,
            clip.id_string(),
            "the page is the clip the action made"
        );
        let player = of_patch_kind(&tree, "ui.VideoPlayer")
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("the page is the player: {tree:?}"));
        assert_eq!(
            player.props.get("title"),
            Some(&patch::Value::Text("Sunset Timelapse.mp4".to_owned())),
            "the player names the clip it shows"
        );
        assert_eq!(
            player.props.get("playing"),
            Some(&patch::Value::Bool(true)),
            "the player plays the video it opened"
        );
    }

    /// Every node of `node`'s subtree whose kind is `kind`, depth first.
    fn of_kind<'a>(
        node: &'a tilolang_runtime::UiNode,
        kind: &str,
    ) -> Vec<&'a tilolang_runtime::UiNode> {
        let mut found: Vec<&tilolang_runtime::UiNode> = Vec::new();
        if node.kind == kind {
            found.push(node);
        }
        for child in &node.children {
            found.extend(of_kind(child, kind));
        }
        found
    }

    /// Every node of the window's sent tree whose kind is `kind`, depth first.
    fn of_patch_kind<'a>(node: &'a patch::Node, kind: &str) -> Vec<&'a patch::Node> {
        let mut found: Vec<&patch::Node> = Vec::new();
        if node.kind == kind {
            found.push(node);
        }
        for child in &node.children {
            found.extend(of_patch_kind(child, kind));
        }
        found
    }

    /// Press the actual chooser, leaving the result and page routing to the instance.
    fn choose(
        instance: &mut Instance,
        far: &mut End,
        files: &Files,
        level: Level,
        error: bool,
    ) -> Vec<String> {
        let view = instance.view(level).expect("the page is open");
        let key = {
            let view = view.borrow();
            let buttons: Vec<_> = of_kind(view.tree(), "ui.Button")
                .into_iter()
                .filter(|n| n.props.get("label") == Some(&Value::text("Open video")))
                .collect();
            assert_eq!(buttons.len(), 1);
            buttons[0].key.clone()
        };
        let before = files.asked().len();
        crate::window_reads::tell(
            instance,
            far,
            patch::ToApp::Fire {
                level,
                key,
                event: "press".into(),
                value: None,
                gesture: None,
            },
        );
        instance.update();
        instance.sync();
        assert_eq!(files.asked().len(), before.checked_add(1).unwrap());
        let messages = sent(far);
        let errors = messages
            .iter()
            .filter(|m| {
                matches!(
                    m,
                    ToUi::Notice {
                        kind: patch::NoticeKind::Error,
                        ..
                    }
                )
            })
            .count();
        assert_eq!(errors, usize::from(error));
        messages
            .into_iter()
            .filter_map(|m| match m {
                ToUi::Open {
                    level: Level::Detail,
                    target,
                    ..
                } => Some(target.id),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn chooser_opens_clip_detail() {
        let (mut instance, mut far) = window();
        let host = instance.host().unwrap();
        let files = Files::default();
        host.runtime().set_blobs(files.clone());
        let dispatch = Dispatch::new();
        host.runtime().set_foreign_invoker(dispatch.clone());
        let shelf = Shelf {
            lib: host.root_of(APP).unwrap(),
            host,
            dispatch,
        };
        sent(&mut far);
        let title = "Sunset Timelapse.mp4";
        let first = files.keeping(title, "video/mp4", b"first clip");
        let second = files.keeping(title, "video/mp4", b"second clip");
        let mut first_id = None;
        for (level, file, count, already_open) in [
            (Level::Root, &first, 1, false),
            (Level::Detail, &second, 2, false),
            (Level::Detail, &first, 2, false),
            (Level::Detail, &first, 2, true),
        ] {
            files.pick(vec![file.clone()]);
            let opened = choose(&mut instance, &mut far, &files, level, false);
            let clips = shelf.listed(&shelf.lib, "Library", "clips");
            assert_eq!(clips.len(), count);
            let clip = clips
                .iter()
                .find(|c| shelf.read(c, "Clip", "source") == Value::text(file.url()))
                .unwrap();
            let playback = shelf.playing();
            assert_eq!(
                shelf.session_field(&playback, "track"),
                Value::text(clip.id_string())
            );
            assert!(
                matches!(shelf.session_field(&playback, "state"), Value::Enum(case)
                    if case.variant == shelf.variant("PlaybackState", "playing"))
            );
            assert!(
                matches!(shelf.session_field(&playback, "queue"), Value::List(items) if items.len() == count)
            );
            let original = first_id.get_or_insert_with(|| clip.id_string());
            assert_eq!(clip.id_string() == *original, file.url() == first.url());
            if already_open {
                assert!(opened.is_empty(), "the same clip is already shown");
            } else {
                assert_eq!(opened, [clip.id_string()], "one detail for the chosen clip");
            }
            let tree = instance.detail_tree().expect("clip detail");
            let players = of_kind(&tree, "ui.VideoPlayer");
            assert_eq!(players.len(), 1);
            let props = &players[0].props;
            assert_eq!(props.get("playing"), Some(&Value::Bool(true)));
            assert_eq!(props.get("title"), Some(&Value::text(title)));
            assert_eq!(props.get("source"), Some(&Value::text(file.url())));
            files.pick(Vec::new());
            assert!(choose(&mut instance, &mut far, &files, Level::Detail, false).is_empty());
            assert_eq!(
                shelf.session_field(&playback, "track"),
                Value::text(clip.id_string())
            );
            let after_cancel = instance.detail_tree().expect("previous clip remains open");
            let remaining = of_kind(&after_cancel, "ui.VideoPlayer");
            assert_eq!(remaining.len(), 1);
            assert_eq!(
                remaining[0].props.get("source"),
                Some(&Value::text(file.url()))
            );
        }
    }

    #[test]
    fn clip_actions_follow_the_page_when_another_video_is_playing() {
        let (mut instance, mut far) = window();
        let host = instance.host().unwrap();
        let files = Files::default();
        host.runtime().set_blobs(files.clone());
        let dispatch = Dispatch::new();
        host.runtime().set_foreign_invoker(dispatch.clone());
        let shelf = Shelf {
            lib: host.root_of(APP).unwrap(),
            host,
            dispatch,
        };
        sent(&mut far);
        files.pick(vec![files.keeping("Ferry.mp4", "video/mp4", b"first")]);
        choose(&mut instance, &mut far, &files, Level::Root, false);
        let first = shelf.listed(&shelf.lib, "Library", "clips").pop().unwrap();
        let lib = Value::resource(&shelf.lib);
        let InvokeOutcome::Done(second) = shelf.call(
            "open_video",
            vec![
                lib.clone(),
                Value::file(files.keeping("Inlet.mp4", "video/mp4", b"second")),
            ],
        ) else {
            panic!("second video opens")
        };
        let InvokeOutcome::Done(mark) = shelf.call(
            "add_bookmark",
            vec![lib.clone(), second, Value::Float(42.), Value::text("Pier")],
        ) else {
            panic!("the second clip takes a bookmark")
        };
        shelf.call("jump_to_bookmark", vec![lib, mark]);
        instance.update();
        instance.sync();
        let player = shelf.playing();
        assert_eq!(shelf.session_field(&player, "at"), Value::Float(42.));
        let mut press = |name: &str| {
            let tree = instance.detail_tree().unwrap();
            let key = of_kind(&tree, "ui.Button")
                .into_iter()
                .find(|button| button.props.get("label") == Some(&Value::text(name)))
                .unwrap_or_else(|| panic!("missing clip action {name}"))
                .key
                .clone();
            crate::window_reads::tell(
                &mut instance,
                &mut far,
                patch::ToApp::Fire {
                    level: Level::Detail,
                    key,
                    event: "press".into(),
                    value: None,
                    gesture: None,
                },
            );
            instance.update();
            instance.sync();
        };
        press("Bookmark this moment");
        let marks = shelf.listed(&shelf.lib, "Library", "bookmarks");
        let saved = marks
            .iter()
            .find(|b| shelf.read(b, "Bookmark", "clip") == Value::resource(&first))
            .expect("the displayed clip has a bookmark");
        assert_eq!(shelf.read(saved, "Bookmark", "at"), Value::Float(0.));
        press("Watch later");
        assert_eq!(shelf.listed(&shelf.lib, "Library", "watch_later").len(), 1);
        press("Remove from Watch later");
        assert!(
            shelf
                .listed(&shelf.lib, "Library", "watch_later")
                .is_empty()
        );
        assert_eq!(shelf.session_field(&player, "at"), Value::Float(42.));
        press("Play from the beginning");
        assert_eq!(
            shelf.session_field(&player, "track"),
            Value::text(first.id_string())
        );
        assert!(
            matches!(shelf.session_field(&player,"queue"),Value::List(items) if items.len()==2)
        );
    }

    #[test]
    fn an_unanswered_or_invalid_video_choice_leaves_the_library_alone() {
        let (mut instance, mut far) = window();
        let host = instance.host().unwrap();
        let lib = host.root_of(APP).unwrap();
        let files = Files::default();
        host.runtime().set_blobs(files.clone());
        sent(&mut far);
        let clip = files.keeping("A.mp4", "video/mp4", b"one");
        let other = files.keeping("B.mp4", "video/mp4", b"two");
        let text = files.keeping("A.txt", "text/plain", b"text");
        for (picked, refusal, error) in [
            (vec![], None, false),
            (vec![clip.clone()], Some("chooser unavailable"), true),
            (vec![text], None, true),
            (vec![clip, other], None, true),
        ] {
            files.pick(picked);
            files.refusing_chooser(refusal);
            assert!(choose(&mut instance, &mut far, &files, Level::Root, error).is_empty());
            assert!(instance.detail_tree().is_none());
            let meta = host.package(APP).unwrap().meta;
            let read = |field| {
                host.runtime()
                    .read(&lib, &field_id(&meta, "Library", field))
                    .unwrap()
            };
            assert!(matches!(read("clips"), Value::List(items) if items.is_empty()));
            assert!(matches!(read("playing"), Value::Opt(None)));
        }
    }
}
