//! The `YouTube` app (`apps/tl/tube/app.tl`) end to end: the settings place that holds each
//! playback preference, a comments switch its video page obeys, and the speed the person chose
//! following them to the next video.

#[cfg(test)]
mod cases {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;
    use std::sync::Arc;

    use crate::common::*;
    use tilolang_grayjay::testing::Peer;
    use tilolang_runtime::host_work::{EngineHost, JobHandlers};
    use tilolang_runtime::{InvokeOutcome, ResourceRef, Runtime, Value, ViewInstance};

    const SOURCE: &str = include_str!("../../../../apps/tl/tube/app.tl");
    /// The session the app plays through, so its `use` resolves.
    const PLAYBACK: &str = include_str!("../../../../apps/tl/playback/app.tl");
    struct Watch {
        rt: Runtime,
        app: App,
        yt: ResourceRef,
        dispatch: Dispatch,
        clipboard: Clipboard,
    }

    impl Watch {
        fn new() -> Self {
            let rt = Runtime::new(tilolang_runtime::AmStore::new(), TestAuthority::new()).unwrap();
            rt.set_clock(|| "2026-11-23T09:00:00Z".to_owned());
            let playback = App::compile(PLAYBACK, &[]);
            playback.load(&rt);
            // The session is the platform's own: the app names what it opened lately on it.
            let session =
                tilolang_tilo::platform::session_package().expect("the session's package");
            rt.load_foreign(session.clone()).expect("the session loads");
            let app = App::compile(SOURCE, &[playback.meta().clone(), session]);
            app.load(&rt);
            let dispatch = Dispatch::new();
            rt.set_foreign_invoker(dispatch.clone());
            let clipboard = Clipboard::default();
            rt.set_clipboard(clipboard.clone());
            let yt = rt.create_root("YouTube").unwrap();
            Self {
                rt,
                app,
                yt,
                dispatch,
                clipboard,
            }
        }

        /// Runs `action` as the person does where the workspace asks them first: the window shows
        /// what it would do, they say yes, and the session delivers the call admitted. Answers
        /// what the action came to.
        fn call_and_approve(&self, action: &str, args: Vec<Value>) -> InvokeOutcome {
            use tilolang_runtime::delegate::Invoked;
            let mut outcome = self.call(action, args);
            let mut asked = false;
            loop {
                match outcome {
                    InvokeOutcome::Asked(_) => {
                        asked = true;
                        let (call, values) = self.dispatch.asked();
                        outcome = self
                            .rt
                            .invoke_admitted(&me(), (call.as_str(), values), None)
                            .unwrap_or_else(|why| panic!("{action}, the person said yes: {why}"));
                    }
                    InvokeOutcome::WaitsJob { job, .. } => panic!("the run waits on the job {job}"),
                    InvokeOutcome::Waits { run, .. } => {
                        asked = true;
                        let (call, values) = self.dispatch.asked();
                        let answer = match self
                            .rt
                            .invoke_admitted(&me(), (call.as_str(), values), None)
                            .unwrap_or_else(|why| panic!("{action}, the person said yes: {why}"))
                        {
                            InvokeOutcome::Done(value) => Invoked::Done(value),
                            other => Invoked::Failed(format!("{other:?}")),
                        };
                        outcome = self
                            .rt
                            .answer_call(&run, answer)
                            .unwrap_or_else(|why| panic!("{action}'s run takes the answer: {why}"))
                            .into();
                    }
                    InvokeOutcome::Done(_) => {
                        assert!(asked, "{action} did not ask the person first");
                        return outcome;
                    }
                    other @ InvokeOutcome::Denied => {
                        panic!("{action}, the person said yes, came to {other:?}")
                    }
                }
            }
        }

        fn call(&self, action: &str, args: Vec<Value>) -> tilolang_runtime::InvokeOutcome {
            let id = self.app.action(action);
            self.rt
                .invoke_action(&me(), (id.as_str(), args))
                .unwrap_or_else(|why| panic!("{action}: {why}"))
        }

        /// Presses `event` of the node `key` in `view`, answering what it asks the person and
        /// waiting on as they would.
        fn press(&self, view: &ViewInstance, key: &str, event: &str) -> InvokeOutcome {
            use tilolang_runtime::delegate::Invoked;
            let mut outcome = view
                .fire_with(key, event, None)
                .unwrap_or_else(|why| panic!("{event} of {key}: {why}"));
            loop {
                match outcome {
                    InvokeOutcome::Asked(_) => {
                        let (call, values) = self.dispatch.asked();
                        outcome = self
                            .rt
                            .invoke_admitted(&me(), (call.as_str(), values), None)
                            .unwrap_or_else(|why| panic!("{call}, the person said yes: {why}"));
                    }
                    InvokeOutcome::WaitsJob { job, .. } => panic!("the run waits on the job {job}"),
                    InvokeOutcome::Waits { run, .. } => {
                        let (call, values) = self.dispatch.asked();
                        let answer = match self
                            .rt
                            .invoke_admitted(&me(), (call.as_str(), values), None)
                            .unwrap_or_else(|why| panic!("{call}, the person said yes: {why}"))
                        {
                            InvokeOutcome::Done(value) => Invoked::Done(value),
                            other => Invoked::Failed(format!("{other:?}")),
                        };
                        outcome = self
                            .rt
                            .answer_call(&run, answer)
                            .unwrap_or_else(|why| panic!("{event}'s run takes the answer: {why}"))
                            .into();
                    }
                    InvokeOutcome::Done(_) => return outcome,
                    other @ InvokeOutcome::Denied => {
                        panic!("{event} of {key} came to {other:?}")
                    }
                }
            }
        }

        /// The payloads the app asked the service for through `capability`, in order.
        fn asked(&self, capability: &str) -> Vec<serde_json::Value> {
            self.rt
                .pending_effects()
                .into_iter()
                .filter(|entry| entry.capability == capability)
                .map(|entry| entry.payload)
                .collect()
        }

        /// The text `field` of `at` reads.
        fn text(&self, at: &ResourceRef, field: &str) -> String {
            self.rt
                .read(at, field)
                .unwrap_or_else(|why| panic!("{field}: {why}"))
                .as_text()
                .unwrap_or_default()
                .to_owned()
        }

        fn channel(&self, key: &str, name: &str) -> ResourceRef {
            seed_origin(
                &self.rt,
                "youtube.channel",
                &self.yt,
                &field_id(&self.app, "YouTube", "channels"),
                &type_id(&self.app, "Channel"),
                vec![
                    ("key", Value::text(key)),
                    ("name", Value::text(name)),
                    ("handle", Value::text(format!("@{key}"))),
                    ("subscribers", Value::Int(1000)),
                ],
            )
        }

        fn video(&self, key: &str, title: &str, channel_key: &str, name: &str) -> ResourceRef {
            seed_origin(
                &self.rt,
                "youtube.video",
                &self.yt,
                &field_id(&self.app, "YouTube", "videos"),
                &type_id(&self.app, "Video"),
                vec![
                    ("key", Value::text(key)),
                    ("title", Value::text(title)),
                    ("channel_key", Value::text(channel_key)),
                    ("channel_name", Value::text(name)),
                    ("duration", Value::Int(600)),
                    ("published", Value::text("2026-11-01T12:00:00Z")),
                    (
                        "stream",
                        Value::text(format!("https://video.example/{key}.mp4")),
                    ),
                ],
            )
        }

        /// A video whose maker's title and picture differ from the community's: what `DeArrow`
        /// offers, and what the settings decide between.
        fn branded_video(
            &self,
            key: &str,
            title: &str,
            channel_key: &str,
            name: &str,
        ) -> ResourceRef {
            seed_origin(
                &self.rt,
                "youtube.video",
                &self.yt,
                &field_id(&self.app, "YouTube", "videos"),
                &type_id(&self.app, "Video"),
                vec![
                    ("key", Value::text(key)),
                    ("title", Value::text(title)),
                    ("channel_key", Value::text(channel_key)),
                    ("channel_name", Value::text(name)),
                    ("duration", Value::Int(600)),
                    ("published", Value::text("2026-11-01T12:00:00Z")),
                    (
                        "stream",
                        Value::text(format!("https://video.example/{key}.mp4")),
                    ),
                    (
                        "thumbnail",
                        Value::text(format!("https://img.example/{key}-maker.jpg")),
                    ),
                    (
                        "dearrow_title",
                        Value::text(format!("The community's {key}")),
                    ),
                    (
                        "dearrow_thumbnail",
                        Value::text(format!("https://img.example/{key}-community.jpg")),
                    ),
                ],
            )
        }

        /// One `SponsorBlock` segment of `video`, from `start` to `end` seconds.
        fn segment(&self, key: &str, video: &str, category: &str, start: i64, end: i64) {
            seed_origin(
                &self.rt,
                "youtube.segment",
                &self.yt,
                &field_id(&self.app, "YouTube", "segments"),
                &type_id(&self.app, "Segment"),
                vec![
                    ("key", Value::text(key)),
                    ("video_key", Value::text(video)),
                    ("category", Value::text(category)),
                    ("start", Value::Int(start)),
                    ("end", Value::Int(end)),
                    ("votes", Value::Int(4)),
                ],
            );
        }

        /// Runs the app's scenario `name`, which answers the resource it names.
        fn scenario(&self, name: &str) -> ResourceRef {
            let action = self
                .app
                .meta()
                .scenarios
                .iter()
                .find(|scenario| scenario.name == name)
                .unwrap_or_else(|| panic!("no scenario {name}"))
                .action
                .clone();
            match self
                .rt
                .invoke_action(&me(), (action.as_str(), vec![]))
                .unwrap()
            {
                InvokeOutcome::Done(Value::Ref(at)) => std::rc::Rc::unwrap_or_clone(at.target),
                other => panic!("the scenario {name} answers: {other:?}"),
            }
        }

        fn comment(&self, key: &str, video_key: &str, text: &str) -> ResourceRef {
            seed_origin(
                &self.rt,
                "youtube.comment",
                &self.yt,
                &field_id(&self.app, "YouTube", "comments"),
                &type_id(&self.app, "Comment"),
                vec![
                    ("key", Value::text(key)),
                    ("video_key", Value::text(video_key)),
                    ("author", Value::text("Nils")),
                    ("text", Value::text(text)),
                    ("likes", Value::Int(3)),
                    ("published", Value::text("2026-11-02T08:00:00Z")),
                ],
            )
        }

        fn open(&self, view: &str, args: Vec<Value>) -> ViewInstance {
            let mut opened = self
                .rt
                .open_view(&me(), &self.app.view(view), args)
                .unwrap_or_else(|why| panic!("{view}: {why}"));
            opened.set_lazy_rows(false).unwrap();
            opened
        }

        /// Every text the window shows.
        fn texts(view: &ViewInstance) -> Vec<String> {
            of_kind(view.tree(), "ui.Text")
                .into_iter()
                .map(|node| text_prop(node, "value"))
                .collect()
        }

        /// The playback preferences the person has, as the app keeps them.
        fn preference(&self, field: &str) -> Value {
            let held = match self.rt.read(&self.yt, "playback").unwrap() {
                Value::List(items) => items,
                other => panic!("playback reads {other:?}"),
            };
            let mine = held
                .into_iter()
                .filter_map(|item| match item {
                    Value::Ref(r) => Some(std::rc::Rc::unwrap_or_clone(r.target)),
                    _ => None,
                })
                .find(|prefs| self.rt.read(prefs, "member").unwrap() == Value::Actor(me()))
                .expect("the person's own preferences");
            self.rt.read(&mine, field).unwrap()
        }
    }

    tilo_test_env::scenario! {
        fn youtube_keeps_how_each_person_watches;

        phase the_settings_place_holds_every_playback_preference;
        {
            let w = Watch::new();
            let page = w.open("settings_page", vec![Value::resource(&w.yt)]);
            let tree = page.tree();
            let sections: Vec<String> = of_kind(tree, "ui.Section")
                .into_iter()
                .filter_map(|s| s.props.get("title").and_then(Value::as_text))
                .map(str::to_owned)
                .collect();
            assert!(sections.iter().any(|t| t == "Playback"), "{sections:?}");
            assert!(sections.iter().any(|t| t == "Community marks"), "{sections:?}");
            let labels: Vec<String> = of_kind(tree, "ui.Toggle")
                .into_iter()
                .map(|t| text_prop(t, "label"))
                .collect();
            for said in [
                "Play the next video on its own",
                "Show comments",
                "Show dislike counts",
                "Skip segments SponsorBlock marks",
                "Community titles and pictures (DeArrow)",
            ] {
                assert!(labels.iter().any(|l| l == said), "{said} is not offered: {labels:?}");
            }
            let buttons: Vec<String> = of_kind(tree, "ui.Button")
                .into_iter()
                .map(|b| text_prop(b, "label"))
                .collect();
            assert!(buttons.iter().any(|b| b == "1.5×"), "a speed is offered: {buttons:?}");
            assert!(buttons.iter().any(|b| b == "1080p"), "a quality is offered: {buttons:?}");
        }

        phase a_stream_cut_short_says_where_and_try_again_continues_there;
        {
            let w = Watch::new();
            w.channel("mkbhd", "MKBHD");
            let video = w.video("v1", "A week on one charge", "mkbhd", "MKBHD");
            w.call_and_approve("play", vec![Value::resource(&video)]);
            // The player stopped at 2:05 and said why.
            let page = w.open("video_page", vec![Value::resource(&video)]);
            let player = of_kind(page.tree(), "ui.VideoPlayer")
                .into_iter()
                .next()
                .expect("the player shows the video");
            page.fire_with(
                &player.key,
                "fail",
                Some(&Value::List(vec![
                    Value::text("the service refused the rest of the stream"),
                    Value::Float(125.0),
                ])),
            )
            .expect("the player reports why it stopped");
            let page = w.open("video_page", vec![Value::resource(&video)]);
            let banner = of_kind(page.tree(), "ui.Banner")
                .into_iter()
                .next()
                .expect("the notice offers to continue the stream");
            assert_eq!(
                text_prop(banner, "title"),
                "The stream stopped at 2:05",
                "the notice names where it stopped"
            );
            let action = match banner.props.get("action") {
                Some(Value::Text(label)) => Some(label.as_str()),
                Some(Value::Opt(Some(label))) => label.as_text(),
                _ => None,
            };
            assert_eq!(action, Some("Try again"));
            // One press asks the service for a fresh address, and the session stands where the
            // stream stopped.
            w.press(&page, &banner.key, "act");
            assert_eq!(
                w.asked("youtube.stream"),
                vec![serde_json::json!(["v1", "auto"])],
                "the service is asked where the video's bytes are now"
            );
            let page = w.open("video_page", vec![Value::resource(&video)]);
            let player = of_kind(page.tree(), "ui.VideoPlayer")
                .into_iter()
                .next()
                .expect("the player shows the video");
            let position = match player.props.get("position") {
                Some(Value::Float(position)) => Some(*position),
                Some(Value::Opt(Some(position))) => match &**position {
                    Value::Float(seconds) => Some(*seconds),
                    _ => None,
                },
                _ => None,
            };
            assert_eq!(position, Some(125.0), "and plays on from where it stopped");
        }

        phase a_comment_is_liked_and_the_heart_says_so;
        {
            let w = Watch::new();
            w.channel("mkbhd", "MKBHD");
            let video = w.video("v1", "A week on one charge", "mkbhd", "MKBHD");
            let comment = w.comment("c1", "v1", "The ferry was late");
            w.call("like_comment", vec![Value::resource(&w.yt), Value::resource(&comment)]);
            let liked = match w.rt.read(&w.yt, "liked_comments").unwrap() {
                Value::List(items) => items,
                other => panic!("liked_comments reads {other:?}"),
            };
            assert_eq!(liked, vec![Value::text("c1")], "the person liked it");
            // The page's heart is on for the comment the person liked.
            let page = w.open("video_page", vec![Value::resource(&video)]);
            let heart = of_kind(page.tree(), "ui.Button")
                .into_iter()
                .find(|b| b.props.get("icon") == Some(&Value::text("heart")))
                .expect("the comment offers a heart");
            assert_eq!(heart.props.get("toggled"), Some(&Value::Bool(true)));
            // Pressing it again takes the like back.
            w.call(
                "like_comment",
                vec![Value::resource(&w.yt), Value::resource(&comment), Value::Bool(false)],
            );
            let liked = match w.rt.read(&w.yt, "liked_comments").unwrap() {
                Value::List(items) => items,
                other => panic!("liked_comments reads {other:?}"),
            };
            assert!(liked.is_empty(), "the like is taken back");
        }

        phase a_comments_switch_decides_what_the_video_page_shows;
        {
            let w = Watch::new();
            w.channel("mkbhd", "MKBHD");
            let video = w.video("v1", "A week on one charge", "mkbhd", "MKBHD");
            w.comment("c1", "v1", "The ferry was late");
            let page = w.open("video_page", vec![Value::resource(&video)]);
            assert!(
                Watch::texts(&page).iter().any(|t| t == "The ferry was late"),
                "the comment is shown while comments are on"
            );
            w.call("set_comments", vec![Value::resource(&w.yt), Value::Bool(false)]);
            let page = w.open("video_page", vec![Value::resource(&video)]);
            let texts = Watch::texts(&page);
            assert!(
                !texts.iter().any(|t| t == "The ferry was late"),
                "a page with comments off shows none: {texts:?}"
            );
            assert!(
                texts.iter().any(|t| t == "Comments are turned off in Settings."),
                "and says where they are turned off: {texts:?}"
            );
            w.call("set_comments", vec![Value::resource(&w.yt), Value::Bool(true)]);
            let page = w.open("video_page", vec![Value::resource(&video)]);
            assert!(Watch::texts(&page).iter().any(|t| t == "The ferry was late"), "and back");
        }

        phase the_speed_chosen_is_the_player_s_speed;
        {
            let w = Watch::new();
            w.channel("veritasium", "Veritasium");
            let video = w.video("v2", "Why the sky is blue", "veritasium", "Veritasium");
            w.call("set_speed", vec![Value::resource(&w.yt), Value::Float(1.5)]);
            assert_eq!(w.preference("speed"), Value::Float(1.5));
            // The video plays through the session, and the page's player starts at the speed
            // the person chose rather than at the window's default.
            // Playing reaches the device's player, so the workspace asks the person first.
            w.call_and_approve("play", vec![Value::resource(&video)]);
            let page = w.open("video_page", vec![Value::resource(&video)]);
            let player = of_kind(page.tree(), "ui.VideoPlayer")
                .into_iter()
                .next()
                .expect("the page plays the video");
            assert_eq!(
                player.props.get("rate"),
                Some(&Value::Float(1.5)),
                "the player plays at the speed kept with the person"
            );
        }
    }

    /// This device's Grayjay bridge: the app's `engine` calls, answered over a key the test
    /// holds, so what it reads and writes stays in this process. It keeps the actions each job
    /// runs when it ends, as the device does.
    #[derive(Clone)]
    struct Bridge {
        engine: tilolang_grayjay::Engine,
        handlers: Rc<RefCell<HashMap<String, JobHandlers>>>,
        /// The record of each job the bridge told ended, as the device keeps it.
        ended: Arc<(
            std::sync::Mutex<HashMap<String, serde_json::Value>>,
            std::sync::Condvar,
        )>,
    }

    impl Bridge {
        /// The job's record as the device reads it, while it runs or once it ended.
        fn record(&self, job: &str) -> Option<serde_json::Value> {
            if let Some(ended) = self.ended.0.lock().unwrap().get(job) {
                return Some(ended.clone());
            }
            let said = tilolang_grayjay::Engine::status(job).ok()?;
            tilolang_engine::record_of(job, &said)
        }

        /// The record of `job` once the bridge tells it ended.
        fn ended(&self, job: &str) -> serde_json::Value {
            let (held, told) = &*self.ended;
            let (held, waited) = told
                .wait_timeout_while(
                    held.lock().unwrap(),
                    std::time::Duration::from_secs(6),
                    |held| !held.contains_key(job),
                )
                .unwrap();
            assert!(!waited.timed_out(), "the Grayjay job {job} did not end");
            held[job].clone()
        }
    }

    impl EngineHost for Bridge {
        fn call(&self, app: &str, op: &str, input: &str) -> Result<String, String> {
            if app != "so.tilo.tube" {
                return Err(format!("`{app}` is not the app this bridge answers for"));
            }
            self.engine.call(op, input)
        }

        fn start(
            &self,
            app: &str,
            op: &str,
            input: &str,
            handlers: &JobHandlers,
        ) -> Result<String, String> {
            if app != "so.tilo.tube" {
                return Err(format!("`{app}` is not the app this bridge answers for"));
            }
            // The host names each job, as the device does.
            let job = format!("grayjay-{}", self.handlers.borrow().len().saturating_add(1));
            let (named, ended) = (job.clone(), Arc::clone(&self.ended));
            self.engine.start(
                &job,
                op,
                input,
                Arc::new(move |_, detail| {
                    let record = tilolang_engine::record_of(&named, &detail.to_string())
                        .expect("the bridge tells a job's end as an object");
                    ended.0.lock().unwrap().insert(named.clone(), record);
                    ended.1.notify_all();
                }),
            )?;
            self.handlers
                .borrow_mut()
                .insert(job.clone(), handlers.clone());
            Ok(job)
        }

        fn job(&self, job: &str) -> Result<Option<serde_json::Value>, String> {
            Ok(self.record(job))
        }

        fn cancel(&self, job: &str) -> bool {
            tilolang_grayjay::Engine::cancel(job)
        }
    }

    /// The `YouTube` app over its Grayjay bridge, with a Grayjay device the test runs.
    struct Linked {
        rt: Runtime,
        app: App,
        yt: ResourceRef,
        bridge: Bridge,
    }

    impl Linked {
        fn new() -> Self {
            let engine = tilolang_grayjay::Engine::with_key_source(Arc::new(
                tilolang_grayjay::FixedKey::new(vec![7_u8; 32]),
            ));
            let rt = Runtime::new(tilolang_runtime::AmStore::new(), TestAuthority::new()).unwrap();
            rt.set_clock(|| "2026-11-23T09:00:00Z".to_owned());
            let bridge = Bridge {
                engine,
                handlers: Rc::new(RefCell::new(HashMap::new())),
                ended: Arc::default(),
            };
            rt.set_engine(bridge.clone());
            let playback = App::compile(PLAYBACK, &[]);
            playback.load(&rt);
            let session =
                tilolang_tilo::platform::session_package().expect("the session's package");
            rt.load_foreign(session.clone()).expect("the session loads");
            let app = App::compile(SOURCE, &[playback.meta().clone(), session]);
            app.load(&rt);
            rt.set_foreign_invoker(Dispatch::new());
            let yt = rt.create_root("YouTube").unwrap();
            Self {
                rt,
                app,
                yt,
                bridge,
            }
        }

        fn call(&self, action: &str, args: Vec<Value>) -> InvokeOutcome {
            let id = self.app.action(action);
            self.rt
                .invoke_action(&me(), (id.as_str(), args))
                .unwrap_or_else(|why| panic!("{action}: {why}"))
        }

        /// Waits for the job under way to end, then runs the action its start named for the
        /// end with the job's record, as the device does once the bridge's work is over.
        fn settle(&self) {
            loop {
                let job = self.text("sync_job");
                if job.is_empty() {
                    return;
                }
                let record = self.bridge.ended(&job);
                self.rt.set_job(&job, &record);
                let done = self.bridge.handlers.borrow()[&job]
                    .done
                    .clone()
                    .expect("the Grayjay job names what runs when it ends");
                let call = self.rt.job_call(&done, &record).unwrap();
                let outcome = self.rt.invoke_action(&me(), call).unwrap();
                assert!(
                    matches!(outcome, InvokeOutcome::Done(_)),
                    "the Grayjay job's end came to {outcome:?}"
                );
                assert_ne!(self.text("sync_job"), job, "the job's end lets it go");
            }
        }

        fn text(&self, field: &str) -> String {
            match self.rt.read(&self.yt, field).unwrap() {
                Value::Text(text) => text,
                other => panic!("{field} reads {other:?}"),
            }
        }

        fn devices(&self) -> Vec<ResourceRef> {
            match self.rt.read(&self.yt, "devices").unwrap() {
                Value::List(items) => items
                    .into_iter()
                    .filter_map(|item| match item {
                        Value::Ref(reference) => Some(Rc::unwrap_or_clone(reference.target)),
                        _ => None,
                    })
                    .collect(),
                other => panic!("devices reads {other:?}"),
            }
        }

        fn device_field(&self, device: &ResourceRef, field: &str) -> Value {
            self.rt.read(device, field).unwrap()
        }

        /// The keys the app is subscribed to, as its own records hold them.
        fn subscribed_keys(&self) -> Vec<String> {
            match self.rt.read(&self.yt, "subscriptions").unwrap() {
                Value::List(items) => items
                    .into_iter()
                    .filter_map(|item| match item {
                        Value::Ref(reference) => {
                            let held = Rc::unwrap_or_clone(reference.target);
                            match self.rt.read(&held, "key").unwrap() {
                                Value::Text(key) => Some(key),
                                _ => None,
                            }
                        }
                        _ => None,
                    })
                    .collect(),
                other => panic!("subscriptions reads {other:?}"),
            }
        }

        /// The video keys the app's history holds.
        fn watched_keys(&self) -> Vec<String> {
            match self.rt.read(&self.yt, "history").unwrap() {
                Value::List(items) => items
                    .into_iter()
                    .filter_map(|item| match item {
                        Value::Ref(reference) => {
                            let held = Rc::unwrap_or_clone(reference.target);
                            match self.rt.read(&held, "key").unwrap() {
                                Value::Text(key) => Some(key),
                                _ => None,
                            }
                        }
                        _ => None,
                    })
                    .collect(),
                other => panic!("history reads {other:?}"),
            }
        }

        fn open(&self, view: &str, args: Vec<Value>) -> ViewInstance {
            let mut opened = self
                .rt
                .open_view(&me(), &self.app.view(view), args)
                .unwrap_or_else(|why| panic!("{view}: {why}"));
            opened.set_lazy_rows(false).unwrap();
            opened
        }

        fn texts(view: &ViewInstance) -> Vec<String> {
            of_kind(view.tree(), "ui.Text")
                .into_iter()
                .map(|node| text_prop(node, "value"))
                .collect()
        }

        /// A channel the service answered with, which the app's subscriptions key.
        fn channel(&self, key: &str, name: &str) -> ResourceRef {
            seed_origin(
                &self.rt,
                "youtube.channel",
                &self.yt,
                &field_id(&self.app, "YouTube", "channels"),
                &type_id(&self.app, "Channel"),
                vec![
                    ("key", Value::text(key)),
                    ("name", Value::text(name)),
                    ("handle", Value::text(format!("@{key}"))),
                    ("subscribers", Value::Int(1000)),
                ],
            )
        }
    }

    /// A Grayjay device that holds one channel's subscription and one watched video.
    fn grayjay_peer() -> Peer {
        Peer::start(
            vec![tilolang_grayjay::SharedSubscription {
                url: "https://youtube.com/@alice".into(),
                name: "Alice".into(),
            }],
            vec!["https://youtube.com/watch?v=one".into()],
            Some("SECRET42".into()),
        )
    }

    tilo_test_env::scenario! {
        fn youtube_pairs_approves_revokes_and_syncs_with_grayjay;

        phase an_invite_records_a_device_waiting_for_approval;
        {
            let app = Linked::new();
            let peer = grayjay_peer();
            app.call(
                "pair_device",
                vec![Value::resource(&app.yt), Value::text(peer.invite())],
            );
            app.settle();

            let devices = app.devices();
            assert_eq!(
                devices.len(),
                1,
                "the paired device is recorded; trouble {:?}, notice {:?}",
                app.text("sync_trouble"),
                app.text("sync_notice")
            );
            assert_eq!(
                app.device_field(&devices[0], "key"),
                Value::text(&peer.route().key),
                "the device is known by its key, the fingerprint Grayjay shows"
            );
            assert_eq!(app.device_field(&devices[0], "approved"), Value::Bool(false));
            assert_eq!(app.device_field(&devices[0], "revoked"), Value::Bool(false));
            assert!(
                app.text("sync_notice").contains("approve it"),
                "the person is asked to check the fingerprint: {}",
                app.text("sync_notice")
            );

            // The settings place shows the device with the fingerprint to check.
            let page = app.open("settings_page", vec![Value::resource(&app.yt)]);
            let sections: Vec<String> = of_kind(page.tree(), "ui.Section")
                .into_iter()
                .filter_map(|section| section.props.get("title").and_then(Value::as_text))
                .map(str::to_owned)
                .collect();
            assert!(sections.iter().any(|title| title == "Grayjay sync"), "{sections:?}");
            let rows: Vec<String> = of_kind(page.tree(), "ui.ListRow")
                .into_iter()
                .filter_map(|row| row.props.get("secondary").and_then(Value::as_text))
                .map(str::to_owned)
                .collect();
            assert!(
                rows.iter().any(|row| row.contains(&peer.route().key)),
                "the fingerprint is shown: {rows:?}"
            );
            let buttons: Vec<String> = of_kind(page.tree(), "ui.Button")
                .into_iter()
                .map(|button| text_prop(button, "label"))
                .collect();
            assert!(buttons.iter().any(|label| label == "Pair device"), "{buttons:?}");
        }

        phase an_approved_device_carries_subscriptions_both_ways_and_history_in;
        {
            let app = Linked::new();
            let peer = grayjay_peer();
            app.call(
                "pair_device",
                vec![Value::resource(&app.yt), Value::text(peer.invite())],
            );
            app.settle();
            let device = app.devices().remove(0);
            app.call("approve_device", vec![Value::resource(&app.yt), Value::resource(&device)]);
            assert_eq!(app.device_field(&device, "approved"), Value::Bool(true));

            // The client follows one channel of its own, which the other app receives.
            let channel = app.channel("mkbhd", "MKBHD");
            app.call(
                "subscribe",
                vec![Value::resource(&channel), Value::Bool(true)],
            );

            app.call("sync_devices", vec![Value::resource(&app.yt)]);
            app.settle();

            assert!(
                app.subscribed_keys().iter().any(|key| key == "@alice"),
                "the channel Grayjay follows is subscribed here: {:?}; notice {:?}, trouble {:?}",
                app.subscribed_keys(),
                app.text("sync_notice"),
                app.text("sync_trouble"),
            );
            assert!(
                app.watched_keys().iter().any(|key| key == "one"),
                "the video Grayjay watched is in the history: {:?}",
                app.watched_keys()
            );
            assert_eq!(
                peer.pushed(),
                vec![vec![tilolang_grayjay::SharedSubscription {
                    url: "https://youtube.com/@mkbhd".into(),
                    name: "MKBHD".into(),
                }]],
                "the client's subscription went to the other app"
            );
            assert_eq!(app.device_field(&device, "last_error"), Value::text(""));
            assert_eq!(
                app.text("sync_notice"),
                "Synced: 1 new subscription and 1 new watched video came in."
            );

            // A second exchange finds nothing new and says so.
            app.call("sync_devices", vec![Value::resource(&app.yt)]);
            app.settle();
            assert_eq!(app.text("sync_notice"), "Grayjay and this client are in step.");
        }

        phase a_revoked_device_syncs_nothing;
        {
            let app = Linked::new();
            let peer = grayjay_peer();
            app.call(
                "pair_device",
                vec![Value::resource(&app.yt), Value::text(peer.invite())],
            );
            app.settle();
            let device = app.devices().remove(0);
            app.call("approve_device", vec![Value::resource(&app.yt), Value::resource(&device)]);
            app.call(
                "revoke_device",
                vec![Value::resource(&app.yt), Value::resource(&device)],
            );
            assert_eq!(app.device_field(&device, "revoked"), Value::Bool(true));
            assert_eq!(app.device_field(&device, "approved"), Value::Bool(false));

            app.call("sync_devices", vec![Value::resource(&app.yt)]);
            assert_eq!(
                app.text("sync_trouble"),
                "Approve a Grayjay device first",
                "a revoked device is not exchanged with"
            );
            assert!(peer.pushed().is_empty(), "nothing was sent to the revoked device");

            // The settings place says the device is gone from the exchange.
            let page = app.open("settings_page", vec![Value::resource(&app.yt)]);
            let texts = Linked::texts(&page);
            assert!(
                texts.iter().any(|text| text == "No approved devices yet. Pairing needs a confirmation on both ends."),
                "{texts:?}"
            );
        }

        phase a_device_that_does_not_answer_says_why;
        {
            let app = Linked::new();
            let peer = grayjay_peer();
            app.call(
                "pair_device",
                vec![Value::resource(&app.yt), Value::text(peer.invite())],
            );
            app.settle();
            let device = app.devices().remove(0);
            app.call("approve_device", vec![Value::resource(&app.yt), Value::resource(&device)]);

            // The device goes away before the exchange.
            drop(peer);
            app.call("sync_devices", vec![Value::resource(&app.yt)]);
            app.settle();

            let said = match app.device_field(&device, "last_error") {
                Value::Text(error) => error,
                other => panic!("last_error reads {other:?}"),
            };
            assert!(!said.is_empty(), "the device's failure is recorded");
            assert_eq!(app.text("sync_notice"), "1 of 1 devices did not exchange.");
        }

        phase a_subscription_from_another_site_is_not_taken;
        {
            let app = Linked::new();
            let peer = Peer::start(
                vec![
                    tilolang_grayjay::SharedSubscription {
                        url: "https://example.com/@spam".into(),
                        name: "Spam".into(),
                    },
                    tilolang_grayjay::SharedSubscription {
                        url: "https://youtube.com/@real".into(),
                        name: "Real".into(),
                    },
                ],
                vec![
                    "https://example.com/watch?v=no".into(),
                    "https://youtube.com/watch?v=yes".into(),
                ],
                None,
            );
            app.call(
                "pair_device",
                vec![Value::resource(&app.yt), Value::text(peer.invite())],
            );
            app.settle();
            let device = app.devices().remove(0);
            app.call(
                "approve_device",
                vec![Value::resource(&app.yt), Value::resource(&device)],
            );
            app.call("sync_devices", vec![Value::resource(&app.yt)]);
            app.settle();

            assert_eq!(
                app.subscribed_keys(),
                vec!["@real".to_string()],
                "only a YouTube channel is subscribed"
            );
            assert_eq!(
                app.watched_keys(),
                vec!["yes".to_string()],
                "only a YouTube video is kept in the history"
            );
        }

        phase an_invite_that_does_not_read_says_why;
        {
            let app = Linked::new();
            app.call(
                "pair_device",
                vec![Value::resource(&app.yt), Value::text("not an invite")],
            );
            app.settle();
            assert!(
                app.text("sync_trouble").contains("Pairing failed"),
                "the refusal is the person's to read: {}",
                app.text("sync_trouble")
            );
            assert!(app.devices().is_empty(), "nothing was recorded");
        }
    }
    tilo_test_env::scenario! {
        fn each_kind_of_marked_segment_has_its_own_handling;

        phase the_defaults_skip_the_kinds_and_the_person_changes_one_at_a_time;
        {
            let w = Watch::new();
            w.channel("mkbhd", "MKBHD");
            let first = w.video("v1", "A week on one charge", "mkbhd", "MKBHD");
            // A six hundred second video: an intro, a sponsor read and filler.
            w.segment("s-intro", "v1", "intro", 0, 10);
            w.segment("s-sponsor", "v1", "sponsor", 120, 180);
            w.segment("s-filler", "v1", "filler", 300, 330);

            // Every kind is skipped until the person says otherwise: the sponsor read at a
            // quarter of the way in is passed.
            w.call_and_approve(
                "skip_segment",
                vec![Value::resource(&first), Value::Float(0.25)],
            );
            assert_eq!(
                history_progress(&w, "v1").to_bits(),
                0.3_f64.to_bits(),
                "the playhead moved to the sponsor read's end"
            );

            // Filler is marked rather than skipped, and the intro is ignored.
            w.call(
                "set_segment_mode",
                vec![
                    Value::resource(&w.yt),
                    Value::text("filler"),
                    Value::text("show"),
                ],
            );
            w.call(
                "set_segment_mode",
                vec![
                    Value::resource(&w.yt),
                    Value::text("intro"),
                    Value::text("disabled"),
                ],
            );
            let second = w.video("v2", "Three cameras, one question", "mkbhd", "MKBHD");
            w.segment("s2-intro", "v2", "intro", 0, 10);
            w.segment("s2-filler", "v2", "filler", 300, 330);
            w.segment("s2-sponsor", "v2", "sponsor", 120, 180);
            w.call_and_approve(
                "skip_segment",
                vec![Value::resource(&second), Value::Float(0.01)],
            );
            assert_eq!(
                history_progress(&w, "v2").to_bits(),
                0.0_f64.to_bits(),
                "an ignored kind is not skipped, and nothing is watched"
            );
            w.call_and_approve(
                "skip_segment",
                vec![Value::resource(&second), Value::Float(0.52)],
            );
            assert_eq!(
                history_progress(&w, "v2").to_bits(),
                0.0_f64.to_bits(),
                "a kind the person chose to see is never skipped on its own"
            );
            w.call_and_approve(
                "skip_segment",
                vec![Value::resource(&second), Value::Float(0.25)],
            );
            assert_eq!(
                history_progress(&w, "v2").to_bits(),
                0.3_f64.to_bits(),
                "a kind left alone is still skipped"
            );

            // The press the player offers for a kind shown rather than skipped skips it: the
            // playhead moves to the filler's end.
            w.call_and_approve(
                "skip_marked",
                vec![Value::resource(&second), Value::Float(0.52)],
            );
            assert_eq!(
                history_progress(&w, "v2").to_bits(),
                0.55_f64.to_bits(),
                "the press moves the playhead to the filler's end"
            );
            // It skips nothing where the kind is one the player handles on its own.
            w.call_and_approve(
                "skip_marked",
                vec![Value::resource(&second), Value::Float(0.25)],
            );
            assert_eq!(
                history_progress(&w, "v2").to_bits(),
                0.55_f64.to_bits(),
                "a skipped kind is not the button's"
            );
        }

        phase dearrow_titles_and_pictures_are_two_switches;
        {
            let w = Watch::new();
            w.channel("mkbhd", "MKBHD");
            let video = w.branded_video("v1", "A week on one charge", "mkbhd", "MKBHD");
            let page = w.open("video_page", vec![Value::resource(&video)]);
            let said = Watch::texts(&page);
            assert!(
                said.iter().any(|t| t == "The community's v1"),
                "both halves on reads the community's title: {said:?}"
            );
            assert!(poster(&page) == Some("https://img.example/v1-community.jpg".to_owned()));

            // Titles off alone: the maker's title, the community's picture still.
            w.call("set_dearrow_titles", vec![Value::resource(&w.yt), Value::Bool(false)]);
            let page = w.open("video_page", vec![Value::resource(&video)]);
            let said = Watch::texts(&page);
            assert!(
                said.iter().any(|t| t == "A week on one charge"),
                "titles off reads the maker's: {said:?}"
            );
            assert_eq!(
                poster(&page),
                Some("https://img.example/v1-community.jpg".to_owned()),
                "the picture is still the community's"
            );

            // Pictures off as well: the maker's picture, and the title stays the maker's.
            w.call(
                "set_dearrow_thumbnails",
                vec![Value::resource(&w.yt), Value::Bool(false)],
            );
            let page = w.open("video_page", vec![Value::resource(&video)]);
            assert_eq!(
                poster(&page),
                Some("https://img.example/v1-maker.jpg".to_owned()),
                "pictures off reads the maker's"
            );
            // Titles back on alone reads the community's title again.
            w.call("set_dearrow_titles", vec![Value::resource(&w.yt), Value::Bool(true)]);
            let page = w.open("video_page", vec![Value::resource(&video)]);
            assert!(
                Watch::texts(&page)
                    .iter()
                    .any(|t| t == "The community's v1"),
                "titles on alone reads the community's"
            );
        }

        phase a_service_that_cannot_be_reached_says_what_is_still_here;
        {
            let w = Watch::new();
            let _ = w.scenario("YouTube cannot be reached");
            let page = w.open("feed", vec![Value::resource(&w.yt)]);
            let banner = of_kind(page.tree(), "ui.Banner")
                .into_iter()
                .next()
                .expect("the notice stands over the place");
            assert_eq!(
                text_prop(banner, "title"),
                "Can't reach YouTube",
                "the notice names the service"
            );
            let said = Watch::texts(&page);
            assert!(
                said.iter()
                    .any(|t| t == "Your queue and history are still here."),
                "and says what still works: {said:?}"
            );
        }
    }

    /// The poster the video page shows, as the address it reads.
    fn poster(page: &ViewInstance) -> Option<String> {
        of_kind(page.tree(), "ui.Image")
            .into_iter()
            .find_map(|image| match image.props.get("src") {
                Some(Value::Text(src)) => Some(src.clone()),
                _ => None,
            })
    }

    /// How far into the video keyed `key` the person's history says they got.
    fn history_progress(w: &Watch, key: &str) -> f64 {
        let held = match w.rt.read(&w.yt, "history").unwrap() {
            Value::List(items) => items,
            other => panic!("history reads {other:?}"),
        };
        for item in held {
            let Value::Ref(at) = item else { continue };
            let at = std::rc::Rc::unwrap_or_clone(at.target);
            if w.rt.read(&at, "key").unwrap() != Value::text(key) {
                continue;
            }
            return match w.rt.read(&at, "progress").unwrap() {
                Value::Float(progress) => progress,
                other => panic!("progress reads {other:?}"),
            };
        }
        0.0
    }
    tilo_test_env::scenario! {
        fn the_community_marks_take_their_colours_and_what_they_skip_is_said;

        phase the_seek_bar_marks_the_kinds_the_person_sees_and_not_the_ones_they_ignore;
        {
            let w = Watch::new();
            w.channel("mkbhd", "MKBHD");
            let video = w.video("v1", "A week on one charge", "mkbhd", "MKBHD");
            w.segment("s-intro", "v1", "intro", 0, 60);
            w.segment("s-sponsor", "v1", "sponsor", 120, 180);
            let marks = |page: &ViewInstance| match page
                .tree()
                .first_of_kind("ui.VideoPlayer")
                .and_then(|player| player.props.get("markers"))
            {
                Some(Value::Text(marks)) => marks.clone(),
                other => panic!("the player's marks read {other:?}"),
            };
            w.call_and_approve("play", vec![Value::resource(&video)]);
            let page = w.open("video_page", vec![Value::resource(&video)]);
            let marked = marks(&page);
            assert!(
                marked.contains("#00d400"),
                "the sponsor read in its green: {marked}"
            );
            assert!(
                marked.contains("#00ffff"),
                "the intro in its cyan: {marked}"
            );
            assert!(marked.contains("Sponsor"), "and named: {marked}");

            w.call(
                "set_segment_mode",
                vec![
                    Value::resource(&w.yt),
                    Value::text("intro"),
                    Value::text("disabled"),
                ],
            );
            let page = w.open("video_page", vec![Value::resource(&video)]);
            let marked = marks(&page);
            assert!(
                !marked.contains("#00ffff"),
                "an ignored kind is not marked: {marked}"
            );
            assert!(
                marked.contains("#00d400"),
                "the sponsor read still is: {marked}"
            );

            w.call(
                "set_sponsorblock",
                vec![Value::resource(&w.yt), Value::Bool(false)],
            );
            let page = w.open("video_page", vec![Value::resource(&video)]);
            assert_eq!(marks(&page), "[]", "nothing is marked while the marks are off");
        }

        phase a_skipped_segment_says_which_one_it_skipped;
        {
            let w = Watch::new();
            w.channel("mkbhd", "MKBHD");
            let video = w.video("v1", "A week on one charge", "mkbhd", "MKBHD");
            w.segment("s-sponsor", "v1", "sponsor", 120, 180);
            w.call_and_approve(
                "skip_segment",
                vec![Value::resource(&video), Value::Float(0.25)],
            );
            assert_eq!(
                w.text(&w.yt, "notice"),
                "Skipped Sponsor (2:00–3:00)",
                "the notice names the kind and where it ran"
            );
            w.call("dismiss_notice", vec![Value::resource(&w.yt)]);
            assert_eq!(w.text(&w.yt, "notice"), "", "and the person may close it");
        }

        phase a_videos_link_is_copied_and_a_dead_one_says_so;
        {
            let w = Watch::new();
            w.channel("mkbhd", "MKBHD");
            let video = w.video("v1", "A week on one charge", "mkbhd", "MKBHD");
            w.call_and_approve("copy_link", vec![Value::resource(&video)]);
            assert_eq!(
                w.clipboard.text(),
                "https://youtu.be/v1",
                "the link is on the clipboard"
            );
            assert_eq!(
                w.text(&w.yt, "notice"),
                "Link copied: https://youtu.be/v1"
            );
            w.call_and_approve(
                "open_link",
                vec![Value::resource(&w.yt), Value::text("tube:watch?v=gone")],
            );
            assert_eq!(
                w.text(&w.yt, "notice"),
                "That video is no longer available"
            );
        }

        phase a_comment_the_creator_liked_says_so;
        {
            let w = Watch::new();
            w.channel("mkbhd", "MKBHD");
            let video = w.video("v1", "A week on one charge", "mkbhd", "MKBHD");
            seed_origin(
                &w.rt,
                "youtube.comment",
                &w.yt,
                &field_id(&w.app, "YouTube", "comments"),
                &type_id(&w.app, "Comment"),
                vec![
                    ("key", Value::text("c1")),
                    ("video_key", Value::text("v1")),
                    ("author", Value::text("Nils")),
                    ("text", Value::text("The ferry was late")),
                    ("likes", Value::Int(3)),
                    ("published", Value::text("2026-11-02T08:00:00Z")),
                    ("hearted", Value::Bool(true)),
                ],
            );
            let page = w.open("video_page", vec![Value::resource(&video)]);
            let chips: Vec<String> = of_kind(page.tree(), "ui.Chip")
                .into_iter()
                .filter_map(|chip| match chip.props.get("label") {
                    Some(Value::Text(label)) => Some(label.clone()),
                    _ => None,
                })
                .collect();
            assert!(
                chips.iter().any(|chip| chip == "Liked by the creator"),
                "a hearted comment says so: {chips:?}"
            );
        }

        phase what_each_change_did_is_a_sentence_the_history_reads;
        {
            let w = Watch::new();
            let did = |action: &str| {
                w.app
                    .meta()
                    .action_named(action)
                    .and_then(|action| action.did.clone())
            };
            // The change each action makes says what it did, both ways where it goes both.
            for (action, said) in [
                ("subscribe", "unsubscribed from a creator"),
                ("like", "took back a like"),
                ("watch_later", "removed a video from the watch queue"),
                ("like_comment", "took back a comment like"),
                ("reply_to_comment", "replied to a comment"),
                ("retract_reply", "retracted a reply"),
                ("forget", "deleted a video from the watch history"),
                ("delete_history", "deleted the watch history"),
            ] {
                assert_eq!(did(action).as_deref(), Some(said), "{action}'s words");
            }
            // A change that goes both ways picks its words by the parameter.
            for action in ["subscribe", "like", "watch_later", "like_comment"] {
                assert!(
                    w.app.meta().action_named(action).is_some_and(|a| a.did_by.is_some()),
                    "{action} says what it did whichever way it went"
                );
            }
        }

        phase the_settings_describe_each_kind_of_marked_segment;
        {
            let w = Watch::new();
            let page = w.open("settings_page", vec![Value::resource(&w.yt)]);
            let said = Watch::texts(&page);
            for words in [
                "Paid promotion, paid referrals and direct advertisements.",
                "Tangential scenes that only make the video longer.",
                "Segments are marked by the SponsorBlock community, in their colour on the seek bar.",
            ] {
                assert!(
                    said.iter().any(|said| said == words),
                    "{words}: {said:?}"
                );
            }
            let buttons: Vec<String> = of_kind(page.tree(), "ui.Button")
                .into_iter()
                .filter_map(|button| text_prop(button, "label").into())
                .collect();
            assert!(
                buttons.iter().any(|label| label == "Automatic"),
                "the quality row says Automatic: {buttons:?}"
            );
        }

        phase the_queue_counts_the_videos_whose_details_are_not_here;
        {
            let w = Watch::new();
            w.channel("mkbhd", "MKBHD");
            let video = w.video("v1", "A week on one charge", "mkbhd", "MKBHD");
            w.call("watch_later", vec![Value::resource(&video)]);
            seed_origin(
                &w.rt,
                "youtube.queued",
                &w.yt,
                &field_id(&w.app, "YouTube", "queue"),
                &type_id(&w.app, "QueuedVideo"),
                vec![("key", Value::text("elsewhere"))],
            );
            let mut page = w.open("feed", vec![Value::resource(&w.yt)]);
            page.set_view_state("place", Value::text("later"));
            page.poll_patches().expect("the place draws");
            let said = Watch::texts(&page);
            assert!(
                said.iter()
                    .any(|t| t.contains("1 more queued videos will show once")),
                "the queue counts what waits for its details: {said:?}"
            );
        }
    }
}
