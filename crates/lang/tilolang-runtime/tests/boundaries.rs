//! Every view call is a boundary: a change re-runs the views that read it and no others, and
//! the rows of a `list` render when the host shows them.

#[cfg(test)]
mod cases {
    use crate::support::*;
    use tilolang_runtime::{
        EngineKind, InvokeOutcome, PackageId, Patch, ResourceRef, Runtime, UiNode, Value,
        ViewInstance,
    };

    const SOURCE: &str = r#"app so.tilo.rows "Rows"

type Item {
    title: Text
    done: Bool = false
    tags: Set<Text>

    search {
        filter "Open" = not done
        filter done
    }
}

type Bag {
    name: Text
    items: Collection<Item>
}

action add(bag: Bag, title: Text) -> Item {
    return bag.items.insert(Item(title: title))
}

action retitle(item: Item, title: Text) {
    item.title = title
}

action move_before(bag: Bag, item: Item, other: Item) {
    bag.items.move(item, before: other)
}

action remove(bag: Bag, item: Item) {
    bag.items.remove(item)
}

action rename(bag: Bag, name: Text) {
    bag.name = name
}

default view item_document for Item

action check(item: Item) {
    item.done = true
}

action uncheck(item: Item) {
    item.done = false
}

action open_count(bag: Bag) -> Int {
    return bag.items.count(item -> not item.done)
}

/// Whether an item's mark says it is still to do.
fn to_do(done: Bool) -> Bool {
    not done
}

action open_count_through_a_fn(bag: Bag) -> Int {
    return bag.items.count(item -> to_do(item.done))
}

action tag(item: Item, name: Text) {
    item.tags.add(name)
}

action untag(item: Item, name: Text) {
    item.tags.remove(name)
}

/// The tags in use across the bag's items, once each.
view tags(bag: Bag) {
    section("Tags") {
        for t in bag.items.values(.tags) {
            text(t)
        }
    }
}

action open_titles(bag: Bag) -> List<Text> {
    return bag.items.filter(item -> not item.done).map(item -> item.title)
}

view by_title(bag: Bag) {
    stack {
        for item in bag.items.sort_by(i -> i.title.lower()) {
            text(item.title)
        }
    }
}

view discuss_first(bag: Bag) {
    if let item = bag.items.first() {
        discussion(item)
    }
}

view discussion(about: host.Resource) {
    state draft: Text = ""
    ui.TextInput(bind: draft, placeholder: "Comment")
    text("Draft: {draft}")
}

view chosen(bag: Bag) {
    state place: Text = ""
    // The item this window's list shows opened where it stands.
    state opened: Option<Item> = .none
    let shown = bag.items.matching(place)
    section("Items") {
        std.places(place, of: filters(Item).filter(f -> f.toggle), everything: "All", icon: .none)
        std.list(shown, opened) { (item, at) ->
            ui.ListItem(item: item, presence: at) {
                item_line(item)
            }
        }
    }
}

view item_line(item: Item) {
    row(item.title, checkbox: item.done)
}

/// A list whose rows open into their item's document where they stand: the document is built
/// for the row held open, and for no other row on screen.
view documents(bag: Bag) {
    state opened: Option<Item> = .none
    std.list(bag.items, opened) { (item, at) ->
        ui.ListItem(item: item, presence: at) {
            item_line(item)
            detail: {
                item_document(item)
            }
        }
    }
}

/// A list whose rows' documents read what the rows themselves do not: the bag they are in.
view bag_documents(bag: Bag) {
    state opened: Option<Item> = .none
    std.list(bag.items, opened) { (item, at) ->
        ui.ListItem(item: item, presence: at) {
            item_line(item)
            detail: {
                text("{item.title} is in {bag.name}")
            }
        }
    }
}

view item_document(item: Item) {
    section("About {item.title}") {
        text("what {item.title} is for")
        checkbox("Done", bind: item.done)
    }
}

view item_row(item: Item) {
    row {
        text(item.title)
        checkbox("Done", bind: item.done)
    }
}

view eager(bag: Bag) {
    section(bag.name) {
        for item in bag.items {
            item_row(item)
        }
    }
}

view inline(bag: Bag) {
    section(bag.name) {
        for item in bag.items {
            row {
                text(item.title)
                checkbox("Done", bind: item.done)
            }
        }
    }
}

view lazy(bag: Bag) {
    list(bag.items) { item ->
        row(item.title, checkbox: item.done)
    }
}

view oldest(bag: Bag) {
    section(bag.name) {
        text(match bag.items.first() {
            .some(item) => item.title,
            .none => "empty",
        })
    }
}

view newest(bag: Bag) {
    section(bag.name) {
        text(match bag.items.last() {
            .some(item) => item.title,
            .none => "empty",
        })
    }
}

view done_count(bag: Bag) {
    section(bag.name) {
        text("{bag.items.count(item -> not item.done)} open")
    }
}

view open_card(bag: Bag) {
    section(bag.name) {
        text("{bag.items.count(item -> not item.done and item.title != "skip")} open")
        list(bag.items.filter(item -> not item.done)) { item ->
            row(item.title)
        }
    }
}

view handed(bag: Bag) {
    rows_of(bag.items)
}

view rows_of(items: Collection<Item>) {
    section("Items") {
        for item in items {
            item_row(item)
        }
    }
}

view count(bag: Bag) {
    section(bag.name) {
        text("{bag.items.len()}")
    }
}

view named_new(bag: Bag) {
    section(bag.name) {
        text("{bag.items.filter(item -> item.title == "new").len()}")
    }
}

view tinted(bag: Bag) {
    section(bag.name) {
        list(bag.items.filter(item -> not item.done)) { item ->
            tinted_row(item, bag.name)
        }
    }
}

view responsive(bag: Bag) {
    ui.VirtualList(name: bag.name) {
        for item in bag.items {
            responsive_item(item)
        }
    }
}

view responsive_item(item: Item) {
    ui.ListItem(item: item) {
        text(if space.compact { "compact" } else { "roomy" })
    }
}

view tinted_listed(bag: Bag) {
    ui.VirtualList(name: bag.name) {
        for title in ["item 0", "item 1", "item 2"] {
            tinted_item(title, bag.name)
        }
    }
}

view tinted_loops(bag: Bag) {
    ui.VirtualList(name: bag.name) {
        for title in ["item 0", "item 1"] {
            tinted_item(title, bag.name)
        }
        for title in ["item 2"] {
            tinted_item(title, bag.name)
        }
    }
}

view tinted_within(bag: Bag) {
    tinted_list_of(bag.name)
}

view tinted_list_of(tint: Text) {
    ui.VirtualList(name: "Tinted") {
        for title in ["item 0", "item 1"] {
            tinted_item(title, tint)
        }
        for title in ["item 2"] {
            tinted_item(title, tint)
        }
    }
}

view tinted_item(title: Text, tint: Text) {
    ui.ListItem(value: title) {
        row {
            text(title)
            text(tint)
        }
    }
}

view tinted_row(item: Item, tint: Text) {
    row {
        text(item.title)
        text(tint)
    }
}
"#;

    struct Rows {
        rt: Runtime,
        app: App,
        /// The app's module, as the engine names it.
        module: PackageId,
        bag: ResourceRef,
        items: Vec<ResourceRef>,
    }

    impl Rows {
        fn new(n: usize) -> Self {
            Self::with(n, false)
        }

        /// Rows whose app runs on the machine code the device's daemon compiled for it.
        fn compiled(n: usize) -> Self {
            Self::with(n, true)
        }

        fn with(n: usize, compiled: bool) -> Self {
            let app = App::compile(SOURCE, &[]);
            if compiled {
                crate::support::adopt_compiled(&app.compiled.wasm);
            }
            let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
            let module = app.load(&rt);
            let bag = rt.create("Bag").unwrap();
            let mut rows = Self {
                rt,
                app,
                module,
                bag,
                items: Vec::new(),
            };
            for i in 0..n {
                let out = rows.call(
                    "add",
                    vec![Value::resource(&rows.bag), Value::text(format!("item {i}"))],
                );
                rows.items.push(returned_ref(out));
            }
            rows
        }

        fn call(&self, action: &str, args: Vec<Value>) -> InvokeOutcome {
            let id = self.app.action(action);
            self.rt.invoke_action(&me(), (id.as_str(), args)).unwrap()
        }

        fn view(&self, name: &str) -> ViewInstance {
            self.rt
                .open_view(
                    &me(),
                    &self.app.view(name),
                    vec![Value::resource(&self.bag)],
                )
                .unwrap()
        }

        fn retitle(&self, i: usize, title: &str) {
            self.call(
                "retitle",
                vec![Value::resource(&self.items[i]), Value::text(title)],
            );
        }
    }

    fn texts(tree: &UiNode) -> Vec<String> {
        of_kind(tree, "ui.Text")
            .iter()
            .map(|t| text_prop(t, "value"))
            .collect()
    }

    /// The titles of the list rows under `tree`.
    fn titles(tree: &UiNode) -> Vec<String> {
        of_kind(tree, "ui.ListRow")
            .iter()
            .map(|t| text_prop(t, "title"))
            .collect()
    }

    fn list_key(view: &ViewInstance) -> String {
        lists(view.tree())[0].key.clone()
    }

    /// The lists under `tree` whose rows render as they show: the content's and the toolkit's.
    fn lists(tree: &UiNode) -> Vec<&UiNode> {
        let mut out = of_kind(tree, "list");
        out.extend(of_kind(tree, "ui.VirtualList"));
        out
    }

    /// Choose the place `name` of the window's filter, in its sidebar.
    fn choose(view: &ViewInstance, name: &str) {
        let place = of_kind(view.tree(), "ui.NavItem")
            .into_iter()
            .find(|item| text_prop(item, "key") == name)
            .unwrap_or_else(|| panic!("no place {name}"))
            .key
            .clone();
        view.fire(&place, "select").unwrap();
    }

    /// An app whose one view reads a card's title and nothing of its body.
    const CARDS: &str = r#"app so.tilo.cards "Cards"

type Card {
    title: Text
    body: RichText
}

type Deck {
    cards: Collection<Card>
}

action add(d: Deck) -> Card {
    return d.cards.insert(Card(title: "Card"))
}

action write(c: Card, body: RichText) {
    c.body = body
}

root Deck

default view card for Card

default view deck for Deck

view card(c: Card) {
    section(c.title) {
        text(c.title)
    }
}

view deck(d: Deck) {
    for c in d.cards {
        card(c)
    }
}
"#;

    tilo_test_env::scenario! {
        fn lazy_rows_are_built_when_shown_and_keep_their_places;

        phase a_computed_order_reads_each_item_once_and_keeps_ties_in_place_order;
        {
            let rows = Rows::new(5);
            for (i, title) in ["Åsa", "Z", "åSA", "b"].iter().enumerate() {
                rows.retitle(i, title);
            }
            let hidden = rows.items[4].clone();
            rows.rt.set_member_policy(
                Vec::new(),
                Some(std::rc::Rc::new(move |_, at| *at != hidden)),
            );
            let before = rows.rt.items_built();
            let mut view = rows.view("by_title");
            assert_eq!(texts(view.tree()), ["b", "Z", "Åsa", "åSA"]);
            assert_eq!(rows.rt.items_built() - before, 4);
            rows.call("move_before", vec![
                Value::resource(&rows.bag),
                Value::resource(&rows.items[2]),
                Value::resource(&rows.items[0]),
            ]);
            view.poll_patches().unwrap();
            assert_eq!(texts(view.tree()), ["b", "Z", "åSA", "Åsa"]);
            rows.retitle(0, "A");
            view.poll_patches().unwrap();
            assert_eq!(texts(view.tree()), ["A", "b", "Z", "åSA"]);
        }

        phase a_growing_list_follows_the_current_reader_and_the_current_order;
        {
            let rows = Rows::new(3);
            let mut view = rows.view("by_title");
            let add = |title: &str| returned_ref(rows.call("add", vec![
                Value::resource(&rows.bag), Value::text(title),
            ]));
            let first = add("A");
            add("B");
            view.poll_patches().unwrap();
            assert_eq!(texts(view.tree()), ["A", "B", "item 0", "item 1", "item 2"]);

            // A previously visible row and an arriving one are now private.
            let arriving = add("C");
            rows.rt.set_member_policy(
                Vec::new(),
                Some(std::rc::Rc::new(move |_, at| *at != first && *at != arriving)),
            );
            view.poll_patches().unwrap();
            assert_eq!(texts(view.tree()), ["B", "item 0", "item 1", "item 2"]);

            rows.call("remove", vec![
                Value::resource(&rows.bag), Value::resource(&rows.items[1]),
            ]);
            add("D");
            rows.retitle(2, "b");
            view.poll_patches().unwrap();
            assert_eq!(texts(view.tree()), ["b", "B", "D", "item 0"]);
            rows.rt.set_member_policy(Vec::new(), None);
            view.poll_patches().unwrap();
            assert_eq!(texts(view.tree()), ["A", "b", "B", "C", "D", "item 0"]);
        }

        phase a_draft_stays_with_the_resource_its_editor_was_drawn_for;
        {
            let rows = Rows::new(2);
            let mut view = rows.view("discuss_first");
            let input = |v: &ViewInstance| of_kind(v.tree(), "ui.TextInput")[0].key.clone();
            let switch = |v: &mut ViewInstance, first: usize| {
                rows.call("move_before", vec![
                    Value::resource(&rows.bag),
                    Value::resource(&rows.items[first]),
                    Value::resource(&rows.items[1 - first]),
                ]);
                v.poll_patches().unwrap();
            };
            let original = input(&view);
            view.edit(&original, &Value::text("Mint")).unwrap();
            view.poll_patches().unwrap();
            assert_eq!(texts(view.tree()), ["Draft: Mint"]);
            switch(&mut view, 1);
            assert_ne!(input(&view), original);
            assert_eq!(texts(view.tree()), ["Draft: "]);
            view.edit(&input(&view), &Value::text("Berry")).unwrap();
            view.poll_patches().unwrap();
            switch(&mut view, 0);
            assert_eq!(texts(view.tree()), ["Draft: Mint"]);
            switch(&mut view, 1);
            assert_eq!(texts(view.tree()), ["Draft: Berry"]);
        }

        phase a_closed_rows_document_reads_nothing;
        // The document of a row is built for the row held open into its item, and for no other
        // row on screen: a list of ten thousand tasks costs the one page a person reads, and the
        // rows that stand closed carry none of theirs.
        // A closed row runs none of the document it would open into: what that document reads and
        // the row does not is no read of the row, so renaming the bag every document names runs
        // no row closed, and the row a person opens shows the bag's name now.
        {
            let rows = Rows::new(20);
            let mut view = rows.view("bag_documents");
            let list = list_key(&view);
            for i in 0..10 {
                view.row(&list, i).unwrap();
            }
            let before = view.stats().renders;
            rows.call(
                "rename",
                vec![Value::resource(&rows.bag), Value::text("groceries")],
            );
            view.poll_patches().unwrap();
            // The view holding the list reads the bag; no row does.
            let ran = view.stats().renders - before;
            assert!(
                ran <= 1,
                "renaming the bag ran {ran} boundaries: the rows closed ran"
            );

            let third = view.row_key(&list, 2).expect("the third row");
            view.open_row(&list, Some(&third));
            view.poll_patches().unwrap();
            let opened = view.row(&list, 2).unwrap().unwrap();
            assert!(
                texts(opened)
                    .iter()
                    .any(|text| text == "item 2 is in groceries"),
                "the row held open shows its document as the bag is now: {opened:?}"
            );
        }

        phase a_rows_document_is_built_for_the_row_held_open_alone;
        {
            let rows = Rows::new(100);
            let mut view = rows.view("documents");
            let list = list_key(&view);
            let opened = view.stats();
            for i in 0..10 {
                view.row(&list, i).unwrap();
            }
            // Every row shows its item's line, and none shows a document: the row's `detail` slot
            // holds what the item is about only while the row stands open into it.
            for i in 0..10 {
                let row = view.row(&list, i).unwrap().unwrap();
                assert_eq!(titles(row), [format!("item {i}")]);
                assert!(
                    texts(row).iter().all(|text| !text.contains("what item")),
                    "row {i} built the document of an item nobody opened"
                );
            }
            // Two boundaries per row: the row and the line its item shows. A document would be a
            // third.
            assert_eq!(
                view.stats().renders - opened.renders,
                20,
                "showing ten rows ran ten rows and their lines, and no document"
            );

            // The person opens the fourth row where it stands: its document arrives, built once.
            let fourth = view.row_key(&list, 3).expect("the fourth row");
            let before = view.stats().renders;
            view.open_row(&list, Some(&fourth));
            let patches = view.poll_patches().unwrap();
            let opened_row = view.row(&list, 3).unwrap().unwrap();
            assert!(
                texts(opened_row)
                    .iter()
                    .any(|text| text == "what item 3 is for"),
                "the row held open shows its item's document: {opened_row:?}"
            );
            assert!(
                patches
                    .iter()
                    .any(|patch| matches!(patch, Patch::Insert { .. })),
                "the document is sent where it stands: {patches:?}"
            );
            // The row, the line it shows, and the document it now stands open into.
            assert_eq!(
                view.stats().renders - before,
                3,
                "opening a row runs it, its line and its document, and no other row"
            );
            for i in 0..10 {
                if i == 3 {
                    continue;
                }
                let row = view.row(&list, i).unwrap().unwrap();
                assert!(
                    texts(row).iter().all(|text| !text.contains("what item")),
                    "row {i} built a document of its own beside the one the person reads"
                );
            }

            // A change to the open row's item reaches its document as it ever did.
            rows.retitle(3, "three");
            view.poll_patches().unwrap();
            let opened_row = view.row(&list, 3).unwrap().unwrap();
            assert!(
                texts(opened_row)
                    .iter()
                    .any(|text| text == "what three is for"),
                "{opened_row:?}"
            );

            // Closed again, the row drops its document, and no document of it runs from then on.
            let before = view.stats().renders;
            view.open_row(&list, None);
            let patches = view.poll_patches().unwrap();
            let closed = view.row(&list, 3).unwrap().unwrap();
            assert!(
                texts(closed).iter().all(|text| !text.contains("what")),
                "the row that closed dropped its document: {closed:?}"
            );
            assert!(
                patches
                    .iter()
                    .any(|patch| matches!(patch, Patch::Remove { .. })),
                "the document is taken where it stood: {patches:?}"
            );
            // The row and the line it shows again; the document is gone, not built.
            assert_eq!(
                view.stats().renders - before,
                2,
                "closing a row runs it and its line again, and builds no document"
            );
            // The row still shows its item's line, and runs for that alone: the document of the
            // item it no longer stands open into is not built again.
            let before = view.stats().renders;
            rows.retitle(3, "drei");
            assert!(!view.poll_patches().unwrap().is_empty());
            assert_eq!(titles(view.row(&list, 3).unwrap().unwrap()), ["drei"]);
            assert!(
                texts(view.row(&list, 3).unwrap().unwrap())
                    .iter()
                    .all(|text| !text.contains("what")),
                "the closed row builds no document when its item changes"
            );
            assert!(
                view.stats().renders - before <= 3,
                "the closed row's item changing runs the view that holds the list, the row and its \
             line, and no document: {} ran",
                view.stats().renders - before
            );
        }

        phase a_host_that_draws_everything_turns_lazy_rows_off;
        {
            let rows = Rows::new(5);
            let mut view = rows.view("lazy");
            view.set_lazy_rows(false).unwrap();
            assert_eq!(view.stats().unrendered, 0);
            assert_eq!(titles(view.tree()).len(), 5);
            rows.retitle(0, "first");
            view.poll_patches().unwrap();
            assert_eq!(titles(view.tree())[0], "first");
        }

        phase rows_first_drawn_after_a_resize_start_in_the_space_of_their_list;
        {
            let rows = Rows::new(3);
            let mut view = rows.view("responsive");
            let list = list_key(&view);
            view.set_space("", tilolang_runtime::Space::from_rem(20.0, 50.0));
            view.poll_patches().unwrap();
            assert_eq!(texts(view.row(&list, 0).unwrap().unwrap()), ["compact"]);

            view.set_space("", tilolang_runtime::Space::from_rem(70.0, 50.0));
            view.poll_patches().unwrap();
            assert_eq!(texts(view.row(&list, 0).unwrap().unwrap()), ["roomy"]);
            assert_eq!(texts(view.row(&list, 1).unwrap().unwrap()), ["roomy"]);

            view.set_space("", tilolang_runtime::Space::from_rem(20.0, 50.0));
            view.poll_patches().unwrap();
            assert_eq!(texts(view.row(&list, 2).unwrap().unwrap()), ["compact"]);
            rows.call("add", vec![Value::resource(&rows.bag), Value::text("new")]);
            view.poll_patches().unwrap();
            assert_eq!(texts(view.row(&list, 3).unwrap().unwrap()), ["compact"]);
        }

        phase a_virtual_lists_rows_follow_steps_and_a_filter_chosen;
        {
            let rows = Rows::new(30);
            for i in [1, 3, 5] {
                rows.call("check", vec![Value::resource(&rows.items[i])]);
            }
            let mut view = rows.view("chosen");
            let list = list_key(&view);
            let mut held = row_keys(&view, &list);
            assert_eq!(held.len(), 30);
            for i in 0..10 {
                view.row(&list, i).unwrap();
            }
            let built = view.stats().boundaries;

            // A new item: one row more for the host, none built.
            rows.call("add", vec![Value::resource(&rows.bag), Value::text("new")]);
            let added = view.poll_patches().unwrap();
            follow(&view, &list, &mut held, &added);
            assert_eq!(held, row_keys(&view, &list));
            assert_eq!(view.stats().boundaries, built, "{added:?}");

            // A shown row moved down, and one moved into the rows shown.
            rows.call(
                "move_before",
                vec![
                    Value::resource(&rows.bag),
                    Value::resource(&rows.items[2]),
                    Value::resource(&rows.items[21]),
                ],
            );
            rows.call(
                "move_before",
                vec![
                    Value::resource(&rows.bag),
                    Value::resource(&rows.items[25]),
                    Value::resource(&rows.items[5]),
                ],
            );
            let moved = view.poll_patches().unwrap();
            follow(&view, &list, &mut held, &moved);
            assert_eq!(held, row_keys(&view, &list));
            built_in_order(&view, &list, &held);

            // A shown row removed.
            rows.call(
                "remove",
                vec![Value::resource(&rows.bag), Value::resource(&rows.items[0])],
            );
            let removed = view.poll_patches().unwrap();
            follow(&view, &list, &mut held, &removed);
            assert_eq!(held, row_keys(&view, &list));
            built_in_order(&view, &list, &held);

            // Another filter: rows of another query, which the host reads anew; the list builds
            // the rows it shows.
            choose(&view, "is:open");
            let chosen = view.poll_patches().unwrap();
            assert!(
                chosen
                    .iter()
                    .any(|p| matches!(p, Patch::Insert { node, .. } if node.key == list)),
                "the host reads the rows anew: {chosen:?}"
            );
            assert!(chosen.len() < 10, "no step per row: {chosen:?}");
            follow(&view, &list, &mut held, &chosen);
            assert_eq!(held, row_keys(&view, &list));
            assert_eq!(held.len(), 27, "{chosen:?}");
            built_in_order(&view, &list, &held);
            let titles_now: Vec<String> = (0..4)
                .map(|i| titles(view.row(&list, i).unwrap().unwrap()).concat())
                .collect();
            assert_eq!(titles_now, ["item 4", "item 25", "item 6", "item 7"]);
        }

        phase a_row_the_viewer_checks_out_of_a_query_keeps_its_place;
        {
            let rows = Rows::new(6);
            let mut view = rows.view("chosen");
            choose(&view, "is:open");
            view.poll_patches().unwrap();
            let list = list_key(&view);
            let before = row_keys(&view, &list);
            assert_eq!(before.len(), 6, "all six are open: {before:?}");
            // The person checks the third off: the query leaves it out, and its row stands.
            rows.call("check", vec![Value::resource(&rows.items[2])]);
            let patches = view.poll_patches().unwrap();
            assert!(
                !patches.iter().any(|p| matches!(
                    p,
                    Patch::Insert { .. } | Patch::Remove { .. } | Patch::Move { .. }
                )),
                "no row moves: {patches:?}"
            );
            assert_eq!(
                row_keys(&view, &list),
                before,
                "the row stands where it was"
            );
            assert_eq!(
                titles(view.row(&list, 2).unwrap().unwrap()).concat(),
                "item 2",
                "the row still presents the item"
            );

            // Leaving the place settles the list: the checked item is not one of the open ones.
            choose(&view, "all");
            view.poll_patches().unwrap();
            choose(&view, "is:open");
            view.poll_patches().unwrap();
            let settled = row_keys(&view, &list);
            assert_eq!(
                settled.len(),
                5,
                "the checked item is not open: {settled:?}"
            );
            assert!(!settled.contains(&before[2]));
        }

        phase rows_checked_one_after_another_keep_their_places;
        // Rows a person checks one after another stand where they are: each kept row keeps its
        // own place, and the list goes on rendering.
        {
            let rows = Rows::new(6);
            let mut view = rows.view("chosen");
            choose(&view, "is:open");
            view.poll_patches().unwrap();
            let list = list_key(&view);
            let before = row_keys(&view, &list);
            for i in 0..3 {
                rows.call("check", vec![Value::resource(&rows.items[i])]);
                let patches = view.poll_patches().unwrap();
                assert!(
                    !patches.iter().any(|p| matches!(
                        p,
                        Patch::Insert { .. } | Patch::Remove { .. } | Patch::Move { .. }
                    )),
                    "no row moves: {patches:?}"
                );
                assert_eq!(
                    row_keys(&view, &list),
                    before,
                    "the rows the person checked stay: {patches:?}"
                );
                for at in 0..=i {
                    assert_eq!(
                        titles(view.row(&list, at).unwrap().unwrap()).concat(),
                        format!("item {at}"),
                        "the row checked at {at} stays where it stood"
                    );
                }
            }
            let keys = row_keys(&view, &list);
            let unique: std::collections::HashSet<&String> = keys.iter().collect();
            assert_eq!(unique.len(), keys.len(), "each row is one row: {keys:?}");
        }

        phase a_virtual_list_of_a_filtered_collection_follows_its_items;
        // The rows of a list of a filtered collection follow its items in and out of the filter.
        {
            let rows = Rows::new(30);
            let mut view = rows.view("chosen");
            let list = list_key(&view);
            choose(&view, "is:open");
            let mut held = row_keys(&view, &list);
            let chosen = view.poll_patches().unwrap();
            follow(&view, &list, &mut held, &chosen);
            assert_eq!(held.len(), 30);
            for i in 0..10 {
                view.row(&list, i).unwrap();
            }
            rows.call("check", vec![Value::resource(&rows.items[2])]);
            rows.call("check", vec![Value::resource(&rows.items[20])]);
            let checked = view.poll_patches().unwrap();
            follow(&view, &list, &mut held, &checked);
            assert_eq!(held, row_keys(&view, &list));
            assert_eq!(
                held.len(),
                30,
                "the checked rows stand where they are: {checked:?}"
            );
            built_in_order(&view, &list, &held);

            // Leaving the view settles the rows: the checked items are not open.
            choose(&view, "all");
            view.poll_patches().unwrap();
            choose(&view, "is:open");
            let settled = view.poll_patches().unwrap();
            follow(&view, &list, &mut held, &settled);
            assert_eq!(held, row_keys(&view, &list));
            assert_eq!(held.len(), 28, "{settled:?}");
            built_in_order(&view, &list, &held);
            rows.call("uncheck", vec![Value::resource(&rows.items[2])]);
            let unchecked = view.poll_patches().unwrap();
            follow(&view, &list, &mut held, &unchecked);
            assert_eq!(held, row_keys(&view, &list));
            assert_eq!(held.len(), 29);
            built_in_order(&view, &list, &held);
            let titles_now: Vec<String> = (0..3)
                .map(|i| titles(view.row(&list, i).unwrap().unwrap()).concat())
                .collect();
            assert_eq!(titles_now, ["item 0", "item 1", "item 2"]);
        }
    }

    /// How many times each of `views` ran for the change `change` made.
    fn runs_for(
        rows: &Rows,
        views: &mut [&mut ViewInstance],
        change: impl FnOnce(&Rows),
    ) -> Vec<u64> {
        let before: Vec<u64> = views.iter().map(|v| v.stats().renders).collect();
        change(rows);
        views
            .iter_mut()
            .zip(before)
            .map(|(view, before)| {
                view.poll_patches().unwrap();
                view.stats().renders.checked_sub(before).unwrap()
            })
            .collect()
    }

    /// Every row key of `list`, as the host reads them.
    fn row_keys(view: &ViewInstance, list: &str) -> Vec<String> {
        (0..view.list_len(list).unwrap())
            .map(|i| view.row_key(list, i).unwrap())
            .collect()
    }

    /// Apply `patches` to the row keys `held` of `list`, as a host keeps them; a list replaced
    /// whole is read anew.
    fn follow(view: &ViewInstance, list: &str, held: &mut Vec<String>, patches: &[Patch]) {
        for patch in patches {
            match patch {
                Patch::Insert {
                    parent,
                    index,
                    node,
                } if parent.last().map(String::as_str) == Some(list) => {
                    held.insert(*index, node.key.clone());
                }
                Patch::Remove { parent, key, .. }
                    if parent.last().map(String::as_str) == Some(list) =>
                {
                    let at = held.iter().position(|k| k == key).unwrap();
                    held.remove(at);
                }
                Patch::Move {
                    parent, key, to, ..
                } if parent.last().map(String::as_str) == Some(list) => {
                    let at = held.iter().position(|k| k == key).unwrap();
                    let row = held.remove(at);
                    held.insert(*to, row);
                }
                Patch::SetRoot(_) => *held = row_keys(view, list),
                Patch::Insert { node, .. } if node.key == list => {
                    *held = row_keys(view, list);
                }
                _ => {}
            }
        }
    }

    /// The keys of the rows built in the tree are among the rows, in their order.
    fn built_in_order(view: &ViewInstance, list: &str, held: &[String]) {
        let built: Vec<&String> = lists(view.tree())
            .into_iter()
            .find(|n| n.key == list)
            .unwrap()
            .children
            .iter()
            .map(|row| &row.key)
            .collect();
        let mut rest = held.iter();
        for key in &built {
            assert!(rest.any(|k| &k == key), "{key} out of order in {built:?}");
        }
    }

    // ----- a view call whose branch leaves the tree ------------------------------------------

    /// A view whose two branches both stand, each holding a call of the same view, so two
    /// boundaries can want one key. A record change leaves both to run; neither may write
    /// where the whole view's content belongs.
    const SWAPPING: &str = r#"app so.tilo.swap "Swap"

type Board {
    way: Text
    said: Text
}

root Board

default view board for Board

action switch(b: Board) {
    b.way = "one"
}

action switch_back(b: Board) {
    b.way = ""
}

action set_said(b: Board, s: Text) {
    b.said = s
}

view chosen(b: Board) {
    section("Chosen") {
        text("chosen says {b.said}")
    }
}

view board(b: Board) {
    stack {
        text("a banner")
        if b.way == "one" {
            chosen(b)
        } else {
            chosen(b)
        }
        text("a footer")
    }
}
"#;

    fn swapping() -> (Runtime, App, ResourceRef, ViewInstance) {
        let app = App::compile(SWAPPING, &[]);
        let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
        app.load(&rt);
        let board = rt.create("Board").unwrap();
        let view = rt
            .open_view(&me(), &app.view("board"), vec![Value::resource(&board)])
            .unwrap();
        (rt, app, board, view)
    }

    fn call(rt: &Runtime, app: &App, name: &str, args: Vec<Value>) {
        let id = app.action(name);
        rt.invoke_action(&me(), (id.as_str(), args)).unwrap();
    }

    /// The whole view, as its text, in order: every line the board draws.
    fn lines(view: &ViewInstance) -> Vec<String> {
        texts(view.tree())
    }
}
