//! Every app under `apps/tl`, compiled with its committed ids and run end to end: a chat with
//! embedded agent blocks (the fixture `tests/block_chat`), letters, Today's foreign views and its
//! cleanup action, lists that open their items in windows of their own, view state, and every
//! root's window at a compact
//! and a wide space.

#[cfg(test)]
mod cases {
    use crate::common::*;
    use serde_json::json;
    use tilolang::IdsLock;
    use tilolang_runtime::{
        Actor, EditOutcome, InvokeOutcome, MemorySink, ModuleHash, PackageId, ResourceRef,
        RunOutcome, Runtime, RuntimeError, Space, UiNode, Value, ViewEvent, ViewInstance,
    };

    /// An app's directory (for messages), source and committed lock, all from one path. The
    /// files after the name are the app's scenarios, which its committed lock names.
    macro_rules! app_source {
        ($name:literal $(, $file:literal)*) => {
            (
                concat!("apps/tl/", $name),
                concat!(
                    include_str!(concat!("../../../../apps/tl/", $name, "/app.tl")),
                    $("\n", include_str!(concat!("../../../../apps/tl/", $name, "/", $file)),)*
                ),
                include_str!(concat!("../../../../apps/tl/", $name, "/app.ids")),
            )
        };
    }

    /// The Tasks package, whose scenarios are a file of their own, compiled after its app.
    macro_rules! tasks_source {
        () => {
            (
                "apps/tl/tasks",
                TASKS_SOURCE,
                include_str!("../../../../apps/tl/tasks/app.ids"),
            )
        };
    }

    /// Compile a package with its committed lock, which must already be complete: building
    /// assigns ids to anything new, and a lock that would change is a lock not committed.
    fn build((dir, src, ids): (&str, &str, &str), imports: &[&App]) -> App {
        let lock = IdsLock::parse(ids).unwrap_or_else(|e| panic!("{dir}/app.ids: {e}"));
        let metas: Vec<tilolang::PackageMeta> = imports.iter().map(|a| a.meta().clone()).collect();
        let platform = platform_named(src, &metas);
        let metas = [metas, platform.clone()].concat();
        let compiled = tilolang::compile_package(src, &lock, &metas)
            .unwrap_or_else(|d| panic!("{dir}: {d:#?}"));
        assert_eq!(
            compiled.ids.to_text(),
            ids,
            "{dir}/app.ids is out of date: run `tilolang build {dir}`"
        );
        App { compiled, platform }
    }

    #[derive(Clone)]
    struct Apps {
        discussion: App,
        notes: App,
        /// The address book Tasks hands a task to.
        contacts: App,
        todo: App,
        /// The chat of messages with blocks, a fixture.
        chat: App,
        letters: App,
        counter: App,
        today: App,
        /// The agents' asks and replies, which Chat makes and shows.
        /// Chat: channels, replies and threads.
        channels: App,
        board: App,
        views: App,
    }

    /// Every app the tests here run, compiled once for the test process that asks first.
    fn apps() -> Apps {
        thread_local! {
            static COMPILED: Apps = compile_apps();
        }
        COMPILED.with(Apps::clone)
    }

    fn compile_apps() -> Apps {
        let discussion = build(
            app_source!(
                "discussion",
                "0001-what-people-said-lately.scenario.tl",
                "0002-a-reply-to-a-comment.scenario.tl"
            ),
            &[],
        );
        let (source, ids) = crate::fixtures::NOTES;
        let notes = build(("apps/tl/notes", source, ids), &[&discussion]);
        let contacts = app("contacts");
        let todo = build(tasks_source!(), &[&discussion, &notes, &contacts]);
        let chat = build(
            (
                "crates/lang/tilolang-tilo/tests/block_chat",
                include_str!("block_chat/app.tl"),
                include_str!("block_chat/app.ids"),
            ),
            &[],
        );
        let letters = build(
            (
                "crates/lang/tilolang/tests/fixtures/letters",
                include_str!("../../tilolang/tests/fixtures/letters/app.tl"),
                include_str!("../../tilolang/tests/fixtures/letters/app.ids"),
            ),
            &[],
        );
        let counter = build(app_source!("counter"), &[]);
        let channels = build(
            app_source!(
                "chat",
                "0001-a-team-s-channels.scenario.tl",
                "0002-a-message-from-discord.scenario.tl",
                "0003-a-message-made-from-another.scenario.tl",
                "0004-a-thread.scenario.tl",
                "0005-no-channels-yet.scenario.tl"
            ),
            &[],
        );
        let today = build(
            app_source!("today"),
            &[&discussion, &notes, &todo, &channels],
        );
        let board = build(app_source!("board"), &[]);
        let views = build(app_source!("views"), &[&channels]);
        Apps {
            discussion,
            notes,
            contacts,
            todo,
            chat,
            letters,
            counter,
            today,
            channels,
            board,
            views,
        }
    }

    struct World {
        rt: Runtime,
        auth: TestAuthority,
        sink: MemorySink,
        /// Each loaded package by the name it declares, so a test that names an app reads its id.
        ids: Vec<(String, PackageId)>,
        /// What the host sends its calls to, as a session's dispatch does.
        dispatch: Dispatch,
    }

    fn world(apps: &Apps, store: &ResourceStore) -> World {
        let auth = TestAuthority::new();
        let rt = Runtime::new(store.clone(), auth.clone()).unwrap();
        let sink = MemorySink::new();
        rt.set_sink(sink.clone());
        let dispatch = Dispatch::new();
        rt.set_foreign_invoker(dispatch.clone());
        let ids = [
            &apps.discussion,
            &apps.notes,
            &apps.contacts,
            &apps.todo,
            &apps.chat,
            &apps.letters,
            &apps.counter,
            &apps.today,
            &apps.channels,
            &apps.board,
            &apps.views,
        ]
        .iter()
        .map(|a| (a.meta().app.clone(), a.load(&rt)))
        .collect();
        World {
            rt,
            auth,
            sink,
            ids,
            dispatch,
        }
    }

    impl World {
        /// Run `action` with `args` as its first parameters and the rest at their defaults, as
        /// a caller that leaves them out does.
        fn call(&self, app: &App, action: &str, args: Vec<Value>) -> InvokeOutcome {
            let id = app.action(action);
            let params = app.meta().action_named(action).unwrap().params.len();
            assert!(args.len() <= params, "{action} takes {params} arguments");
            let mut given: Vec<Option<Value>> = args.into_iter().map(Some).collect();
            given.resize(params, None);
            let args = self
                .rt
                .complete_args(&id, given)
                .unwrap_or_else(|e| panic!("{action}: {e}"));
            self.rt.invoke_action(&me(), (id.as_str(), args)).unwrap()
        }

        /// The view `name` with every row of its lists rendered: these checks read the whole
        /// tree, as a host that draws every row does.
        fn view(&self, app: &App, name: &str, args: Vec<Value>) -> ViewInstance {
            let mut view = self
                .rt
                .open_view(&me(), &app.view(name), args)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            view.set_lazy_rows(false)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            view
        }

        fn create(&self, ty: &str) -> ResourceRef {
            self.rt.create(ty).unwrap()
        }

        fn id_of(&self, app: &App) -> &PackageId {
            let name = &app.meta().app;
            &self
                .ids
                .iter()
                .find(|(loaded, _)| loaded == name)
                .unwrap_or_else(|| panic!("{name} is loaded"))
                .1
        }
    }

    /// The id of `app`'s field `field` of its type `ty`: what a control bound to it names.
    fn field_id(app: &App, ty: &str, field: &str) -> String {
        app.meta()
            .types
            .iter()
            .find(|t| t.name == ty)
            .and_then(|t| t.fields.iter().find(|f| f.name == field))
            .unwrap_or_else(|| panic!("{ty}.{field} is declared"))
            .id
            .clone()
    }

    fn res(r: &ResourceRef) -> Value {
        Value::resource(r)
    }

    /// Post as `who`: the runtime authenticates the invoker, the message records it.
    fn post(
        w: &World,
        apps: &Apps,
        conv: &ResourceRef,
        who: &Actor,
        text: &str,
        block: &str,
    ) -> ResourceRef {
        let id = apps.chat.action("post");
        let args = vec![res(conv), Value::text(text), Value::text(block)];
        returned_ref(w.rt.invoke_action(who, (id.as_str(), args)).unwrap())
    }

    fn author_of(w: &World, message: &ResourceRef) -> Actor {
        match w.rt.read(message, "author").unwrap() {
            Value::Actor(p) => p,
            other => panic!("the author is an actor, not {other:?}"),
        }
    }

    fn invocation_of(w: &World, apps: &Apps, message: &ResourceRef) -> ResourceRef {
        let _ = apps;
        let part = items(w, message, "parts").pop().expect("a block part");
        match w.rt.read(&part, "invocation").unwrap() {
            Value::Opt(Some(inner)) => match *inner {
                Value::Ref(r) => std::rc::Rc::unwrap_or_clone(r.target),
                other => panic!("not a reference: {other:?}"),
            },
            other => panic!("the host has recorded no invocation: {other:?}"),
        }
    }

    fn start_chat(w: &World, apps: &Apps) -> (ResourceRef, ResourceRef) {
        let chat = w.create("BlockChat");
        let conv =
            returned_ref(w.call(&apps.chat, "start", vec![res(&chat), Value::text("Plans")]));
        (chat, conv)
    }

    fn items(w: &World, at: &ResourceRef, field: &str) -> Vec<ResourceRef> {
        let Value::List(items) = w.rt.read(at, field).unwrap() else {
            panic!("{field} is not a list");
        };
        items
            .into_iter()
            .map(|v| match v {
                Value::Ref(r) => std::rc::Rc::unwrap_or_clone(r.target),
                other => panic!("not a reference: {other:?}"),
            })
            .collect()
    }

    fn text_of(w: &World, at: &ResourceRef, field: &str) -> String {
        w.rt.read(at, field).unwrap().as_text().unwrap().to_owned()
    }

    /// The thread of a conversation: each message's author and its parts as (kind, body).
    fn thread(w: &World, conv: &ResourceRef) -> Vec<(Actor, Vec<(String, String)>)> {
        items(w, conv, "messages")
            .iter()
            .map(|m| {
                let parts = items(w, m, "parts")
                    .iter()
                    .map(|p| (text_of(w, p, "kind"), text_of(w, p, "body")))
                    .collect();
                (author_of(w, m), parts)
            })
            .collect()
    }

    fn state(n: &UiNode) -> String {
        text_prop(n, "state")
    }

    fn embeds(tree: &UiNode) -> Vec<&UiNode> {
        of_kind(tree, "embed")
    }

    /// The authors of a transcript's messages, as its items name them for the list to draw.
    fn authors_of(tree: &UiNode) -> Vec<Actor> {
        of_kind(tree, "ui.ListItem")
            .into_iter()
            .filter_map(|item| match item.props.get("author") {
                Some(Value::Actor(who)) => Some(who.clone()),
                _ => None,
            })
            .collect()
    }

    /// The resource of the list item whose row has this title: what activating the row opens.
    fn item_titled(tree: &UiNode, title: &str) -> ResourceRef {
        of_kind(tree, "ui.ListItem")
            .into_iter()
            .find(|item| {
                of_kind(item, "ui.ListRow")
                    .iter()
                    .any(|r| text_prop(r, "title") == title)
            })
            .and_then(|item| match item.props.get("item") {
                Some(Value::Ref(r)) => Some(ResourceRef::clone(&r.target)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no item `{title}` in\n{}", dump(tree)))
    }

    fn row_titles(tree: &UiNode) -> Vec<String> {
        of_kind(tree, "ui.ListRow")
            .into_iter()
            .map(|row| text_prop(row, "title"))
            .collect()
    }

    /// The tree a window holds its items as, in its sidebar: the shelf of the ones a filter
    /// names, when it stands, is a tree of its own before the items' own.
    fn the_tree(view: &ViewInstance) -> &UiNode {
        of_kind(view.tree(), "ui.TreeView")
            .last()
            .copied()
            .unwrap_or_else(|| panic!("no tree in\n{}", dump(view.tree())))
    }

    /// The row of a tree that says `label`, with the key it reports its events by and the
    /// resource it stands for.
    fn tree_item_labelled(tree: &UiNode, label: &str) -> (String, ResourceRef) {
        let node = of_kind(tree, "ui.TreeViewNode")
            .into_iter()
            .find(|node| text_prop(node, "label") == label)
            .unwrap_or_else(|| panic!("no tree row `{label}` in\n{}", dump(tree)));
        let Some(Value::Ref(item)) = node.props.get("item") else {
            panic!("a tree row stands for its resource: {node:?}");
        };
        (node.key.clone(), ResourceRef::clone(&item.target))
    }

    /// The note a window shows beside its tree: the one its page's title field edits.
    fn opened_note(view: &ViewInstance) -> ResourceRef {
        let page = content(view.tree());
        let field = of_kind(page, "ui.TextInput")
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("no page in\n{}", dump(view.tree())));
        match field
            .binding
            .as_ref()
            .and_then(tilolang_runtime::Binding::field)
        {
            Some((note, _)) => note.clone(),
            None => panic!("the page edits the note it shows: {field:?}"),
        }
    }

    /// The node of `kind` whose `prop` is `value`.
    fn node_with<'a>(tree: &'a UiNode, kind: &str, prop: &str, value: &str) -> &'a UiNode {
        of_kind(tree, kind)
            .into_iter()
            .find(|node| node.props.get(prop) == Some(&Value::text(value)))
            .unwrap_or_else(|| panic!("no {kind} with {prop} {value} in\n{}", dump(tree)))
    }

    /// What the content column of a window's shell holds.
    fn content(tree: &UiNode) -> &UiNode {
        tree.children
            .iter()
            .find(|child| {
                child.kind == "part" && child.props.get("name") == Some(&Value::text("content"))
            })
            .unwrap_or_else(|| panic!("no content in\n{}", dump(tree)))
    }

    /// Choose the place `name` of a window's filter, in its sidebar.
    /// The keys of the controls a letter's editor takes text in, in the order it draws them:
    /// its one-line fields and the block editor its body is.
    fn letter_fields(view: &ViewInstance) -> Vec<String> {
        let tree = view.tree();
        let fields = of_kind(tree, "ui.TextInput")
            .into_iter()
            .chain(of_kind(tree, "ui.BlockEditor"));
        fields.map(|field| field.key.clone()).collect()
    }

    fn choose(view: &ViewInstance, name: &str) {
        let place = node_with(view.tree(), "ui.NavItem", "key", name)
            .key
            .clone();
        view.fire(&place, "select").unwrap();
    }

    fn button_labelled<'a>(tree: &'a UiNode, label: &str) -> &'a UiNode {
        of_kind(tree, "ui.Button")
            .into_iter()
            .find(|b| b.props.get("label") == Some(&Value::text(label)))
            .unwrap_or_else(|| panic!("no button `{label}` in\n{}", dump(tree)))
    }

    /// The call the dispatch was asked about, when a press or a block asked.
    fn asked(out: InvokeOutcome) -> String {
        match out {
            InvokeOutcome::Asked(call) => call,
            other => panic!("expected an ask, got {other:?}"),
        }
    }

    // ----- the apps compile -----------------------------------------------------------------

    // ----- chat -------------------------------------------------------------------------------

    tilo_test_env::scenario! {
        fn a_chat_block_that_fails_or_asks_is_shown_in_the_thread;

        phase a_block_that_does_not_compile_renders_its_diagnostics_and_the_chat_goes_on;
        {
            let apps = apps();
            let w = world(&apps, &ResourceStore::in_memory());
            let (_, conv) = start_chat(&w, &apps);
            post(&w, &apps, &conv, &agent("helper"), "see", "tasks.nothing(1)");
            post(&w, &apps, &conv, &person("ada"), "still here", "");
            let view = w.view(&apps.chat, "thread", vec![res(&conv)]);
            let found = embeds(view.tree());
            assert_eq!(state(found[0]), "error", "{}", dump(view.tree()));
            let error = of_kind(found[0], "error")[0];
            assert!(!error.children.is_empty());
            let first = text_prop(&error.children[0], "value");
            assert!(
                first.contains("E0"),
                "the diagnostic keeps its code: {first}"
            );
            assert_eq!(authors_of(view.tree()), [agent("helper"), person("ada")]);
        }

        phase a_block_proposing_letters_send_shows_its_view_and_approving_it_delivers_the_letter;
        {
            let apps = apps();
            let w = world(&apps, &ResourceStore::in_memory());
            let (_, conv) = start_chat(&w, &apps);
            let letters = w.create("Letters");
            let draft = returned_ref(w.call(&apps.letters, "new_draft", vec![res(&letters)]));
            let mut editor = w.view(&apps.letters, "editor", vec![res(&draft)]);
            let inputs = letter_fields(&editor);
            for (key, text) in inputs
                .iter()
                .zip(["bo@example.org", "Plans", "See you at nine."])
            {
                assert_eq!(
                    editor.edit(key, &Value::text(text)).unwrap(),
                    EditOutcome::Applied
                );
            }
            editor.poll_patches().unwrap();

            // The letter's own Send, behind the "…" beside its title, asks when an agent at the
            // editor presses it: an outside effect anyone but the person makes asks them.
            let theirs = w
                .rt
                .open_view(
                    &agent("helper"),
                    &apps.letters.view("editor"),
                    vec![res(&draft)],
                )
                .unwrap();
            let own = node_with(theirs.tree(), "ui.MenuItem", "label", "Send")
                .key
                .clone();
            asked(theirs.fire(&own, "choose").unwrap());
            assert_eq!(
                w.dispatch.asked().0,
                apps.letters.action("send"),
                "the letter's own Send asks through the dispatch"
            );
            assert_eq!(
                w.rt.read(&draft, "sent").unwrap(),
                Value::Bool(false),
                "nothing went before the person said so"
            );

            let src = format!("suggest letters.send(@letters.Draft:{})", draft.id_string());
            post(&w, &apps, &conv, &agent("helper"), "Shall I send it?", &src);
            let mut view = w.view(&apps.chat, "thread", vec![res(&conv)]);
            let found = embeds(view.tree());
            assert_eq!(state(found[0]), "invocation", "{}", dump(view.tree()));
            let inv = of_kind(found[0], "invocation")[0];
            let Some(Value::Ref(card)) = inv.props.get("invocation") else {
                panic!("the card names its invocation resource: {}", dump(inv));
            };
            let record = w.rt.read_invocation(&card.target).unwrap();
            assert_eq!(text_prop(inv, "state"), "asked");
            assert_eq!(text_prop(inv, "action"), "send");
            assert_eq!(text_prop(inv, "app"), "test.letters");
            // The suggestion is the call itself, asking the person through the dispatch, which
            // keeps it as its asked record: the card's record names that call.
            let calls = w.dispatch.len();
            assert_eq!(record.run, format!("call-{calls}"));
            let (action, args) = w.dispatch.asked();
            assert_eq!(action, apps.letters.action("send"));
            assert!(w.rt.pending_effects().is_empty(), "asking sends nothing");

            // A re-render shows the same suggestion rather than asking again.
            post(&w, &apps, &conv, &person("ada"), "Looks right", "");
            assert!(view.is_stale(), "a new message re-renders the thread");
            view.poll_patches().unwrap();
            assert_eq!(w.dispatch.len(), calls, "drawing it asks nothing");
            assert_eq!(text_prop(of_kind(view.tree(), "invocation")[0], "state"), "asked");

            // The person approves it on the system's confirm: the dispatch hands the call back
            // for the agent that made it, and its answer comes back to the call.
            let ran = w
                .rt
                .invoke_approved_through(&agent("helper"), None, (action.as_str(), args), None)
                .unwrap();
            assert!(matches!(ran, InvokeOutcome::Done(_)), "{ran:?}");
            w.rt.call_answered(&record.run, std::slice::from_ref(&draft), "done").unwrap();
            assert!(
                view.is_stale(),
                "the invocation resource changed, so the message refreshes"
            );
            view.poll_patches().unwrap();
            assert_eq!(
                text_prop(of_kind(view.tree(), "invocation")[0], "state"),
                "done"
            );

            let pending = w.rt.pending_effects();
            assert_eq!(pending.len(), 1);
            assert_eq!(pending[0].capability, "post");
            assert_eq!(
                pending[0].payload,
                json!(["bo@example.org", "Plans", "See you at nine."])
            );
            assert_eq!(w.rt.read(&draft, "sent").unwrap(), Value::Bool(true));
            // Marked as being handed over, then handed over.
            assert_eq!(w.rt.settle().unwrap().marked, 1);
            assert_eq!(w.rt.settle().unwrap().delivered, 1);
            assert_eq!(
                w.sink.delivered(),
                vec![(
                    "post".to_owned(),
                    json!(["bo@example.org", "Plans", "See you at nine."])
                )]
            );
            view.poll_patches().unwrap();
            assert!(w.rt.pending_effects().is_empty());
        }
    }

    fn adds(w: &World, apps: &Apps, list: &ResourceRef) -> usize {
        w.rt.history(&list.doc)
            .unwrap()
            .iter()
            .filter(|n| n.action == apps.todo.action("new_task"))
            .count()
    }

    // ----- windows: open(r), view state ------------------------------------------

    // USER REQUIREMENT (2026-10-20): "notes = a notebook list view (`root Notebook`, rows that
    // `open(n)`) plus a `default view note_editor for Note`; no `open` field in Notebook
    // anymore". The notebook's window is a tree of its notes with the chosen one beside it, and
    // a note still has a window of its own (`note_editor`) wherever one is opened on its own.
    // View state is how one person's window shows its resource (workspace-model.md, "The
    // pieces"): two people with the same window open each read it where they left it — the note
    // one of them brought forward stands forward for them alone.
    tilo_test_env::scenario! {
        fn a_window_opens_on_the_view_state_its_app_chose;

        phase a_lists_filter_is_view_state_and_changes_nothing_in_the_list;
        {
            let apps = apps();
            let w = world(&apps, &ResourceStore::in_memory());
            let list = w.rt.create_root("Tasks").unwrap();
            for (t, done) in [("milk", true), ("eggs", false)] {
                let item = returned_ref(w.call(
                    &apps.todo,
                    "new_task",
                    vec![
                        res(&list),
                        Value::none(),
                        Value::none(),
                        Value::none(),
                        Value::none(),
                        Value::none(),
                        Value::text(t),
                    ],
                ));
                if done {
                    w.call(&apps.todo, "check", vec![res(&item)]);
                }
            }
            let mut v = w.view(&apps.todo, "home", vec![res(&list)]);
            // Neither task is due today. The empty day previews only the open task in Inbox.
            let today = v.tree();
            let nav = of_kind(today, "ui.NavList");
            assert_eq!(nav.len(), 1);
            assert_eq!(text_prop(nav[0], "selected"), "today");
            let empty = of_kind(today, "ui.EmptyState");
            assert_eq!(empty.len(), 1);
            assert_eq!(text_prop(empty[0], "title"), "Nothing planned for today");
            assert!(of_kind(today, "ui.ListItem").is_empty(), "no tasks due today");

            let cards = of_kind(today, "ui.Card");
            assert_eq!(cards.len(), 1);
            assert_eq!(text_prop(cards[0], "title"), "Inbox");
            assert_eq!(row_titles(cards[0]), ["eggs"]);
            assert_eq!(of_kind(today, "ui.ListRow").len(), 1, "only the preview has a row");

            choose(&v, "inbox");
            v.poll_patches().unwrap();
            assert_eq!(row_titles(v.tree()), ["eggs"]);
            let before = w.rt.history(&list.doc).unwrap().len();
            choose(&v, "done");
            v.poll_patches().unwrap();
            assert_eq!(row_titles(v.tree()), ["milk"]);
            let tree = v.tree();
            assert_eq!(
                text_prop(of_kind(tree, "ui.NavList")[0], "selected"),
                "done"
            );
            let count = |key: &str| {
                node_with(tree, "ui.NavItem", "key", key)
                    .props
                    .get("count")
                    .cloned()
            };
            // What each counted place holds: the task done with is open in neither of them, and
            // Done says nothing about a count.
            assert_eq!(count("inbox"), Some(Value::Int(1)), "the unsorted task");
            assert_eq!(
                count("today"),
                None,
                "nothing is due today, so its badge says nothing"
            );
            assert_eq!(count("done"), None, "Done shows no count");

            assert_eq!(
                w.rt.history(&list.doc).unwrap().len(),
                before,
                "view state is no change to the list"
            );
        }

        phase a_shell_opens_on_its_drafts_as_the_app_chose;
        {
            let apps = apps();
            let w = world(&apps, &ResourceStore::in_memory());
            let letters = w.create("Letters");
            let v = w.view(&apps.letters, "letters", vec![res(&letters)]);
            let tree = v.tree();
            assert_eq!(
                text_prop(of_kind(tree, "ui.NavList")[0], "selected"),
                "is:drafts"
            );
            let keys: Vec<String> = of_kind(tree, "ui.NavItem")
                .iter()
                .map(|item| text_prop(item, "key"))
                .collect();
            assert_eq!(keys, ["all", "is:drafts", "is:sent"]);
            assert_eq!(
                text_prop(node_with(tree, "ui.NavItem", "key", "all"), "label"),
                "All letters",
                "the app names the place of every letter"
            );
        }
    }

    // ----- views ------------------------------------------------------------------------------

    /// The view the recorded model answers "what's left for the release?" with in the agent's
    /// end-to-end check.
    fn release_view() -> String {
        let script: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../scripts/headless-examples/agent-tilolang/release.json"
        ))
        .unwrap();
        script["turns"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|turn| turn["blocks"].as_array().unwrap())
            .find_map(|block| block["input"]["view"]["source"].as_str())
            .expect("the script answers with a view")
            .to_owned()
    }

    // ----- today ------------------------------------------------------------------------------

    struct Morning {
        w: World,
        today: ResourceRef,
        list: ResourceRef,
        notebook: ResourceRef,
        chat: ResourceRef,
    }

    fn morning(apps: &Apps) -> Morning {
        let w = world(apps, &ResourceStore::in_memory());
        // Today reads the other apps' roots: the workspace's one of each.
        let today = w.create("Today");
        let notebook = w.rt.create_root("Notebook").unwrap();
        let list = w.rt.create_root("Tasks").unwrap();
        let chat = w.rt.create_root("Conversations").unwrap();
        Morning {
            w,
            today,
            list,
            notebook,
            chat,
        }
    }

    fn add_todo(m: &Morning, apps: &Apps, title: &str, done: bool) {
        let item = returned_ref(m.w.call(
            &apps.todo,
            "new_task",
            vec![
                res(&m.list),
                Value::none(),
                Value::none(),
                Value::none(),
                Value::none(),
                Value::none(),
                Value::text(title),
            ],
        ));
        if done {
            m.w.call(&apps.todo, "check", vec![res(&item)]);
        }
    }

    /// The number a card's count pill says, when it has one.
    fn count_of(card: &UiNode) -> Option<i64> {
        match card.props.get("count") {
            None | Some(Value::Opt(None)) => None,
            Some(Value::Opt(Some(held))) => match &**held {
                Value::Int(n) => Some(*n),
                other => panic!("a card's count is a number, not {other:?}"),
            },
            Some(Value::Int(n)) => Some(*n),
            other => panic!("a card's count is a number, not {other:?}"),
        }
    }

    /// Writes into a conversation of Chat as `who`.
    fn say(w: &World, apps: &Apps, conv: &ResourceRef, who: &Actor, text: &str) {
        use tilolang_runtime::rich::RichValue;
        let id = apps.channels.action("send");
        w.rt.invoke_action(
            who,
            (
                id.as_str(),
                vec![
                    res(conv),
                    Value::Rich(RichValue::from_text(text)),
                    Value::none(),
                ],
            ),
        )
        .unwrap();
    }

    #[test]
    fn today_opens_the_collection_each_card_previews() {
        let apps = apps();
        let m = morning(&apps);
        let note = returned_ref(m.w.call(
            &apps.notes,
            "new_note",
            vec![res(&m.notebook), Value::text("Saturday")],
        ));
        m.w.call(&apps.notes, "pin", vec![res(&note)]);
        for i in 0..6 {
            let channel = returned_ref(m.w.call(
                &apps.channels,
                "new_channel",
                vec![res(&m.chat), Value::text(format!("team-{i}"))],
            ));
            say(
                &m.w,
                &apps,
                &channel,
                &person("bo"),
                "Review the new layout",
            );
        }
        let mut view = m.w.view(&apps.today, "today", vec![res(&m.today)]);
        let cards = of_kind(view.tree(), "ui.Card");
        assert_eq!(cards.len(), 3);
        assert_eq!(row_titles(cards[1]), ["Saturday"]);
        assert_eq!(count_of(cards[2]), Some(6));
        assert!(dump(cards[2]).contains("Review the new layout"));
        let show_all = node_with(cards[2], "ui.Button", "label", "Show all 6");
        let unread = Some(apps.channels.view("unread"));
        for (key, event, expected, destination) in [
            (cards[0].key.clone(), "activate", &m.list, None),
            (
                cards[1].key.clone(),
                "activate",
                &m.notebook,
                Some(apps.notes.view("pinned_notes")),
            ),
            (cards[2].key.clone(), "activate", &m.chat, unread.clone()),
            (show_all.key.clone(), "press", &m.chat, unread),
        ] {
            view.fire(&key, event).unwrap();
            let events = view.poll_events();
            assert!(
                matches!(events.as_slice(),
                    [ViewEvent::Open { target, view, .. }] if target == expected && *view == destination
                ),
                "{events:?}"
            );
        }
        m.w.call(&apps.notes, "archive", vec![res(&note)]);
        view.poll_patches().unwrap();
        assert!(row_titles(of_kind(view.tree(), "ui.Card")[1]).is_empty());
        m.w.call(&apps.notes, "archive", vec![res(&note)]);
        view.poll_patches().unwrap();
        assert_eq!(row_titles(of_kind(view.tree(), "ui.Card")[1]), ["Saturday"]);
    }

    tilo_test_env::scenario! {
        fn the_morning_board_finds_the_unread_and_cleans_up_when_trusted;

        phase a_card_finds_the_conversations_with_something_unread;
        // Chat's Unread place on Today's page: the conversations with something the person looking
        // has not read, and no others. A category and a channel with nothing new never need her.
        {
            let apps = apps();
            let m = morning(&apps);
            // bo writes in `design`; `general` stays caught up and a category never needs her, so
            // the card shows the one conversation with something to read.
            let design = returned_ref(m.w.call(
                &apps.channels,
                "new_channel",
                vec![res(&m.chat), Value::text("design")],
            ));
            m.w.call(
                &apps.channels,
                "new_channel",
                vec![res(&m.chat), Value::text("general")],
            );
            m.w.call(
                &apps.channels,
                "new_category",
                vec![res(&m.chat), Value::text("Team")],
            );
            say(&m.w, &apps, &design, &person("bo"), "the plan is up");
            let view = m.w.view(&apps.today, "today", vec![res(&m.today)]);
            let tree = view.tree();
            let cards = of_kind(tree, "ui.Card");
            assert_eq!(
                count_of(cards[2]),
                Some(1),
                "the chat card counts the conversations with something to read: {}",
                dump(tree)
            );
            let rows = of_kind(cards[2], "ui.ListRow");
            assert_eq!(rows.len(), 1, "{}", dump(tree));
            assert_eq!(
                text_prop(rows[0], "title"),
                "design",
                "the row names the channel once, the icon says it is one: {}",
                dump(tree)
            );
        }

        phase a_trusted_board_runs_the_cleanup_without_asking;
        {
            let apps = apps();
            let m = morning(&apps);
            add_todo(&m, &apps, "a", true);
            m.w.auth.trust(m.w.id_of(&apps.today));
            let cleanup = apps.today.action("morning_cleanup");
            let out =
                m.w.rt
                    .invoke_action(&me(), (cleanup, vec![res(&m.list), res(&m.notebook)]))
                    .unwrap();
            assert_eq!(out, InvokeOutcome::Done(Value::Int(1)));
            assert!(items(&m.w, &m.list, "items").is_empty());
        }
    }

    // ----- every app at every width -------------------------------------------------------------

    fn at(v: &mut ViewInstance, width: f64) -> UiNode {
        v.set_space("", Space::from_rem(width, 40.0));
        v.poll_patches().unwrap();
        v.tree().clone()
    }

    const COMPACT: f64 = 24.0;
    const WIDE: f64 = 90.0;

    /// Whether the control's flag `name` is on: a view sets it `true`, and what an action's own
    /// state gives the tree arrives as the number its offer carries.
    fn on(node: &UiNode, name: &str) -> bool {
        match node.props.get(name) {
            Some(Value::Bool(on)) => *on,
            Some(Value::Int(on)) => *on != 0,
            _ => false,
        }
    }

    /// The names people go by, as the workspace's host gives them.
    struct Names;
    impl tilolang_runtime::NameHost for Names {
        fn name(&self, who: &Actor) -> Option<String> {
            Some(match who.id() {
                "bo" => "Bo".to_owned(),
                "me" => "Me".to_owned(),
                other => other.to_owned(),
            })
        }
    }

    /// The row the window's header offers for the action named `label`.
    fn header_row<'a>(tree: &'a UiNode, label: &str) -> &'a UiNode {
        of_kind(tree, "ui.Button")
            .into_iter()
            .find(|b| matches!(b.props.get("label"), Some(Value::Text(l)) if l.starts_with(label)))
            .unwrap_or_else(|| panic!("no header row `{label}` in\n{}", dump(tree)))
    }

    tilo_test_env::scenario! {
        fn e2e_apps_1;


        phase two_chat_replicas_posting_concurrently_converge_in_order_with_authors;
        {
            let apps = apps();
            let (a, b) = (Peer::new(), Peer::new());
            let (wa, wb) = (world(&apps, &a), world(&apps, &b));
            let (_, conv) = start_chat(&wa, &apps);
            sync(&a, &b).unwrap();

            post(&wa, &apps, &conv, &person("ada"), "first", "");
            post(&wa, &apps, &conv, &agent("helper"), "second", "1 + 2");
            post(&wb, &apps, &conv, &person("bo"), "concurrent", "");
            sync(&a, &b).unwrap();

            let (ta, tb) = (thread(&wa, &conv), thread(&wb, &conv));
            assert_eq!(ta, tb, "both replicas read the same thread");
            assert_eq!(ta.len(), 3);
            let authors: Vec<&Actor> = ta.iter().map(|(a, _)| a).collect();
            let at = |who: Actor| authors.iter().position(|a| **a == who).unwrap();
            assert!(
                at(person("ada")) < at(agent("helper")),
                "one replica's posts keep their order: {authors:?}"
            );
            assert!(authors.contains(&&person("bo")));
            let helper = &ta[at(agent("helper"))].1;
            assert_eq!(
                helper,
                &[
                    ("text".to_owned(), "second".to_owned()),
                    ("block".to_owned(), "1 + 2".to_owned())
                ],
                "a message keeps its parts, in order"
            );

            let view = wb.view(&apps.chat, "thread", vec![res(&conv)]);
            assert_eq!(
                authors_of(view.tree()).iter().collect::<Vec<_>>(),
                authors,
                "the view shows the messages in the converged order, with their authors"
            );
        }

        phase typing_in_the_composer_and_sending_posts_a_message_and_clears_the_entry;
        {
            let apps = apps();
            let w = world(&apps, &ResourceStore::in_memory());
            let (_, conv) = start_chat(&w, &apps);
            let mut view = w.view(&apps.chat, "thread", vec![res(&conv)]);
            let inputs = of_kind(view.tree(), "ui.TextInput");
            assert_eq!(
                inputs.len(),
                1,
                "the title is the header's; the one entry is the composer"
            );
            let draft = inputs[0].key.clone();
            assert_eq!(
                view.edit(&draft, &Value::text("hello")).unwrap(),
                EditOutcome::Applied
            );
            // The draft is the person's own state; the Send it shows carries what they typed.
            view.poll_patches().unwrap();
            let send = button_labelled(view.tree(), "Send").key.clone();
            assert!(matches!(view.press(&send).unwrap(), InvokeOutcome::Done(_)));
            assert_eq!(thread(&w, &conv).len(), 1);
            view.poll_patches().unwrap();
            assert_eq!(
                view.bound_value(&draft),
                Some(Value::text("")),
                "the entry is cleared once the message went"
            );
            assert_eq!(
                authors_of(view.tree()),
                [person("me")],
                "the composer posts as whoever is looking, as the runtime knows them"
            );
        }

        phase a_press_right_after_a_keystroke_sends_the_keystroke_too;
        {
            let apps = apps();
            let w = world(&apps, &ResourceStore::in_memory());
            let (_, conv) = start_chat(&w, &apps);
            let mut view = w.view(&apps.chat, "thread", vec![res(&conv)]);
            let draft = of_kind(view.tree(), "ui.TextInput")[0].key.clone();
            let send = button_labelled(view.tree(), "Send").key.clone();
            view.edit(&draft, &Value::text("on my wa")).unwrap();
            view.poll_patches().unwrap();
            // The last keystroke and the press arrive together: the view has not drawn since.
            view.edit(&draft, &Value::text("on my way")).unwrap();
            assert!(matches!(view.press(&send).unwrap(), InvokeOutcome::Done(_)));
            assert_eq!(
                thread(&w, &conv)
                    .last()
                    .map(|(_, parts)| parts[0].1.clone()),
                Some("on my way".to_owned()),
                "the action reads the draft when it is pressed"
            );
            view.poll_patches().unwrap();
            assert_eq!(view.bound_value(&draft), Some(Value::text("")));
        }

        phase an_agents_block_that_is_a_notes_view_renders_that_view_inline_and_stays_live;
        {
            let apps = apps();
            let w = world(&apps, &ResourceStore::in_memory());
            let (_, conv) = start_chat(&w, &apps);
            let notebook = w.create("Notebook");
            let note = returned_ref(w.call(&apps.notes, "new_note", vec![res(&notebook)]));
            w.call(
                &apps.notes,
                "retitle",
                vec![res(&note), Value::text("Groceries")],
            );
            let src = format!("notes.note_editor(@notes.Note:{})", note.id_string());
            post(
                &w,
                &apps,
                &conv,
                &agent("helper"),
                "Here is your note",
                &src,
            );

            let mut view = w.view(&apps.chat, "thread", vec![res(&conv)]);
            let found = embeds(view.tree());
            assert_eq!(found.len(), 1, "{}", dump(view.tree()));
            assert_eq!(state(found[0]), "view", "{}", dump(view.tree()));
            let title = of_kind(found[0], "ui.TextInput")[0];
            let binding = title.binding.clone().expect("the title input is bound");
            assert_eq!(
                binding.field(),
                Some((&note, &field_id(&apps.notes, "Note", "title"))),
                "the first input edits the note's title"
            );
            assert_eq!(
                &binding.author,
                w.id_of(&apps.notes),
                "the nested view is the notes package's code, not the agent's"
            );
            // A new note's title starts empty: what its type calls it while untitled is only what
            // the field prompts with.
            assert_eq!(text_prop(title, "placeholder"), "Untitled");

            let key = title.key.clone();
            assert_eq!(
                view.edit(&key, &Value::text("Shopping")).unwrap(),
                EditOutcome::Applied,
                "the notes view's own input edits even inside an agent's message"
            );
            assert_eq!(w.rt.read(&note, "title").unwrap(), Value::text("Shopping"));
            view.poll_patches().unwrap();
            assert_eq!(
                view.bound_value(&of_kind(embeds(view.tree())[0], "ui.TextInput")[0].key),
                Some(Value::text("Shopping"))
            );
        }

        phase a_block_that_is_a_value_renders_through_the_default_view;
        {
            let apps = apps();
            let w = world(&apps, &ResourceStore::in_memory());
            let (_, conv) = start_chat(&w, &apps);
            let list = w.rt.create_root("Tasks").unwrap();
            let project = returned_ref(w.call(&apps.todo, "new_project", vec![res(&list)]));
            w.call(
                &apps.todo,
                "rename",
                vec![res(&project), Value::text("Groceries")],
            );
            post(&w, &apps, &conv, &agent("helper"), "", "1 + 2");
            post(
                &w,
                &apps,
                &conv,
                &agent("helper"),
                "",
                &format!("@tasks.Project:{}", project.id_string()),
            );
            let view = w.view(&apps.chat, "thread", vec![res(&conv)]);
            let found = embeds(view.tree());
            assert_eq!(
                found.iter().map(|e| state(e)).collect::<Vec<_>>(),
                ["data", "data"]
            );
            assert_eq!(text_prop(of_kind(found[0], "ui.Text")[0], "value"), "3");
            assert_eq!(
                text_prop(of_kind(found[1], "ui.Text")[0], "value"),
                "Groceries"
            );
        }


        phase declining_a_suggested_block_shows_declined_and_sends_nothing;
        {
            let apps = apps();
            let w = world(&apps, &ResourceStore::in_memory());
            let (_, conv) = start_chat(&w, &apps);
            let letters = w.create("Letters");
            let draft = returned_ref(w.call(&apps.letters, "new_draft", vec![res(&letters)]));
            let src = format!("suggest letters.send(@letters.Draft:{})", draft.id_string());
            let message = post(&w, &apps, &conv, &agent("helper"), "", &src);
            let mut view = w.view(&apps.chat, "thread", vec![res(&conv)]);
            let record = w.rt.read_invocation(&invocation_of(&w, &apps, &message)).unwrap();
            // The person declines it on the system's confirm: its call is refused, and the card
            // says so.
            w.rt.call_answered(&record.run, std::slice::from_ref(&draft), "declined").unwrap();
            view.poll_patches().unwrap();
            assert_eq!(
                text_prop(of_kind(view.tree(), "invocation")[0], "state"),
                "declined"
            );
            assert!(w.rt.pending_effects().is_empty());
        }

        phase a_strangers_block_asks_for_a_foreign_action_that_the_apps_own_view_may_run;
        {
            let apps = apps();
            let w = world(&apps, &ResourceStore::in_memory());
            let (_, conv) = start_chat(&w, &apps);
            let list = w.rt.create_root("Tasks").unwrap();
            let first = returned_ref(w.call(
                &apps.todo,
                "new_task",
                vec![
                    res(&list),
                    Value::none(),
                    Value::none(),
                    Value::none(),
                    Value::none(),
                    Value::none(),
                    Value::text("milk"),
                ],
            ));
            let second = returned_ref(w.call(
                &apps.todo,
                "new_task",
                vec![
                    res(&list),
                    Value::none(),
                    Value::none(),
                    Value::none(),
                    Value::none(),
                    Value::none(),
                    Value::text("eggs"),
                ],
            ));
            let remove = |item: &ResourceRef| {
                format!(
                    "button(\"Remove\", on: tasks.remove(@tasks.Task:{}))",
                    item.id_string()
                )
            };
            post(&w, &apps, &conv, &person("stranger"), "", &remove(&first));
            let chat_view = w.view(&apps.chat, "thread", vec![res(&conv)]);
            let found = embeds(chat_view.tree());
            assert_eq!(state(found[0]), "view");
            let button = of_kind(found[0], "ui.Button")[0].key.clone();
            asked(chat_view.press(&button).unwrap());
            assert_eq!(w.dispatch.asked().0, apps.todo.action("remove"));
            let tilolang_runtime::delegate::Invocation::Action { author, asks, .. } =
                w.dispatch.waiting()
            else {
                panic!("the ask is an action");
            };
            assert!(asks);
            assert_eq!(
                author,
                Some(ModuleHash::written_by(&person("stranger"))),
                "the dispatch names the actor who wrote the block"
            );
            assert_eq!(items(&w, &list, "items").len(), 2, "asking changed nothing");

            // The same action from the todo app's own surface (a row's menu, which the platform
            // applies as the person) runs without asking.
            let out = w.call(&apps.todo, "remove", vec![res(&first)]);
            assert!(matches!(out, InvokeOutcome::Done(_)), "{out:?}");
            assert_eq!(items(&w, &list, "items"), vec![second.clone()]);

            // Trusting the actor covers every block it writes, from the next one on.
            w.auth.trust_actor(&person("stranger"));
            let third = returned_ref(w.call(
                &apps.todo,
                "new_task",
                vec![
                    res(&list),
                    Value::none(),
                    Value::none(),
                    Value::none(),
                    Value::none(),
                    Value::none(),
                    Value::text("bread"),
                ],
            ));
            post(&w, &apps, &conv, &person("stranger"), "", &remove(&third));
            let chat_view = w.view(&apps.chat, "thread", vec![res(&conv)]);
            let found = embeds(chat_view.tree());
            let button = of_kind(found[1], "ui.Button")[0].key.clone();
            assert!(matches!(
                chat_view.press(&button).unwrap(),
                InvokeOutcome::Done(_)
            ));
            assert_eq!(items(&w, &list, "items"), vec![second]);
            w.auth.revoke_actor(&person("stranger"));
        }

        phase a_trusted_agents_action_block_runs_when_posted_and_never_again_on_render;
        {
            let apps = apps();
            let (a, b) = (Peer::new(), Peer::new());
            let (wa, wb) = (world(&apps, &a), world(&apps, &b));
            let (_, conv) = start_chat(&wa, &apps);
            let list = wa.rt.create_root("Tasks").unwrap();
            wa.auth.trust_actor(&agent("helper"));
            let src = format!(
                "tasks.new_task(@tasks.Tasks:{}, title: \"bread\")",
                list.id_string()
            );
            let message = post(&wa, &apps, &conv, &agent("helper"), "", &src);

            assert_eq!(
                items(&wa, &list, "items").len(),
                1,
                "it ran when the message was posted, before anything rendered it"
            );
            let record = wa
                .rt
                .read_invocation(&invocation_of(&wa, &apps, &message))
                .unwrap();
            assert_eq!(record.state, "done");
            assert_eq!(record.name, "new_task");
            assert_eq!(record.author, agent("helper"));

            let card_state = |w: &World| {
                let view = w.view(&apps.chat, "thread", vec![res(&conv)]);
                text_prop(of_kind(view.tree(), "invocation")[0], "state")
            };
            let mut view = wa.view(&apps.chat, "thread", vec![res(&conv)]);
            for width in [20.0, 90.0, 20.0] {
                view.set_space("", Space::from_rem(width, 40.0));
                view.poll_patches().unwrap();
            }
            assert_eq!(card_state(&wa), "done");

            // A restart: a new runtime over the same documents.
            let restarted = world(&apps, &a);
            assert_eq!(card_state(&restarted), "done");

            // Another replica renders what the first one recorded.
            sync(&a, &b).unwrap();
            assert_eq!(card_state(&wb), "done");
            assert_eq!(items(&wb, &list, "items").len(), 1);
        }

        phase a_caller_cannot_post_as_an_agent_so_it_cannot_borrow_the_agents_authority;
        {
            let apps = apps();
            let w = world(&apps, &ResourceStore::in_memory());
            let (_, conv) = start_chat(&w, &apps);
            let list = w.rt.create_root("Tasks").unwrap();
            w.auth.trust_actor(&agent("helper"));
            let src = format!(
                "tasks.new_task(@tasks.Tasks:{}, title: \"spam\")",
                list.id_string()
            );

            let mallory = person("mallory");
            let message = post(&w, &apps, &conv, &person("mallory"), "", &src);
            assert_eq!(author_of(&w, &message), person("mallory"));
            let record =
                w.rt.read_invocation(&invocation_of(&w, &apps, &message))
                    .unwrap();
            assert_eq!(record.author, mallory);
            assert_eq!(record.state, "asked", "her code has no grants");
            assert!(items(&w, &list, "items").is_empty());

            // The action has no author to fill in, and an actor is not something a caller
            // can pass in place of text either.
            let id = apps.chat.action("post");
            let forged = Value::Actor(agent("helper"));
            let attempts = [
                vec![
                    res(&conv),
                    forged.clone(),
                    Value::text(""),
                    Value::text(&src),
                ],
                vec![res(&conv), forged, Value::text(&src)],
            ];
            for args in attempts {
                let err =
                    w.rt.invoke_action(&mallory, (id.as_str(), args))
                        .unwrap_err();
                assert!(matches!(err, RuntimeError::BadArgs(_)), "{err}");
            }
            assert_eq!(thread(&w, &conv).len(), 1, "no forged message was posted");

            // The agent's own post carries the agent's authority.
            let real = post(&w, &apps, &conv, &agent("helper"), "", &src);
            assert_eq!(
                w.rt.read_invocation(&invocation_of(&w, &apps, &real))
                    .unwrap()
                    .state,
                "done"
            );
            assert_eq!(items(&w, &list, "items").len(), 1);
        }
    }

    tilo_test_env::scenario! {
        fn e2e_apps_2;

        phase a_suggestion_approved_on_another_device_runs_there_once_and_both_show_done;
        {
            let apps = apps();
            let (a, b) = (Peer::new(), Peer::new());
            let (wa, wb) = (world(&apps, &a), world(&apps, &b));
            let (_, conv) = start_chat(&wa, &apps);
            let letters = wa.create("Letters");
            let draft = returned_ref(wa.call(&apps.letters, "new_draft", vec![res(&letters)]));
            let editor = wa.view(&apps.letters, "editor", vec![res(&draft)]);
            let inputs = letter_fields(&editor);
            for (key, text) in inputs.iter().zip(["bo@example.org", "Plans", "Nine."]) {
                editor.edit(key, &Value::text(text)).unwrap();
            }
            let src = format!("suggest letters.send(@letters.Draft:{})", draft.id_string());
            let message = post(&wa, &apps, &conv, &agent("helper"), "Shall I?", &src);
            let record = invocation_of(&wa, &apps, &message);
            let call = wa.rt.read_invocation(&record).unwrap().run;
            let (action, args) = wa.dispatch.asked();
            let mut view_a = wa.view(&apps.chat, "thread", vec![res(&conv)]);
            sync(&a, &b).unwrap();
            assert_eq!(wb.rt.read_invocation(&record).unwrap().state, "asked");

            // The person approves it on B's confirm: the dispatch hands the call back there, and
            // it runs there, once.
            wb.rt
                .invoke_approved_through(&agent("helper"), None, (action.as_str(), args), None)
                .unwrap();
            wb.rt.call_answered(&call, std::slice::from_ref(&draft), "done").unwrap();
            assert_eq!(wb.rt.read(&draft, "sent").unwrap(), Value::Bool(true));
            assert_eq!(wa.rt.read_invocation(&record).unwrap().state, "asked");
            assert!(wa.rt.pending_effects().is_empty(), "A has not heard yet");

            sync(&a, &b).unwrap();
            assert_eq!(wa.rt.read_invocation(&record).unwrap().state, "done");
            assert_eq!(wa.rt.read(&draft, "sent").unwrap(), Value::Bool(true));
            assert!(
                view_a.is_stale(),
                "the synced invocation refreshes the card"
            );
            view_a.poll_patches().unwrap();
            assert_eq!(
                text_prop(of_kind(view_a.tree(), "invocation")[0], "state"),
                "done"
            );
        }

        phase the_composer_posts_as_the_person_looking_not_as_a_name_in_the_view;
        {
            let apps = apps();
            let w = world(&apps, &ResourceStore::in_memory());
            let (_, conv) = start_chat(&w, &apps);
            let ada = person("ada");
            let mut view =
                w.rt.open_view(&ada, &apps.chat.view("thread"), vec![res(&conv)])
                    .unwrap();
            let draft = of_kind(view.tree(), "ui.TextInput")[0].key.clone();
            view.edit(&draft, &Value::text("hello")).unwrap();
            view.poll_patches().unwrap();
            let send = button_labelled(view.tree(), "Send").key.clone();
            assert!(matches!(view.press(&send).unwrap(), InvokeOutcome::Done(_)));
            assert_eq!(thread(&w, &conv)[0].0, person("ada"));
        }



        phase an_answer_draws_its_written_view_live_over_other_apps_as_its_task_wrote_it;
        {
            let apps = apps();
            let w = world(&apps, &ResourceStore::in_memory());
            let list = w.rt.create_root("Tasks").unwrap();
            let add = |title: &str| {
                returned_ref(w.call(
                    &apps.todo,
                    "new_task",
                    vec![
                        res(&list),
                        Value::none(),
                        Value::none(),
                        Value::none(),
                        Value::none(),
                        Value::none(),
                        Value::text(title),
                    ],
                ))
            };
            add("Record the demo video");
            add("Update the changelog");
            let frozen = add("Freeze the strings for translation");
            w.call(&apps.todo, "check", vec![res(&frozen)]);
            let answers = w.rt.create_root("Views").unwrap();
            // The agent's task answers; the answer records it as the block's author.
            let task = agent("task:release");
            let id = apps.views.action("answer");
            let answer = returned_ref(
                w.rt.invoke_action(
                    &task,
                    (
                        id.as_str(),
                        vec![
                            res(&answers),
                            Value::text("Left for the release"),
                            Value::text("what's left for the release?"),
                            Value::text(release_view()),
                            Value::text(""),
                        ],
                    ),
                )
                .unwrap(),
            );
            assert_eq!(author_of(&w, &answer), task);
            let mut view = w.view(&apps.views, "view_page", vec![res(&answer)]);
            let found = embeds(view.tree());
            assert_eq!(found.len(), 1, "{}", dump(view.tree()));
            assert_eq!(state(found[0]), "view", "{}", dump(view.tree()));
            let shown = row_titles(found[0]);
            assert!(
                shown.contains(&"Record the demo video".to_owned())
                    && shown.contains(&"Update the changelog".to_owned()),
                "{shown:?}\n{}",
                dump(view.tree())
            );
            assert!(
                !shown.contains(&"Freeze the strings for translation".to_owned()),
                "{shown:?}"
            );
            // Live: a task added later is in the answer on its next frame.
            add("Screenshots for the docs");
            view.poll_patches().unwrap();
            assert!(
                row_titles(embeds(view.tree())[0]).contains(&"Screenshots for the docs".to_owned()),
                "{}",
                dump(view.tree())
            );
            // As a window draws it, with rows built as they are shown: the answer's rows are there.
            let lazy =
                w.rt.open_view(&me(), &apps.views.view("view_page"), vec![res(&answer)])
                    .unwrap();
            let lazy_rows = of_kind(embeds(lazy.tree())[0], "ui.ListRow").len();
            assert_eq!(
                lazy_rows,
                3,
                "the open tasks' rows are built: {}",
                dump(lazy.tree())
            );
        }






    }

    tilo_test_env::scenario! {
        fn e2e_apps_3;








        phase letters_list_rows_carry_the_subject_and_the_recipient;
        {
            let apps = apps();
            let w = world(&apps, &ResourceStore::in_memory());
            let letters = w.create("Letters");
            let d = returned_ref(w.call(&apps.letters, "new_draft", vec![res(&letters)]));
            let editor = w.view(&apps.letters, "editor", vec![res(&d)]);
            let to = of_kind(editor.tree(), "ui.TextInput")[0].key.clone();
            editor.edit(&to, &Value::text("bo@example.org")).unwrap();
            let mut v = w.view(&apps.letters, "letters", vec![res(&letters)]);
            let (compact, wide) = (at(&mut v, COMPACT), at(&mut v, WIDE));
            for tree in [&compact, &wide] {
                let rows = of_kind(tree, "ui.ListRow");
                assert_eq!(rows.len(), 1);
                assert_eq!(text_prop(rows[0], "title"), "Untitled");
                assert_eq!(text_prop(rows[0], "secondary"), "bo@example.org");
                assert!(of_kind(tree, "split").is_empty());
            }
        }


    }
}
