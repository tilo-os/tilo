//! A notebook as a tree, through the real packages and the document: a note moves under the one
//! it lands on and among its own, a branch copies whole, a branch is deleted as one change a
//! person takes back at once, and a note's own follow their titles when the person asks it.

use crate::fixtures::Workspace;
use tilolang_runtime::{Actor, ResourceRef, Value, ViewInstance};

use crate::fixtures::call;
use crate::fixtures::{Replica, target};

const NOTES_APP: &str = "so.tilo.notes";
use crate::common::DISCUSSION_PKG as DISCUSSION;
use crate::common::NOTES_PKG as NOTES;

/// Ada's workspace with the notes app, and its notebook.
fn workspace() -> (Replica, ResourceRef) {
    let (ada, _) = Replica::new("ada", Workspace::new(), &[DISCUSSION, NOTES]);
    ada.commit();
    let notebook = ada.host.root_of(NOTES_APP).expect("the notebook");
    (ada, notebook)
}

/// The notes the notebook holds, in the order the document keeps them.
fn notes(ada: &Replica, notebook: &ResourceRef) -> Vec<ResourceRef> {
    match ada
        .host
        .runtime()
        .read(notebook, "notes")
        .expect("the notebook holds its notes")
    {
        Value::List(items) => items.into_iter().map(|item| target(&item)).collect(),
        other => panic!("the notes are a list: {other:?}"),
    }
}

/// A note called `title`, at the top of the tree until something moves it.
fn note(ada: &Replica, notebook: &ResourceRef, title: &str) -> ResourceRef {
    let made = target(&call(
        ada,
        "ada",
        NOTES_APP,
        "new_note",
        vec![Value::resource(notebook)],
    ));
    call(
        ada,
        "ada",
        NOTES_APP,
        "retitle",
        vec![Value::resource(&made), Value::text(title)],
    );
    ada.commit();
    made
}

/// Put `moved` at the end of `under`'s own (the top level for none), or where `before` stands:
/// what the tree reports of a drop, and of `Tab` and the moves the keyboard makes.
fn move_to(
    ada: &Replica,
    notebook: &ResourceRef,
    moved: &ResourceRef,
    under: Option<&ResourceRef>,
    before: Option<&ResourceRef>,
) {
    // A note it may stand under, or none: the action takes it as an `Option<Note>`.
    let option_of = |of: Option<&ResourceRef>| match of {
        Some(of) => Value::Opt(Some(Box::new(Value::resource(of)))),
        None => Value::none(),
    };
    call(
        ada,
        "ada",
        NOTES_APP,
        "move_to",
        vec![
            Value::resource(notebook),
            Value::resource(moved),
            option_of(under),
            option_of(before),
        ],
    );
    ada.commit();
}

fn title_of(ada: &Replica, note: &ResourceRef) -> String {
    match ada.host.runtime().read(note, "title").unwrap() {
        Value::Text(title) => title,
        other => panic!("a title reads {other:?}"),
    }
}

fn titles(ada: &Replica, notebook: &ResourceRef) -> Vec<String> {
    notes(ada, notebook)
        .into_iter()
        .map(|note| title_of(ada, &note))
        .collect()
}

fn parent_of(ada: &Replica, note: &ResourceRef) -> Option<ResourceRef> {
    match ada.host.runtime().read(note, "parent").unwrap() {
        Value::Opt(Some(held)) => Some(target(&held)),
        Value::Opt(None) => None,
        other => panic!("a parent reads {other:?}"),
    }
}

tilo_test_env::scenario! {
    fn the_tree_of_notes_moves_and_copies_its_branches;

    phase a_note_dropped_on_a_row_stands_inside_it;
    {
        let (ada, notebook) = workspace();
        let plan = note(&ada, &notebook, "Q3 plan");
        let meetings = note(&ada, &notebook, "Meetings");
        let monday = note(&ada, &notebook, "Monday");
        move_to(&ada, &notebook, &monday, Some(&meetings), None);
        assert_eq!(parent_of(&ada, &monday).as_ref(), Some(&meetings));
        assert_eq!(
            titles(&ada, &notebook),
            ["Q3 plan", "Meetings", "Monday"],
            "it stands at the end of the notes of the one it landed on"
        );

        // One moved out from under its note, after it, stands among the top-level notes again.
        move_to(&ada, &notebook, &monday, None, None);
        assert_eq!(parent_of(&ada, &monday), None);
        assert_eq!(titles(&ada, &notebook), ["Q3 plan", "Meetings", "Monday"]);

        // Dropped before one, it takes that one's place among its own.
        move_to(&ada, &notebook, &monday, None, Some(&plan));
        assert_eq!(titles(&ada, &notebook), ["Monday", "Q3 plan", "Meetings"]);
    }

    phase a_note_never_goes_inside_itself;
    // A note cannot be moved inside itself, nor inside anything of its own: the move is refused,
    // so two people moving notes at once never leave one in two places.
    {
        let (ada, notebook) = workspace();
        let plan = note(&ada, &notebook, "Q3 plan");
        let meetings = note(&ada, &notebook, "Meetings");
        move_to(&ada, &notebook, &meetings, Some(&plan), None);
        assert_eq!(parent_of(&ada, &meetings), Some(plan.clone()));
        let id = ada
            .host
            .package(NOTES_APP)
            .unwrap()
            .meta
            .actions
            .iter()
            .find(|action| action.name == "move_to")
            .unwrap()
            .id
            .clone();
        let refused = ada.host.runtime().invoke_action(
            &tilolang_runtime::Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
            (
                id.as_str(),
                vec![
                    Value::resource(&notebook),
                    Value::resource(&plan),
                    Value::resource(&meetings),
                    Value::none(),
                ],
            ),
        );
        let moved = matches!(&refused, Ok(tilolang_runtime::InvokeOutcome::Done(_)));
        assert!(
            !moved,
            "a note moved inside its own branch is refused: {refused:?}"
        );
        assert_eq!(parent_of(&ada, &plan), None, "it stayed where it stood");
        assert_eq!(titles(&ada, &notebook), ["Q3 plan", "Meetings"]);
    }

    phase a_branch_copies_with_every_note_under_it;
    {
        let (ada, notebook) = workspace();
        let plan = note(&ada, &notebook, "Q3 plan");
        let meetings = note(&ada, &notebook, "Meetings");
        let monday = note(&ada, &notebook, "Monday");
        move_to(&ada, &notebook, &meetings, Some(&plan), None);
        move_to(&ada, &notebook, &monday, Some(&meetings), None);
        let copy = target(&call(
            &ada,
            "ada",
            NOTES_APP,
            "duplicate",
            vec![Value::resource(&notebook), Value::resource(&plan)],
        ));
        ada.commit();
        assert_eq!(
            titles(&ada, &notebook),
            [
                "Q3 plan", "Meetings", "Monday", "Q3 plan", "Meetings", "Monday"
            ],
            "the copy stands after the branch it copies, with its own in order"
        );
        assert_eq!(parent_of(&ada, &copy), None);
        let copied: Vec<ResourceRef> = notes(&ada, &notebook)
            .into_iter()
            .filter(|note| parent_of(&ada, note) == Some(copy.clone()))
            .collect();
        assert_eq!(copied.len(), 1, "the copy holds a copy of what it held");
        let under: Vec<ResourceRef> = notes(&ada, &notebook)
            .into_iter()
            .filter(|note| parent_of(&ada, note) == Some(copied[0].clone()))
            .collect();
        assert_eq!(under.len(), 1, "and that copy holds its own");
        assert_eq!(title_of(&ada, &under[0]), "Monday");
    }

    phase a_branch_goes_with_every_note_under_it;
    // A note deleted takes every note under it, as one action of the app's: what it held goes with
    // it, and the notes beside it stay.
    {
        let (ada, notebook) = workspace();
        let plan = note(&ada, &notebook, "Q3 plan");
        let meetings = note(&ada, &notebook, "Meetings");
        let monday = note(&ada, &notebook, "Monday");
        note(&ada, &notebook, "Groceries");
        move_to(&ada, &notebook, &meetings, Some(&plan), None);
        move_to(&ada, &notebook, &monday, Some(&meetings), None);
        call(
            &ada,
            "ada",
            NOTES_APP,
            "delete",
            vec![Value::resource(&notebook), Value::resource(&plan)],
        );
        ada.commit();
        assert_eq!(
            titles(&ada, &notebook),
            ["Groceries"],
            "the note and every note under it went, and nothing beside it"
        );
        let _ = (monday, meetings);
    }
}

#[test]
fn a_notes_own_follow_their_titles_when_a_person_sorts_them() {
    let (ada, notebook) = workspace();
    let plan = note(&ada, &notebook, "Q3 plan");
    for title in ["Wednesday", "Monday", "Tuesday"] {
        let child = note(&ada, &notebook, title);
        move_to(&ada, &notebook, &child, Some(&plan), None);
    }
    assert_eq!(
        titles(&ada, &notebook),
        ["Q3 plan", "Wednesday", "Monday", "Tuesday"],
        "they stand in the order they were made"
    );
    call(
        &ada,
        "ada",
        NOTES_APP,
        "sort_children",
        vec![Value::resource(&notebook), Value::resource(&plan)],
    );
    ada.commit();
    assert_eq!(
        titles(&ada, &notebook),
        ["Q3 plan", "Monday", "Tuesday", "Wednesday"],
        "the notes of the branch follow their titles, first to last"
    );
    assert_eq!(
        parent_of(&ada, &notes(&ada, &notebook)[1]),
        Some(plan),
        "and they stay under the note they are of"
    );
}

tilo_test_env::scenario! {
    fn a_tree_row_shows_its_note_and_who_is_at_it;

    phase a_pressed_row_shows_the_note_beside_the_tree;
    // The tree's page is the notebook's own: a row pressed opens the note beside the tree and
    // nothing of the window's, and the tree highlights the note its page shows.
    {
        let (ada, notebook) = workspace();
        let plan = note(&ada, &notebook, "Q3 plan");
        let groceries = note(&ada, &notebook, "Groceries");
        let mut window = ada.view(NOTES_APP);
        window.poll_patches().unwrap();
        let tree = window.tree().first_of_kind("ui.TreeView").expect("the notebook's tree");
        let list = tree.key.clone();
        // No row opens anything of the window's own: the page beside the tree is the view's.
        let len = window.list_len(&list).unwrap_or(0);
        assert!(len >= 2, "the tree shows the notebook's notes");
        for index in 0..len {
            let row = window.row(&list, index).unwrap().cloned().expect("a row");
            let node = row.first_of_kind("ui.TreeViewNode").expect("the row is a tree node");
            assert!(
                matches!(
                    node.props.get("navigates"),
                    Some(Value::Bool(false))
                ),
                "a row opens the note where the tree already shows it: {:?}",
                node.props.get("navigates")
            );
        }
        // The first note is open until a person chooses another, and the tree says so.
        let chosen = |window: &mut ViewInstance| {
            window.poll_patches().unwrap();
            let tree = window.tree().first_of_kind("ui.TreeView").expect("the notebook's tree");
            match tree.props.get("selection") {
                Some(Value::List(items)) => items.iter().map(target).collect::<Vec<_>>(),
                other => panic!("the tree says which note is chosen: {other:?}"),
            }
        };
        assert_eq!(
            chosen(&mut window)
                .iter()
                .map(ResourceRef::id_string)
                .collect::<Vec<_>>(),
            [plan.id_string()],
            "the note the window opened with stands chosen"
        );
        // A press on another row moves the tree's choice with the page beside it.
        window
            .fire_with(&list, "select", Some(&Value::resource(&groceries)))
            .unwrap();
        assert_eq!(
            chosen(&mut window)
                .iter()
                .map(ResourceRef::id_string)
                .collect::<Vec<_>>(),
            [groceries.id_string()],
            "the row the person pressed is the one the page shows"
        );
        // A link or a breadcrumb that shows a note in this window moves the tree's choice to it,
        // rather than pressing a second page over the tree.
        window.show(&groceries).unwrap();
        assert_eq!(
            chosen(&mut window)
                .iter()
                .map(ResourceRef::id_string)
                .collect::<Vec<_>>(),
            [groceries.id_string()],
            "the note the window shows is the one the tree highlights"
        );
    }

    phase a_tree_row_says_who_else_is_at_the_note;
    // Who else is at a note shows on its tree row, as it does on a list's: the notebook's tree reads
    // the lenses on each note and the row says them.
    {
        let (ada, notebook) = workspace();
        let plan = note(&ada, &notebook, "Q3 plan");
        let mut window = ada.view(NOTES_APP);
        window.poll_patches().unwrap();
        // Who the tree's row for the note says is at it, as the tree builds its rows.
        let presence_of = |window: &mut ViewInstance, at: &ResourceRef| {
            window.poll_patches().unwrap();
            let tree = window.tree().first_of_kind("ui.TreeView").expect("the notebook's tree");
            let key = tree.key.clone();
            let len = window.list_len(&key).unwrap_or(0);
            for index in 0..len {
                let Some(row) = window.row(&key, index).unwrap().cloned() else {
                    continue;
                };
                if let Some(node) = row.first_of_kind("ui.TreeViewNode")
                    && matches!(node.props.get("item"), Some(Value::Ref(r)) if r.target.id_string() == at.id_string())
                {
                    return node.props.get("presence").cloned();
                }
            }
            None
        };
        assert_eq!(
            presence_of(&mut window, &plan),
            None,
            "nobody else is at it"
        );
        // Ben has the note open: the tree says so.
        ada.host
            .runtime()
            .set_lenses(&plan.id_string(), &[(Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ben")), false, false)]);
        let shown = presence_of(&mut window, &plan).expect("the row says who is at the note");
        match shown {
            Value::Actor(who) => assert_eq!(who.id(), "ben"),
            other => panic!("the row says who, as a person: {other:?}"),
        }
    }
}

/// Who reacted with each emoji, as the note's page shows it in its header's strip: the emoji and
/// who reacted, sorted so the order two replicas group them in does not matter.
fn reacted_shown(view: &mut ViewInstance) -> Vec<(String, Vec<String>)> {
    view.poll_patches().unwrap();
    let strip = view
        .tree()
        .first_of_kind("ui.Reactions")
        .expect("the note's page shows its reactions");
    assert!(
        strip.events.contains_key("toggle"),
        "a pill is a press: {strip:?}"
    );
    let Some(Value::Map(entries)) = strip.props.get("reactions") else {
        panic!("reactions as a map: {:?}", strip.props);
    };
    let mut shown: Vec<(String, Vec<String>)> = entries
        .iter()
        .map(|(emoji, who)| {
            let Value::List(who) = who else {
                panic!("who reacted, as a set: {who:?}");
            };
            let who = who
                .iter()
                .map(|p| match p {
                    Value::Actor(p) => p.id().to_owned(),
                    other => panic!("an actor: {other:?}"),
                })
                .collect();
            (emoji.as_text().unwrap_or_default().to_owned(), who)
        })
        .collect();
    for (_, who) in &mut shown {
        who.sort();
    }
    shown.sort();
    shown
}

/// Who reacted with each emoji, as the note's `reactions` field holds it.
fn reacted_field(ada: &Replica, note: &ResourceRef) -> Vec<(String, Vec<String>)> {
    let Value::List(entries) = ada.host.runtime().read(note, "reactions").unwrap() else {
        panic!("the reactions are a map");
    };
    let mut held: Vec<(String, Vec<String>)> = entries
        .into_iter()
        .map(|entry| {
            let Value::Tuple(pair) = entry else {
                panic!("a reaction is its emoji and who: {entry:?}");
            };
            let [emoji, who] = pair.as_slice() else {
                panic!("a reaction is its emoji and who: {pair:?}");
            };
            let (Value::Text(emoji), Value::List(who)) = (emoji, who) else {
                panic!("a reaction is its emoji and who: {pair:?}");
            };
            let mut who: Vec<String> = who
                .iter()
                .map(|p| match p {
                    Value::Actor(p) => p.id().to_owned(),
                    other => panic!("an actor: {other:?}"),
                })
                .collect();
            who.sort();
            (emoji.clone(), who)
        })
        .collect();
    held.sort();
    held
}

#[test]
fn two_people_react_to_a_note_and_its_page_shows_who_reacted() {
    let (ada, notebook) = workspace();
    let plan = note(&ada, &notebook, "Q3 plan");
    let ben = ada.fork("ben", &[DISCUSSION, NOTES]);
    let mut ada_page = ada.host.open_resource(&plan, None).unwrap();
    let mut ben_page = ben.host.open_resource(&plan, None).unwrap();
    assert!(
        reacted_shown(&mut ada_page).is_empty(),
        "no reactions yet, and the strip's add control is offered"
    );

    // Both react with the same emoji before either hears of the other's, and Ben with another.
    call(
        &ada,
        "ada",
        NOTES_APP,
        "react",
        vec![Value::resource(&plan), Value::text("👍")],
    );
    ada.commit();
    call(
        &ben,
        "ben",
        NOTES_APP,
        "react",
        vec![Value::resource(&plan), Value::text("👍")],
    );
    call(
        &ben,
        "ben",
        NOTES_APP,
        "react",
        vec![Value::resource(&plan), Value::text("🎉")],
    );
    ben.commit();
    ada.sync_with(&ben);
    let both = vec![
        ("🎉".to_owned(), vec!["ben".to_owned()]),
        ("👍".to_owned(), vec!["ada".to_owned(), "ben".to_owned()]),
    ];
    for view in [&mut ada_page, &mut ben_page] {
        assert_eq!(reacted_shown(view), both, "neither reaction is lost");
    }
    assert_eq!(reacted_field(&ada, &plan), both);

    // Ada's second press takes hers back; Ben's stays, and both replicas show it so.
    call(
        &ada,
        "ada",
        NOTES_APP,
        "react",
        vec![Value::resource(&plan), Value::text("👍")],
    );
    ada.commit();
    ada.sync_with(&ben);
    let bens = vec![
        ("🎉".to_owned(), vec!["ben".to_owned()]),
        ("👍".to_owned(), vec!["ben".to_owned()]),
    ];
    for view in [&mut ada_page, &mut ben_page] {
        assert_eq!(reacted_shown(view), bens, "a second press takes yours back");
    }
    assert_eq!(reacted_field(&ada, &plan), bens);
}

/// A note's body edit is history's like any other field's: the entry says what happened to the
/// body, under it stands the words the edit added, and the bound edit's action id never shows.
#[test]
fn a_note_body_edit_says_what_changed_in_the_body() {
    let (ada, notebook) = workspace();
    let note = note(&ada, &notebook, "Trip to Lisbon");
    let meta = ada.host.package(NOTES_APP).expect("the notes package").meta;
    let body = crate::fixtures::field_id(&meta, "Note", "body");
    ada.edit(
        &note,
        &body,
        &Value::Rich(tilolang_runtime::rich::RichValue::from_text(
            "Pack the map.",
        )),
    );
    ada.commit();
    let versions = ada.versions(&note);
    let last = versions
        .last()
        .expect("the body edit is a version of the note");
    assert_eq!(last.action, "edit-text");
    assert_eq!(
        last.fields,
        vec![body],
        "the version names the field the edit wrote: {last:#?}"
    );

    let viewer = ada.host.viewer().clone();
    let mut history = ada
        .host
        .runtime()
        .open_written_view(
            &viewer,
            tilolang_tilo::instance::WINDOW_HISTORY,
            &viewer,
            vec![Value::resource(&note)],
        )
        .unwrap();
    history.poll_patches().unwrap();
    // Ada's changes a moment apart are one step: it opens to each of them.
    let show = crate::fixtures::nodes(history.tree())
        .into_iter()
        .filter(|node| node.kind == "ui.Button")
        .find(|node| {
            matches!(
                node.props.get("label"),
                Some(Value::Text(label))
                    if label == "Show changes" || label == "tilolang-history-show"
            )
        })
        .map(|node| node.key.clone());
    if let Some(key) = show {
        history.press(&key).unwrap();
        history.poll_patches().unwrap();
    }
    // The entry's sentence leads the moment it was made: `ui.Time` reads it as one paragraph.
    let mut words = crate::tasks::texts(history.tree());
    words.extend(
        crate::fixtures::nodes(history.tree())
            .into_iter()
            .filter_map(|node| match node.props.get("lead") {
                Some(Value::Text(lead)) => Some(lead.clone()),
                _ => None,
            }),
    );
    let said = words.join(" ");
    assert!(
        !said.contains("edit-text") && !said.contains("Edit-text"),
        "a history entry never reads the bound edit's action id: {words:?}"
    );
    assert!(
        words
            .iter()
            .any(|word| word.contains("changed body") || word.contains("tilolang-did-changed")),
        "the entry says what happened to the body: {words:?}"
    );
    assert!(
        said.contains("Pack the map."),
        "the words the edit wrote stand under it: {words:?}"
    );
}
/// Sidebar tag rows and their displayed counts. Unused tags leave the count blank.
fn shown_tags(ada: &Replica) -> Vec<(String, String)> {
    let mut view = ada.view(NOTES_APP);
    view.poll_patches().unwrap();
    crate::fixtures::sections(view.tree())
        .into_iter()
        .filter(|(heading, _)| heading == "Tags")
        .flat_map(|(_, places)| places)
        .map(|(label, count)| (label, count.map(|n| n.to_string()).unwrap_or_default()))
        .collect()
}

/// The count the sidebar shows beside the tag `name`.
fn tag_count(ada: &Replica, name: &str) -> Option<String> {
    shown_tags(ada)
        .into_iter()
        .find(|(label, _)| label == name)
        .map(|(_, count)| count)
}

/// The tag the notebook lists by the name `name`.
fn listed_tag(ada: &Replica, notebook: &ResourceRef, name: &str) -> ResourceRef {
    let tags = match ada.host.runtime().read(notebook, "tags").unwrap() {
        Value::List(items) => items,
        other => panic!("the notebook's tags read as {other:?}"),
    };
    for held in tags {
        let held = target(&held);
        let called = match ada.host.runtime().read(&held, "name").unwrap() {
            Value::Text(called) => called,
            other => panic!("a tag's name reads as {other:?}"),
        };
        if called == name {
            return held;
        }
    }
    panic!("the notebook lists no tag named {name}");
}

/// The tag names a note carries, in the order its set holds them.
fn tags_of(ada: &Replica, note: &ResourceRef) -> Vec<String> {
    match ada.host.runtime().read(note, "tags").unwrap() {
        Value::List(items) => items
            .into_iter()
            .map(|item| match item {
                Value::Text(name) => name,
                other => panic!("a note's tag reads as {other:?}"),
            })
            .collect(),
        other => panic!("a note's tags read as {other:?}"),
    }
}

#[test]
fn untag_uses_the_listed_spelling_without_guessing_between_tags() {
    let (ada, notebook) = workspace();
    let order = note(&ada, &notebook, "Inspect package");
    let other = note(&ada, &notebook, "Restock shelves");
    let apply = |action: &str, item: &ResourceRef, name: &str| {
        ada.call(
            NOTES_APP,
            action,
            vec![Value::resource(item), Value::text(name)],
        );
        ada.commit();
    };
    let rename = |old: &str, new: &str| {
        let tag = listed_tag(&ada, &notebook, old);
        ada.call(
            NOTES_APP,
            "rename_tag",
            vec![
                Value::resource(&notebook),
                Value::resource(&tag),
                Value::text(new),
            ],
        );
        ada.commit();
    };
    apply("tag", &other, "Returns");
    apply("tag", &order, " returns ");
    apply("tag", &order, "Packing");
    rename("Returns", "Equipment log");
    let before = tags_of(&ada, &order);
    assert_eq!(tag_count(&ada, "Equipment log").as_deref(), Some("2"));
    apply("untag", &order, "Returns");
    assert_eq!(tags_of(&ada, &order), before);
    apply("untag", &order, " equipment log ");
    assert_eq!(tags_of(&ada, &order), ["Packing"]);
    assert_eq!(tag_count(&ada, "Equipment log").as_deref(), Some("1"));
    assert_eq!(tags_of(&ada, &other), ["Equipment log"]);
    assert!(ada.undo_last());
    ada.commit();
    assert_eq!(tags_of(&ada, &order), before);
    assert_eq!(tag_count(&ada, "Equipment log").as_deref(), Some("2"));

    // Rename permits distinct spellings. Even a note carrying only one of them
    // must not lose it when the person may mean the other one.
    apply("tag", &order, "Spare");
    rename("Spare", "EQUIPMENT LOG");
    let meta = ada.host.package(NOTES_APP).unwrap().meta;
    let id = crate::fixtures::action_id(&meta, "untag");
    for (item, name, reason) in [
        (&order, "  ", "A tag needs a name"),
        (&order, "equipment log", "Use the exact tag name"),
        (&other, "equipment log", "Use the exact tag name"),
    ] {
        let held = tags_of(&ada, item);
        let result = ada.host.runtime().invoke_action(
            &Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
            (id.as_str(), vec![Value::resource(item), Value::text(name)]),
        );
        assert!(format!("{result:?}").contains(reason), "{result:?}");
        assert_eq!(tags_of(&ada, item), held);
    }
    apply("untag", &order, "Equipment log");
    let remaining = tags_of(&ada, &order);
    assert_eq!(remaining.len(), 2);
    assert!(remaining.iter().any(|name| name == "EQUIPMENT LOG"));
    assert!(remaining.iter().any(|name| name == "Packing"));
    assert_eq!(tags_of(&ada, &other), ["Equipment log"]);
}

#[test]
fn untag_needs_the_chip_spelling_if_a_rename_raced_its_attachment() {
    let (ada, notebook) = workspace();
    let item = note(&ada, &notebook, "Check the canoe");
    let listed = target(&ada.call(
        NOTES_APP,
        "new_tag",
        vec![Value::resource(&notebook), Value::text("Equipment log")],
    ));
    ada.commit();
    let ben = ada.fork("ben", &[DISCUSSION, NOTES]);
    ada.call(
        NOTES_APP,
        "rename_tag",
        vec![
            Value::resource(&notebook),
            Value::resource(&listed),
            Value::text("EQUIPMENT LOG"),
        ],
    );
    ada.commit();
    ben.call(
        NOTES_APP,
        "tag",
        vec![Value::resource(&item), Value::text("Equipment log")],
    );
    ben.commit();
    ada.sync_with(&ben);
    assert_eq!(listed_tag(&ada, &notebook, "EQUIPMENT LOG"), listed);
    assert_eq!(tags_of(&ada, &item), ["Equipment log"]);
    assert_eq!(tags_of(&ben, &item), ["Equipment log"]);

    let meta = ada.host.package(NOTES_APP).unwrap().meta;
    let id = crate::fixtures::action_id(&meta, "untag");
    let args = |name: &str| vec![Value::resource(&item), Value::text(name)];
    let error = ada
        .host
        .runtime()
        .invoke_action(ada.host.viewer(), (id.as_str(), args("equipment log")))
        .unwrap_err();
    assert!(error.to_string().contains("Use the exact tag name"));
    assert_eq!(ada.commit(), 0);
    assert_eq!(tags_of(&ada, &item), ["Equipment log"]);

    ada.call(NOTES_APP, "untag", args("Equipment log"));
    assert!(ada.commit() > 0);
    assert!(tags_of(&ada, &item).is_empty());
    assert_eq!(listed_tag(&ada, &notebook, "EQUIPMENT LOG"), listed);
    assert!(ada.undo_last());
    ada.commit();
    assert_eq!(tags_of(&ada, &item), ["Equipment log"]);
}

#[test]
fn untag_by_name_undoes_only_the_requested_notes_change() {
    let (ada, notebook) = workspace();
    let left = note(&ada, &notebook, "Seed tray");
    let right = note(&ada, &notebook, "Seed tray");
    assert_ne!(left, right);
    for item in [&left, &right] {
        ada.call(
            NOTES_APP,
            "tag",
            vec![Value::resource(item), Value::text("Frühbeet")],
        );
    }
    ada.commit();
    let listed = listed_tag(&ada, &notebook, "Frühbeet");
    let id = left.id_string();
    let untag = ada
        .host
        .published_action(&format!("tl:{NOTES_APP}:{id}"), "untag")
        .unwrap();
    let remove = |name: &str| {
        ada.carry(
            NOTES_APP,
            "tl.so.tilo.notes.Note",
            &untag.id,
            Some(&id),
            serde_json::json!({"tag": name}).as_object().unwrap(),
            None,
            None,
        )
        .unwrap();
    };

    let before = ada.versions(&left).len();
    remove("  FRÜHbeet ");
    assert!(tags_of(&ada, &left).is_empty());
    assert!(ada.commit() > 0);
    assert_eq!(tags_of(&ada, &right), ["Frühbeet"]);
    let after = ada.versions(&left);
    assert_eq!(after.len(), before + 1);
    let change = after.last().unwrap().invocation.as_deref().unwrap();

    // A retry and a name nobody has used must leave nothing new to undo.
    remove("Frühbeet");
    remove("Unlisted");
    assert_eq!(ada.commit(), 0);
    assert_eq!(ada.versions(&left).len(), after.len());
    ada.call(
        NOTES_APP,
        "untag",
        vec![Value::resource(&right), Value::text("Frühbeet")],
    );
    assert!(ada.commit() > 0);
    assert!(tags_of(&ada, &right).is_empty());

    let undo = || ada.host.store().undo_own(change, ada.host.viewer());
    undo().unwrap();
    assert!(ada.commit() > 0);
    assert_eq!(tags_of(&ada, &left), ["Frühbeet"]);
    assert!(tags_of(&ada, &right).is_empty());
    assert_eq!(listed_tag(&ada, &notebook, "Frühbeet"), listed);
    assert!(undo().is_err());
    assert_eq!(ada.commit(), 0);
}

#[test]
fn untag_does_not_guess_between_concurrently_listed_equal_names() {
    let (ada, notebook) = workspace();
    let east = note(&ada, &notebook, "East bench");
    let west = note(&ada, &notebook, "West bench");
    let ben = ada.fork("ben", &[DISCUSSION, NOTES]);
    let attach = |owner: &Replica, item: &ResourceRef| {
        owner.call(
            NOTES_APP,
            "tag",
            vec![Value::resource(item), Value::text("Linen")],
        );
        owner.commit();
        listed_tag(owner, &notebook, "Linen")
    };
    let first = attach(&ada, &east);
    let second = attach(&ben, &west);
    assert_ne!(first, second);
    ada.sync_with(&ben);

    let listed = || {
        let Value::List(entries) = ada.host.runtime().read(&notebook, "tags").unwrap() else {
            panic!("the notebook must list its tags");
        };
        entries.iter().map(target).collect::<Vec<_>>()
    };
    let both = listed();
    assert_eq!(both.len(), 2);
    assert!(both.contains(&first) && both.contains(&second));
    let meta = ada.host.package(NOTES_APP).unwrap().meta;
    let id = crate::fixtures::action_id(&meta, "untag");
    let args = |name: &str| vec![Value::resource(&east), Value::text(name)];
    let error = ada
        .host
        .runtime()
        .invoke_action(ada.host.viewer(), (id.as_str(), args("linen")))
        .unwrap_err();
    assert!(error.to_string().contains("Use the exact tag name"));
    assert_eq!(ada.commit(), 0);
    assert_eq!(tags_of(&ada, &east), ["Linen"]);
    assert_eq!(tags_of(&ada, &west), ["Linen"]);
    assert_eq!(listed(), both);

    // The note carries one exact text label. Removing it edits neither catalogue record.
    ada.call(NOTES_APP, "untag", args("Linen"));
    assert!(ada.commit() > 0);
    assert!(tags_of(&ada, &east).is_empty());
    assert_eq!(tags_of(&ada, &west), ["Linen"]);
    assert_eq!(listed(), both);
}

#[test]
fn first_tag_on_a_parent_leaves_its_child_untagged() {
    let (ada, notebook) = workspace();
    let trip = note(&ada, &notebook, "Trip to Lisbon");
    let child = target(&call(
        &ada,
        "ada",
        NOTES_APP,
        "new_child",
        vec![Value::resource(&trip), Value::text("")],
    ));
    ada.commit();
    assert!(shown_tags(&ada).is_empty());

    let tag = |name: &str| {
        call(
            &ada,
            "ada",
            NOTES_APP,
            "tag",
            vec![Value::resource(&trip), Value::text(name)],
        );
        ada.commit();
        assert_eq!(tags_of(&ada, &trip), ["travel"]);
        assert!(tags_of(&ada, &child).is_empty());
        assert_eq!(shown_tags(&ada), [("travel".to_owned(), "1".to_owned())]);
        listed_tag(&ada, &notebook, "travel")
    };
    let first = tag("travel");
    assert_eq!(tag(" Travel "), first);
}

#[test]
fn the_notebook_names_renames_and_deletes_the_tags_its_notes_carry() {
    let (ada, notebook) = workspace();
    let trip = note(&ada, &notebook, "Trip to Lisbon");
    let groceries = note(&ada, &notebook, "Groceries");

    // A name tags both notes and is listed once, in the spelling the notebook took first.
    for (n, name) in [(&trip, "travel"), (&groceries, "Travel")] {
        call(
            &ada,
            "ada",
            NOTES_APP,
            "tag",
            vec![Value::resource(n), Value::text(name)],
        );
    }
    ada.commit();
    let travel = listed_tag(&ada, &notebook, "travel");
    assert_eq!(tags_of(&ada, &trip), ["travel"]);
    assert_eq!(tags_of(&ada, &groceries), ["travel"]);
    assert_eq!(
        tag_count(&ada, "travel"),
        Some("2".to_owned()),
        "the sidebar lists it once, counting the two notes that carry it"
    );

    // Keep the filtered page open while another action changes the tag.
    let mut view = ada.view(NOTES_APP);
    view.poll_patches().unwrap();
    let list = view
        .tree()
        .of_kind("ui.NavList")
        .into_iter()
        .find(|list| !crate::fixtures::sections(list).is_empty())
        .unwrap();
    let key = list.of_kind("ui.NavItem")[0].props["key"].clone();
    view.fire_with(&list.key.clone(), "select", Some(&key))
        .unwrap();
    view.poll_patches().unwrap();
    let page_says = |view: &ViewInstance, name: &str| {
        view.tree()
            .of_kind("ui.Text")
            .iter()
            .any(|node| node.props.get("value") == Some(&Value::text(name)))
    };
    assert!(page_says(&view, "travel"));

    // Renaming the tag renames it on every note that carries it.
    call(
        &ada,
        "ada",
        NOTES_APP,
        "rename_tag",
        vec![
            Value::resource(&notebook),
            Value::resource(&travel),
            Value::text("journeys"),
        ],
    );
    ada.commit();
    view.poll_patches().unwrap();
    assert!(page_says(&view, "journeys"));
    assert_eq!(tags_of(&ada, &trip), ["journeys"]);
    assert_eq!(tags_of(&ada, &groceries), ["journeys"]);
    assert_eq!(
        tag_count(&ada, "journeys"),
        Some("2".to_owned()),
        "the list reads the name the tag has now"
    );

    // Deleting the tag takes it off every note and out of the list.
    call(
        &ada,
        "ada",
        NOTES_APP,
        "delete_tag",
        vec![Value::resource(&notebook), Value::resource(&travel)],
    );
    ada.commit();
    assert!(
        tags_of(&ada, &trip).is_empty(),
        "the note carries it no more"
    );
    assert!(
        shown_tags(&ada)
            .iter()
            .all(|(label, _)| label != "journeys"),
        "a deleted tag is nowhere in the list"
    );
}

/// New tag makes a tag the sidebar lists before any note carries it, under the name the person
/// typed without its spaces; asking for the same name again gives the tag already there.
#[test]
fn a_new_tag_is_listed_before_a_note_carries_it_and_made_once() {
    let (ada, notebook) = workspace();
    assert!(shown_tags(&ada).is_empty(), "a new notebook lists no tags");
    let made = call(
        &ada,
        "ada",
        NOTES_APP,
        "new_tag",
        vec![Value::resource(&notebook), Value::text("  reading ")],
    );
    ada.commit();
    assert_eq!(
        shown_tags(&ada),
        [("reading".to_owned(), String::new())],
        "the sidebar lists the new tag, on no note yet"
    );
    let again = call(
        &ada,
        "ada",
        NOTES_APP,
        "new_tag",
        vec![Value::resource(&notebook), Value::text("reading")],
    );
    ada.commit();
    assert_eq!(
        target(&again),
        target(&made),
        "the same name gives the same tag"
    );
    let book = note(&ada, &notebook, "A book to read");
    call(
        &ada,
        "ada",
        NOTES_APP,
        "tag",
        vec![Value::resource(&book), Value::text("reading")],
    );
    ada.commit();
    assert_eq!(
        shown_tags(&ada),
        [("reading".to_owned(), "1".to_owned())],
        "a note given the tag is counted under the one tag"
    );
}

/// A reference or none, as an action's `Option<T>` parameter takes it.
fn opt(of: Option<&ResourceRef>) -> Value {
    match of {
        Some(held) => Value::Opt(Some(Box::new(Value::resource(held)))),
        None => Value::none(),
    }
}

#[test]
fn a_new_note_takes_a_parent_and_a_place_among_the_notes_there() {
    let (ada, notebook) = workspace();
    let plan = note(&ada, &notebook, "Q3 plan");
    note(&ada, &notebook, "Meetings");

    // A note made under the plan comes after the plan and the notes it already holds, not at
    // the foot of the tree.
    let monday = target(&call(
        &ada,
        "ada",
        NOTES_APP,
        "new_note",
        vec![
            Value::resource(&notebook),
            Value::text("Monday"),
            Value::text("The sync bug."),
            opt(Some(&plan)),
            opt(None),
        ],
    ));
    ada.commit();
    assert_eq!(parent_of(&ada, &monday), Some(plan.clone()));
    assert_eq!(
        titles(&ada, &notebook),
        ["Q3 plan", "Monday", "Meetings"],
        "under the plan, after it and its own"
    );

    // A caller that names the note it belongs after lands there, under the same parent.
    let tuesday = target(&call(
        &ada,
        "ada",
        NOTES_APP,
        "new_note",
        vec![
            Value::resource(&notebook),
            Value::text("Tuesday"),
            Value::text(""),
            opt(Some(&plan)),
            opt(Some(&monday)),
        ],
    ));
    ada.commit();
    assert_eq!(parent_of(&ada, &tuesday), Some(plan));
    assert_eq!(
        titles(&ada, &notebook),
        ["Q3 plan", "Monday", "Tuesday", "Meetings"]
    );
}

#[test]
fn a_picture_is_added_to_a_note_with_its_description() {
    let (ada, notebook) = workspace();
    let garden = note(&ada, &notebook, "Garden");
    // The picture's bytes are the content store's; what the note keeps is their address.
    let hash = "0".repeat(64);
    let picture = Value::file(tilolang_runtime::blob::FileValue::new(
        "fox.png",
        "image/png",
        4,
        hash,
    ));
    call(
        &ada,
        "ada",
        NOTES_APP,
        "insert_image",
        vec![
            Value::resource(&garden),
            picture,
            Value::text("A fox [in] the (snow)"),
        ],
    );
    ada.commit();
    let exported = match call(
        &ada,
        "ada",
        NOTES_APP,
        "export_markdown",
        vec![Value::resource(&garden)],
    ) {
        Value::Text(text) => text,
        other => panic!("a note exports as text: {other:?}"),
    };
    assert!(
        exported.contains("![A fox  in  the  snow ]("),
        "the picture keeps the description it was given, and nothing in it ends the picture: {exported}"
    );
    assert!(exported.contains("Garden/images/fox.png"), "{exported}");
}

#[test]
fn a_note_is_searched_by_its_own_words_and_answers_where_they_are() {
    let (ada, notebook) = workspace();
    let made = target(&call(
        &ada,
        "ada",
        NOTES_APP,
        "new_note",
        vec![
            Value::resource(&notebook),
            Value::text("Packing"),
            Value::text("- passport\n- charger\n\nPack the charger cable."),
            opt(None),
            opt(None),
        ],
    ));
    ada.commit();
    let found = call(
        &ada,
        "ada",
        NOTES_APP,
        "find_text",
        vec![Value::resource(&made), Value::text("CHARGER")],
    );

    let meta = ada.host.package(NOTES_APP).unwrap().meta;
    let found_ty = meta
        .types
        .iter()
        .find(|ty| ty.name == "Found")
        .expect("the found type");
    let id_of = |name: &str| {
        found_ty
            .fields
            .iter()
            .find(|field| field.name == name)
            .unwrap_or_else(|| panic!("a field {name}"))
            .id
            .clone()
    };
    let (at_id, words_id) = (id_of("at"), id_of("words"));
    let mut matches: Vec<(i64, String)> = Vec::new();
    match found {
        Value::List(items) => {
            for item in items {
                let Value::Rec(rec) = item else {
                    panic!("a match is a Found");
                };
                let at = match rec.fields.get(&at_id) {
                    Some(Value::Int(at)) => *at,
                    other => panic!("a match's paragraph reads as {other:?}"),
                };
                let words = match rec.fields.get(&words_id) {
                    Some(Value::Text(words)) => words.clone(),
                    other => panic!("a match's words read as {other:?}"),
                };
                matches.push((at, words));
            }
        }
        other => panic!("a search answers its matches as a list: {other:?}"),
    }
    assert_eq!(
        matches,
        [
            (2, "charger".to_owned()),
            (3, "Pack the charger cable.".to_owned()),
        ],
        "each paragraph holding the words, in the note's order, the case of the words aside"
    );
}

/// What the device's clipboard keeps: the media type and bytes last copied.
type Held = std::rc::Rc<std::cell::RefCell<Option<(String, Vec<u8>)>>>;

/// The person's clipboard, as a device answers it: what was copied, or a copy it refused.
#[derive(Clone, Default)]
struct Clipboard {
    held: Held,
    refuses: std::rc::Rc<std::cell::Cell<bool>>,
}

impl Clipboard {
    fn held(&self) -> Option<(String, Vec<u8>)> {
        self.held.borrow().clone()
    }

    fn refuse(&self, refuses: bool) {
        self.refuses.set(refuses);
    }
}

impl tilolang_runtime::clipboard::ClipboardHost for Clipboard {
    fn copy(&self, mime: &str, bytes: &[u8]) -> bool {
        if self.refuses.get() {
            return false;
        }
        *self.held.borrow_mut() = Some((mime.to_owned(), bytes.to_vec()));
        true
    }

    fn paste(&self, _types: &[&str]) -> Option<(String, Vec<u8>)> {
        self.held()
    }
}

/// A note's link goes onto the person's clipboard, and a device whose clipboard took no copy says
/// why rather than the note reading as copied.
#[test]
fn a_note_link_is_copied_or_says_the_clipboard_is_not_available() {
    let (ada, notebook) = workspace();
    let plan = note(&ada, &notebook, "Q3 plan");
    let clipboard = Clipboard::default();
    ada.host.runtime().set_clipboard(clipboard.clone());

    call(
        &ada,
        "ada",
        NOTES_APP,
        "copy_link",
        vec![Value::resource(&plan)],
    );
    assert_eq!(
        clipboard.held(),
        Some(("text/plain".to_owned(), b"[[Q3 plan]]".to_vec())),
        "the note's wiki link is the person's copy"
    );
    assert_eq!(
        ada.read(&notebook, "notice"),
        Value::text("Copied link to Q3 plan")
    );

    clipboard.refuse(true);
    call(
        &ada,
        "ada",
        NOTES_APP,
        "copy_link",
        vec![Value::resource(&plan)],
    );
    assert_eq!(
        ada.read(&notebook, "notice"),
        Value::text("Link not copied: the clipboard isn't available"),
        "a copy the device refused is said, never read as copied"
    );
}

#[cfg(test)]
mod ported {
    use std::cell::RefCell;
    use std::rc::Rc;

    use crate::common::*;
    use tilolang_runtime::blob::FileValue;
    use tilolang_runtime::delegate::{Invocation, Invoked, Invoker};
    use tilolang_runtime::rich::RichValue;
    use tilolang_runtime::{
        EditOutcome, InvokeOutcome, ResourceRef, Runtime, UiNode, Value, ViewInstance,
    };

    const SOURCE: &str = include_str!("../../../../apps/tl/notes/app.tl");
    const DISCUSSION: &str = include_str!("../../../../apps/tl/discussion/app.tl");

    /// A PNG of one colour: what a page that shows a picture keeps beside it.
    fn png() -> Vec<u8> {
        // A 2x2 PNG, written out here so the test needs no image library.
        const PIXELS: &[u8] = &[
            0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H',
            b'D', b'R', 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x72, 0xb6, 0x0d, 0x24, 0x00, 0x00, 0x00, 0x16, b'I', b'D', b'A', b'T', 0x78,
            0x9c, 0x63, 0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x00, 0x00, 0x00, 0x08, 0x00,
            0x01, 0x2c, 0x0a, 0x0b, 0x4e, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xae,
            0x42, 0x60, 0x82,
        ];
        PIXELS.to_vec()
    }

    struct Notes {
        rt: Runtime,
        app: App,
        nb: ResourceRef,
        /// The device whose files the notebook reads, as a person's own store holds them.
        device: Files,
        clipboard: Clipboard,
        /// What the workspace's clock says: when a note is made, and when it is written since.
        clock: Rc<RefCell<String>>,
    }

    impl Reads for Notes {
        fn rt(&self) -> &Runtime {
            &self.rt
        }
    }

    impl Notes {
        fn new() -> Self {
            Self::at("2026-06-30T08:00:00Z")
        }

        /// A notebook whose clock says `now`.
        fn at(now: &str) -> Self {
            let authority = TestAuthority::new();
            let rt = Runtime::new(device_store(), authority.clone()).unwrap();
            let device = Files::default();
            rt.set_blobs(device.clone());
            let clipboard = Clipboard::default();
            rt.set_clipboard(clipboard.clone());
            let clock = Rc::new(RefCell::new(now.to_owned()));
            let reading = Rc::clone(&clock);
            rt.set_clock(move || reading.borrow().clone());
            let discussion = App::compile(DISCUSSION, &[]);
            discussion.load(&rt);
            let app = App::compile(SOURCE, &[discussion.meta().clone()]);
            // The app's code is trusted and the clipboard granted to it, as a person's press of
            // Copy note link in its window grants it.
            authority.trust(&app.load(&rt));
            authority.grant_outside(&app.action("copy_link"));
            // The notebook is the app's root, as the window a person opens on it holds it: an
            // action that names `root Notebook` and one given the notebook act on one resource.
            let nb = rt.create_root("Notebook").unwrap();
            Self {
                rt,
                app,
                nb,
                device,
                clipboard,
                clock,
            }
        }

        /// A page of a service imported as the file `name`, saying who wrote it and where it is
        /// read: the note it made, or the one it made already.
        fn import_page(
            &self,
            name: &str,
            text: &str,
            by: &str,
            service: &str,
            page: &str,
        ) -> ResourceRef {
            let file = Value::file(self.device.keeping(name, "text/markdown", text.as_bytes()));
            returned_ref(self.call(
                "import_page",
                vec![
                    Value::resource(&self.nb),
                    file,
                    Value::text(by),
                    Value::text(service),
                    Value::text(page),
                    Value::text("2025-08-01T10:00:00Z"),
                    Value::text("2025-09-01T10:00:00Z"),
                ],
            ))
        }

        /// The Markdown file `name` imported by the person's own File menu: no service's words.
        fn import_file(&self, name: &str, text: &str) -> ResourceRef {
            let file = Value::file(self.device.keeping(name, "text/markdown", text.as_bytes()));
            returned_ref(self.call("import_markdown", vec![Value::resource(&self.nb), file]))
        }

        /// What `field` of `note` says, as text.
        fn said_of(&self, note: &ResourceRef, field: &str) -> String {
            match self.rt.read(note, field).unwrap() {
                Value::Text(said) => said,
                other => panic!("{field} reads {other:?}"),
            }
        }

        /// The clock reads `now` from here on: a change made now is later than those before it.
        fn set_clock(&self, now: &str) {
            now.clone_into(&mut self.clock.borrow_mut());
        }

        fn call(&self, action: &str, args: Vec<Value>) -> InvokeOutcome {
            let id = self.app.action(action);
            self.rt.invoke_action(&me(), (id.as_str(), args)).unwrap()
        }

        fn new_note(&self) -> ResourceRef {
            returned_ref(self.call("new_note", vec![Value::resource(&self.nb)]))
        }

        fn child_of(&self, parent: &ResourceRef) -> ResourceRef {
            returned_ref(self.call("new_child", vec![Value::resource(parent)]))
        }

        fn titled(&self, title: &str) -> ResourceRef {
            let note = self.new_note();
            self.call("retitle", vec![Value::resource(&note), Value::text(title)]);
            note
        }

        /// The notebook's window, its rows built as a host shows them: the tree holds the rows
        /// the window asked for, and none other.
        fn shown(&self) -> ViewInstance {
            self.rt
                .open_view(
                    &me(),
                    &self.app.view("notebook"),
                    vec![Value::resource(&self.nb)],
                )
                .unwrap()
        }

        /// The notebook's window, every row of its tree drawn.
        fn window(&self) -> ViewInstance {
            let mut view = self
                .rt
                .open_view(
                    &me(),
                    &self.app.view("notebook"),
                    vec![Value::resource(&self.nb)],
                )
                .unwrap();
            // These checks read the whole tree, as a host that draws every row does.
            view.set_lazy_rows(false).unwrap();
            view
        }

        fn parent_of(&self, note: &ResourceRef) -> Option<ResourceRef> {
            match self.rt.read(note, "parent").unwrap() {
                Value::Opt(Some(held)) => match *held {
                    Value::Ref(r) => Some(ResourceRef::clone(&r.target)),
                    other => panic!("a parent is a note, not {other:?}"),
                },
                Value::Opt(None) => None,
                other => panic!("parent reads {other:?}"),
            }
        }

        fn title_of(&self, note: &ResourceRef) -> String {
            match self.rt.read(note, "title").unwrap() {
                Value::Text(title) => title,
                other => panic!("title reads {other:?}"),
            }
        }

        /// Import the archive `file` as notes, as the notebook's File menu does.
        fn import(&self, file: &FileValue) {
            self.call(
                "import_archive",
                vec![Value::resource(&self.nb), Value::file(file.clone())],
            );
        }

        /// Every note the notebook holds, by the tree the window shows them in.
        fn notes(&self) -> Vec<ResourceRef> {
            of_kind(the_tree(&self.window()), "ui.TreeViewNode")
                .into_iter()
                .filter_map(|node| match node.props.get("item") {
                    Some(Value::Ref(r)) => Some(ResourceRef::clone(&r.target)),
                    _ => None,
                })
                .collect()
        }

        /// The titles of every note, in the order the tree shows them.
        fn titles(&self) -> Vec<String> {
            self.notes()
                .iter()
                .map(|note| self.title_of(note))
                .collect()
        }

        fn note_titled(&self, title: &str) -> ResourceRef {
            self.notes()
                .into_iter()
                .find(|note| self.title_of(note) == title)
                .unwrap_or_else(|| panic!("no note titled {title}"))
        }

        fn body_of(&self, note: &ResourceRef) -> RichValue {
            match self.rt.read(note, "body").unwrap() {
                Value::Rich(body) => body,
                other => panic!("body reads {other:?}"),
            }
        }

        /// The pictures the note keeps, each by the address of its bytes and the name it came
        /// in as: a map reads as its entries, each a pair.
        fn images_of(&self, note: &ResourceRef) -> Vec<(Value, Value)> {
            match self.rt.read(note, "images").unwrap() {
                Value::List(entries) => entries
                    .into_iter()
                    .filter_map(|entry| match entry {
                        Value::Tuple(fields) if fields.len() == 2 => {
                            let mut fields = fields.into_iter();
                            Some((fields.next()?, fields.next()?))
                        }
                        _ => None,
                    })
                    .collect(),
                other => panic!("images reads {other:?}"),
            }
        }

        /// The notes the body of `note` refers to, by the ids of the notes they name.
        fn linked_ids(&self, note: &ResourceRef) -> Vec<String> {
            self.body_of(note)
                .references()
                .iter()
                .filter(|reference| reference.as_resource().is_some())
                .filter_map(tilolang_runtime::rich::resource_id)
                .map(str::to_owned)
                .collect()
        }
    }

    /// The tree the window's sidebar is: the shelf of pinned notes, when it stands, is the
    /// first of the sidebar's trees and the notes are the last.
    fn the_tree(view: &ViewInstance) -> &UiNode {
        of_kind(view.tree(), "ui.TreeView")
            .last()
            .copied()
            .unwrap_or_else(|| panic!("no tree in\n{}", dump(view.tree())))
    }

    /// What the part `name` of the window's shell holds: a pane of it.
    fn part<'a>(shell: &'a UiNode, name: &str) -> &'a UiNode {
        shell
            .children
            .iter()
            .find(|child| {
                child.kind == "part" && child.props.get("name") == Some(&Value::text(name))
            })
            .unwrap_or_else(|| panic!("no {name} in\n{}", dump(shell)))
    }

    /// The notes the window's tree draws, in its order.
    fn labels(view: &ViewInstance) -> Vec<String> {
        of_kind(the_tree(view), "ui.TreeViewNode")
            .iter()
            .map(|node| text_prop(node, "label"))
            .collect()
    }

    /// The tree node of the note with this title.
    fn node_titled<'a>(view: &'a ViewInstance, title: &str) -> &'a UiNode {
        of_kind(the_tree(view), "ui.TreeViewNode")
            .into_iter()
            .find(|node| text_prop(node, "label") == title)
            .unwrap_or_else(|| panic!("no node {title} in\n{}", dump(view.tree())))
    }

    /// Whether the tree node's flag `name` is set: a node says it as a boolean or as one.
    fn flag(node: &UiNode, name: &str) -> bool {
        match node.props.get(name) {
            Some(Value::Bool(flag)) => *flag,
            Some(Value::Int(number)) => *number != 0,
            _ => false,
        }
    }

    /// The note a node's prop `name` names, when it names one.
    fn note_prop(node: &UiNode, name: &str) -> Option<ResourceRef> {
        match node.props.get(name) {
            Some(Value::Ref(r)) => Some(ResourceRef::clone(&r.target)),
            Some(Value::Opt(Some(held))) => match &**held {
                Value::Ref(r) => Some(ResourceRef::clone(&r.target)),
                other => panic!("{name} names a note, not {other:?}"),
            },
            Some(Value::Opt(None)) | None => None,
            Some(other) => panic!("{name} reads {other:?}"),
        }
    }

    /// The parent a tree node names, as the tree indents it.
    fn parent_of_node(node: &UiNode) -> Option<ResourceRef> {
        match node.props.get("parent") {
            Some(Value::Ref(r)) => Some(ResourceRef::clone(&r.target)),
            Some(Value::Opt(Some(held))) => match &**held {
                Value::Ref(r) => Some(ResourceRef::clone(&r.target)),
                other => panic!("a node's parent is a note, not {other:?}"),
            },
            _ => None,
        }
    }

    /// The note a tree node names as the one just before it under the same parent: the place
    /// its actions get and the row `Tab` indents it under.
    fn above_of_node(node: &UiNode) -> Option<ResourceRef> {
        match node.props.get("above") {
            Some(Value::Ref(r)) => Some(ResourceRef::clone(&r.target)),
            Some(Value::Opt(Some(held))) => match &**held {
                Value::Ref(r) => Some(ResourceRef::clone(&r.target)),
                other => panic!("a node's row above is a note, not {other:?}"),
            },
            _ => None,
        }
    }

    /// Tell the tree of a move: `event` is how the note `moved` lands — `drop` just before the
    /// row `at`, `into` at the end of its own, `after` past it and all it holds — and `at` is
    /// none where it lands at the end of the top level.
    fn move_on(view: &ViewInstance, event: &str, moved: &ResourceRef, at: Option<&ResourceRef>) {
        let key = the_tree(view).key.clone();
        // The row it lands at is the place the move's parameter holds, an option: some row, or
        // none at the end of the top level.
        let at = at.map_or_else(Value::none, |at| Value::some(Value::resource(at)));
        view.fire_with(
            &key,
            event,
            Some(&Value::List(vec![Value::resource(moved), at])),
        )
        .unwrap();
    }

    /// The key a navigation row states as the place it stands under, when it states one.
    fn parent_key(row: &UiNode) -> Option<String> {
        match row.props.get("parent") {
            Some(Value::Opt(Some(held))) => match &**held {
                Value::Text(key) => Some(key.clone()),
                other => panic!("a row's parent is a key, not {other:?}"),
            },
            Some(Value::Text(key)) => Some(key.clone()),
            _ => None,
        }
    }

    /// The places a note's line says it stands in, the outermost first: the trail's segments,
    /// the note itself last.
    fn trail(view: &ViewInstance) -> Vec<String> {
        of_kind(view.tree(), "ui.BreadcrumbSegment")
            .iter()
            .map(|segment| text_prop(segment, "label"))
            .collect()
    }

    /// The moments the window shows as how long ago they were, in the order it shows them.
    fn moments(view: &ViewInstance) -> Vec<String> {
        of_kind(view.tree(), "ui.Time")
            .iter()
            .map(|moment| text_prop(moment, "at"))
            .collect()
    }

    /// What the window says in words, in the order it says them.
    fn said(view: &ViewInstance) -> Vec<String> {
        of_kind(view.tree(), "ui.Text")
            .iter()
            .map(|text| text_prop(text, "value"))
            .collect()
    }

    /// The note page's own line under the title, as the words it says: the facts, and the
    /// words of the path among them.
    fn line_says(view: &ViewInstance, word: &str) -> bool {
        said(view).iter().any(|said| said == word)
    }

    /// What a person arrives with, dropped on the notebook or chosen from its File menu: a
    /// Markdown file, a folder of Markdown pages, a Notion export, pages with pictures, and a
    /// migration from a wiki. Each zip comes in as the notebook's tree — a page under the page
    /// whose folder it stood in — with the links between its pages kept as links between notes,
    /// the pictures it shows kept with the note, and a database exported beside a page a table
    /// at it. Importing the same pages again makes no second note.
    #[test]
    #[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
    fn what_a_person_arrives_with_comes_in_as_the_tree_it_was() {
        let n = Notes::new();

        // A file dropped anywhere on the notebook reaches it as the window hands it over: its
        // name, its media type and where its bytes are kept, never a path the app's process
        // cannot read. A Markdown file comes in as a note, and an archive as its pages.
        let errands = n.device.keeping(
            "Errands.md",
            "text/markdown",
            b"# Errands\n\nBread, then the post office.\n",
        );
        // The notebook's own export shape: `Plan.md`, a page under its folder, and that page's
        // own with a link back up to the one it stands in.
        let folder = n.device.archive(
            "Notes.zip",
            &[
                (
                    "Plan.md",
                    "# Plan\n\nShip the offline editor. See [the standups](Plan/Standups.md).\n"
                        .as_bytes(),
                ),
                (
                    "Plan/Standups.md",
                    "# Standups\n\nTen minutes, every morning.\n\n[Monday](Standups/Monday.md)\n"
                        .as_bytes(),
                ),
                (
                    "Plan/Standups/Monday.md",
                    "# Monday\n\nAda is on the sync bug. Back to [the plan](../../Plan.md).\n"
                        .as_bytes(),
                ),
            ],
        );
        let view = n.window();
        let shell = of_kind(view.tree(), "ui.NavShell")
            .into_iter()
            .next()
            .expect("the notebook is a shell");
        assert!(
            shell.events.contains_key("drop"),
            "the notebook takes a file dropped anywhere on it"
        );
        let shell = shell.key.clone();
        view.fire_with(
            &shell,
            "drop",
            Some(&Value::List(vec![Value::file(errands)])),
        )
        .expect("the notebook takes the dropped file");
        assert_eq!(
            n.titles(),
            ["Errands"],
            "the Markdown file came in as a note"
        );
        view.fire_with(
            &shell,
            "drop",
            Some(&Value::List(vec![Value::file(folder.clone())])),
        )
        .expect("the notebook takes the dropped archive");
        assert_eq!(
            n.titles(),
            ["Errands", "Plan", "Standups", "Monday"],
            "the archive's pages came in beside the note the file made, one note per page"
        );
        let plan = n.note_titled("Plan");
        let standups = n.note_titled("Standups");
        let monday = n.note_titled("Monday");
        assert_eq!(
            n.parent_of(&standups),
            Some(ResourceRef::clone(&plan)),
            "a page stands under the page whose folder it was written in"
        );
        assert_eq!(n.parent_of(&monday), Some(ResourceRef::clone(&standups)));
        assert_eq!(n.parent_of(&plan), None);
        // A link to a page of the archive is the reference to the note that page made, wherever
        // the reader of the file is: the note opens, it is not a web address.
        assert_eq!(
            n.linked_ids(&plan),
            vec![standups.id_string()],
            "the link to the standups names their note"
        );
        assert_eq!(n.linked_ids(&standups), vec![monday.id_string()]);
        assert_eq!(
            n.linked_ids(&monday),
            vec![plan.id_string()],
            "a link up out of a folder names the page it left"
        );
        // The heading that named the page is its title, not its body's first line again.
        let body = n.body_of(&plan).written_text();
        assert!(
            !body.contains("# Plan"),
            "the title's heading is not said twice: {body}"
        );

        // A Notion export: the pages it wrote, the database it wrote beside one as a CSV, and a
        // page it never titled.
        n.import(&n.device.archive(
            "Export.zip",
            &[
                ("Garden.md", "# Garden\n\nGrow the garden.\n".as_bytes()),
                (
                    "Garden Tasks.csv",
                    "Task,Owner\nShip the editor,Ada\nGrow the garden,\n".as_bytes(),
                ),
                (
                    "Untitled 1f2e3d4c.md",
                    "# Notes from the call\n\nThree people, two decisions.\n".as_bytes(),
                ),
                ("__MACOSX/Garden.md", "not a page".as_bytes()),
            ],
        ));
        assert_eq!(
            n.titles(),
            [
                "Errands",
                "Plan",
                "Standups",
                "Monday",
                "Garden",
                "Notes from the call"
            ],
            "a page the export never titled takes the heading it says, and the archive's own \
             bookkeeping is no page"
        );
        let body = n.body_of(&n.note_titled("Garden")).written_text();
        assert!(
            body.contains("| Task | Owner |") && body.contains("| Ship the editor | Ada |"),
            "the database beside the page is a table at it: {body}"
        );
        assert!(
            body.contains("| Grow the garden |  |"),
            "a row's empty field is an empty cell: {body}"
        );

        // A picture a page shows is kept with the note, and named: an export writes it beside
        // the note under the name it came in as.
        let pixels = png();
        n.import(&n.device.archive(
            "Trip.zip",
            &[
                (
                    "Trip.md",
                    "# Trip\n\n![a fox](Trip/images/fox.png)\n".as_bytes(),
                ),
                ("Trip/images/fox.png", pixels.as_slice()),
            ],
        ));
        let trip = n.note_titled("Trip");
        let images = n.images_of(&trip);
        assert_eq!(images.len(), 1, "the note keeps the picture it shows");
        let (Value::Text(address), Value::Text(name)) = (&images[0].0, &images[0].1) else {
            panic!("a picture is kept by its address and its name: {images:?}");
        };
        assert!(address.starts_with("tilo-blob://"), "{address}");
        assert_eq!(name, "fox.png");
        assert!(
            n.body_of(&trip).written_text().contains(address),
            "the body shows the picture from where it is kept"
        );

        // An import from another service says where each page came from in its own file beside
        // the pages: a page keeps the title that service gave it, who wrote it, its address
        // there, the page it stood under and its dates.
        let record = |path: &str, title: &str, page: &str, above: &str| {
            format!(
                "{path}\t{title}\tAda\tOutline\t{page}\t{above}\t2025-08-01T10:00:00Z\t\
                 2025-09-01T10:00:00Z\n"
            )
        };
        let said = format!(
            "tilo-import 1\n{}{}",
            record(
                "Q3 plan.md",
                "Q3 plan",
                "https://outline.example/doc/top",
                ""
            ),
            record(
                "Q3 plan/Ideas.md",
                "Ideas to ship",
                "https://outline.example/doc/ideas",
                "https://outline.example/doc/top"
            ),
        );
        n.import(
            &n.device.archive(
                "Outline pages.zip",
                &[
                    ("tilo-import.tsv", said.as_bytes()),
                    (
                        "Q3 plan.md",
                        "# Q3 plan\n\nShip the offline editor.\n".as_bytes(),
                    ),
                    (
                        "Q3 plan/Ideas.md",
                        "Three ideas, and no heading of its own.\n\n\
                     ![a fox](Ideas/images/fox.png)\n"
                            .as_bytes(),
                    ),
                    ("Q3 plan/Ideas/images/fox.png", pixels.as_slice()),
                ],
            ),
        );
        let arrived = [
            "Errands",
            "Plan",
            "Standups",
            "Monday",
            "Garden",
            "Notes from the call",
            "Trip",
            "Q3 plan",
            "Ideas to ship",
        ];
        assert_eq!(n.titles(), arrived, "a note a page");
        let q3 = n.note_titled("Q3 plan");
        let ideas = n.note_titled("Ideas to ship");
        assert_eq!(
            n.parent_of(&ideas),
            Some(ResourceRef::clone(&q3)),
            "the page stands under the page it stood under there, by that page's address"
        );
        assert_eq!(n.said_of(&ideas, "by"), "Ada");
        assert_eq!(n.said_of(&ideas, "service"), "Outline");
        assert_eq!(
            n.said_of(&ideas, "page"),
            "https://outline.example/doc/ideas"
        );
        assert_eq!(n.said_of(&ideas, "created"), "2025-08-01T10:00:00Z");
        assert_eq!(n.said_of(&ideas, "updated"), "2025-09-01T10:00:00Z");
        assert_eq!(
            n.title_of(&ideas),
            "Ideas to ship",
            "the service's title, not its file's name"
        );
        let body = n.body_of(&ideas).written_text();
        assert!(
            body.contains("Three ideas, and no heading of its own."),
            "{body}"
        );
        let images = n.images_of(&ideas);
        assert_eq!(images.len(), 1, "the picture the page shows: {images:?}");
        assert_eq!(images[0].1, Value::text("fox.png"));

        // Importing the page again by its address there — however its words changed — opens the
        // note it made rather than making a second one, and the note is the person's now.
        n.import(&n.device.archive(
            "Outline pages.zip",
            &[
                ("tilo-import.tsv", said.as_bytes()),
                (
                    "Q3 plan/Ideas.md",
                    "Rewritten at the source since.\n".as_bytes(),
                ),
            ],
        ));
        assert_eq!(n.titles(), arrived, "the page already made its note");
        assert!(
            n.body_of(&ideas).written_text().contains("Three ideas"),
            "the note is the person's now, as they left it"
        );

        // The same archive imported again keeps one note of each page: a note remembers the
        // file it came from.
        n.import(&folder);
        assert_eq!(n.titles(), arrived, "the pages already made their notes");
    }

    #[test]
    fn markdown_title_is_a_whole_heading_and_keeps_the_section_below_it() {
        let n = Notes::new();
        let export =
            |note: &ResourceRef| match n.call("export_markdown", vec![Value::resource(note)]) {
                InvokeOutcome::Done(Value::Text(text)) => text,
                other => panic!("a note's Markdown: {other:?}"),
            };
        let longer = "# Plan\n\n# Plan ahead\n\nTickets";
        assert_eq!(export(&n.import_file("First.md", longer)), longer);
        let sections = "# Plan\n\n## Plan\n\nTickets";
        let note = n.import_file("Second.md", sections);
        assert_eq!(n.body_of(&note).markdown(), "## Plan\n\nTickets");
        assert_eq!(export(&note), sections);
        let pasted = returned_ref(n.call(
            "import_text",
            vec![
                Value::resource(&n.nb),
                Value::text("Plan"),
                Value::text(sections),
                Value::Opt(None),
                Value::Opt(None),
            ],
        ));
        assert_eq!(export(&pasted), sections);
        assert_eq!(export(&n.import_file("Third.md", "# Plan")), "# Plan");
    }

    /// One page at a time: a file the person imports themselves, a page `tilo migrate` brings
    /// from a service, and a file a caller outside the window names by the content it put. Each
    /// is a note of the notebook, drawn in its tree and named by the document's first heading,
    /// standing under the note of its folder; a service's page keeps whose words it is and where
    /// it is read there, and importing it again — its words changed on the service since — opens
    /// the note it made rather than making a second one.
    #[test]
    #[allow(clippy::too_many_lines, reason = "one flow, read top to bottom")]
    fn a_page_comes_in_as_a_note_under_its_folder() {
        let n = Notes::new();
        n.titled("Trip to Lisbon");
        let imported = n.import_file("Lisbon.md", "# Lisbon in May\n\nA week of trams and tiles.");
        let mut view = n.window();
        assert_eq!(
            labels(&view),
            ["Trip to Lisbon", "Lisbon in May"],
            "the imported page is a row of the notebook's tree"
        );
        // The window shows what the import made: its view answers `on show` for the note, and
        // the row it opens is the one chosen.
        assert!(
            view.show(&imported).unwrap(),
            "the notebook shows the note the import made"
        );
        view.poll_patches().unwrap();
        assert_eq!(
            the_tree(&view).props.get("selection"),
            Some(&Value::List(vec![Value::resource(&imported)])),
            "the row of the note the import made is the one chosen"
        );

        let plan = n.import_page(
            "Q3 plan.md",
            "# Q3 plan\n\nShip the offline editor.",
            "Ada",
            "Outline",
            "https://outline.example/doc/q3-plan",
        );
        assert_eq!(n.said_of(&plan, "title"), "Q3 plan");
        assert_eq!(n.said_of(&plan, "by"), "Ada");
        assert_eq!(n.said_of(&plan, "service"), "Outline");
        assert_eq!(
            n.said_of(&plan, "page"),
            "https://outline.example/doc/q3-plan"
        );
        assert_eq!(n.said_of(&plan, "created"), "2025-08-01T10:00:00Z");
        assert_eq!(n.said_of(&plan, "updated"), "2025-09-01T10:00:00Z");
        assert_eq!(n.said_of(&plan, "origin"), "Q3 plan.md");
        assert_eq!(n.parent_of(&plan), None, "a top page stands at the top");

        let ideas = n.import_page(
            "Q3 plan/Ideas.md",
            "# Ideas\n\n- a table editor",
            "Grace",
            "Outline",
            "https://outline.example/doc/ideas",
        );
        assert_eq!(
            n.parent_of(&ideas).as_ref(),
            Some(&plan),
            "a page of that page's folder stands under it"
        );
        assert_eq!(
            n.said_of(&ideas, "by"),
            "Grace",
            "each page keeps its own author"
        );

        let again = n.import_page(
            "Q3 plan.md",
            "# Q3 plan\n\nShip the offline editor, then sharing.",
            "Ada",
            "Outline",
            "https://outline.example/doc/q3-plan",
        );
        assert_eq!(again, plan, "a page imported again is the note it made");
        assert_eq!(
            n.titles(),
            ["Trip to Lisbon", "Lisbon in May", "Q3 plan", "Ideas"],
            "and the notebook holds no second note of it"
        );

        // A file the person imports themselves stands under its folder's note too, and says
        // nothing of a service it did not come from.
        let reading = n.import_file("Reading list.md", "# Reading list\n\n- one book a month");
        let books = n.import_file("Reading list/Books.md", "# Books\n\n- the one about tides");
        assert_eq!(
            n.parent_of(&books).as_ref(),
            Some(&reading),
            "a file of that folder's own stands under it"
        );
        assert_eq!(n.said_of(&books, "service"), "", "no service wrote it");
        assert_eq!(n.said_of(&books, "origin"), "Reading list/Books.md");

        // What a caller outside the window gives a `File` parameter: the content it put into the
        // workspace, as `tilo_put_finish` answered it, and the file's own name and media type.
        // The action imports it as the person's own chooser would.
        let put = n.device.keeping(
            "Standup.md",
            "text/markdown",
            b"# Imported\n\nWords from a file.\n",
        );
        let named = serde_json::json!({"file": {
            "content": tilo_actions::content_resource(&put.hash).expect("a reference"),
            "name": put.name,
            "media": put.media,
        }});
        let file = tilolang_runtime::value::from_json(&named).expect("a reference names a file");
        let made = returned_ref(n.call("import_markdown", vec![Value::resource(&n.nb), file]));
        assert_eq!(n.title_of(&made), "Imported");
        assert!(
            n.body_of(&made)
                .written_text()
                .contains("Words from a file."),
            "the file's words are the note's"
        );
        assert_eq!(
            n.said_of(&made, "origin"),
            "Standup.md",
            "the note keeps the name the file came in as"
        );

        // A reference this workspace's store holds no content for is no file: the action still
        // runs, and what it answers says why the content it was given could not be read. Naming
        // a reference never reaches bytes the store does not hold.
        let named = serde_json::json!({"file": {
            "content": tilo_actions::content_resource(&"0".repeat(64)).expect("a reference"),
            "name": "Gone.md",
        }});
        let file = tilolang_runtime::value::from_json(&named).expect("a reference names a file");
        let made = returned_ref(n.call("import_markdown", vec![Value::resource(&n.nb), file]));
        let body = n.body_of(&made).written_text();
        assert!(
            body.contains("the content of `Gone.md` is not on this device"),
            "the note says why the file was no words: {body}"
        );
    }

    tilo_test_env::scenario! {
        fn e2e_notes_1;

        phase a_new_note_is_untitled;
        {
            let n = Notes::new();
            let note = n.new_note();
            assert_eq!(
                n.rt.read(&note, "title").unwrap(),
                Value::text(""),
                "its title starts empty: what is typed first names it"
            );
            assert_eq!(n.rt.read(&note, "pinned").unwrap(), Value::Bool(false));
            assert_eq!(n.parent_of(&note), None, "it stands at the top of the tree");
            assert_eq!(
                n.rt.title(&note).unwrap(),
                "Untitled",
                "a note with no title is called what its type says"
            );
            assert_eq!(
                n.rt.title(&n.nb).unwrap(),
                "Notes",
                "the notebook is called by the app's title"
            );
        }

        phase pin_tag_and_delete;
        {
            let n = Notes::new();
            let first = n.new_note();
            let second = n.new_note();
            n.call("pin", vec![Value::resource(&first)]);
            assert_eq!(n.rt.read(&first, "pinned").unwrap(), Value::Bool(true));
            n.call("pin", vec![Value::resource(&first)]);
            assert_eq!(n.rt.read(&first, "pinned").unwrap(), Value::Bool(false));

            n.call("tag", vec![Value::resource(&first), Value::text("work")]);
            n.call("tag", vec![Value::resource(&first), Value::text("idea")]);
            n.call("tag", vec![Value::resource(&first), Value::text("work")]);
            let tags = n.rt.read(&first, "tags").unwrap();
            assert_eq!(
                tags,
                Value::List(vec![Value::text("idea"), Value::text("work")]),
                "a set holds each tag once"
            );

            n.call(
                "delete",
                vec![Value::resource(&n.nb), Value::resource(&second)],
            );
            n.call(
                "delete",
                vec![Value::resource(&n.nb), Value::resource(&first)],
            );
            assert_eq!(
                n.rt.project(&n.rt.read(&n.nb, "notes").unwrap())["count"]
                    .as_i64()
                    .unwrap(),
                0
            );
        }

        phase the_notebook_is_the_tree_beside_the_note_it_opens;
        // The window is two panes: the notes as a tree in the sidebar, and the note chosen beside
        // it — no list of them between. A window wide enough docks the tree beside the page it
        // opens; one too narrow for both makes the tree its first screen and pushes the page in
        // front of it, with the way back. The bar carries the "+" that starts a note, once.
        {
            let n = Notes::new();
            let plan = n.titled("Q3 plan");
            n.call("pin", vec![Value::resource(&plan)]);
            let mut view = n.window();
            let shell = of_kind(view.tree(), "ui.NavShell")[0];
            assert_eq!(
                text_prop(shell, "content_kind"),
                "reading",
                "the window is a reading column: wide, the tree docks beside the page, and narrow, \
             the tree is its first screen: {}",
                dump(view.tree())
            );
            assert_eq!(text_prop(shell, "sidebar_title"), "Notes");
            // The notes stand in the sidebar and the note the window shows in the content beside
            // them: the two panes a wide window docks side by side.
            let sidebar = part(shell, "sidebar");
            let content = part(shell, "content");
            assert_eq!(
                labels(&view),
                ["Q3 plan"],
                "the tree holds the notes: {}",
                dump(view.tree())
            );
            assert!(
                of_kind(sidebar, "ui.TreeView")
                    .iter()
                    .any(|tree| tree.key == the_tree(&view).key),
                "the tree is the sidebar's: {}",
                dump(view.tree())
            );
            assert_eq!(
                of_kind(content, "ui.BlockEditor").len(),
                1,
                "the open note's body stands in the content, beside the tree: {}",
                dump(view.tree())
            );
            assert!(
                of_kind(sidebar, "ui.BlockEditor").is_empty(),
                "the page stands beside the tree, not in it: {}",
                dump(view.tree())
            );
            // The window's "+": the primary action that makes a note, in the window's bar, where a
            // narrow window's page keeps it too rather than in the sidebar's header.
            let head = of_kind(part(shell, "actions"), "ui.Button")
                .into_iter()
                .find(|button| text_prop(button, "label") == "New note")
                .unwrap_or_else(|| panic!("no New note button in\n{}", dump(view.tree())));
            assert!(
                of_kind(sidebar, "ui.Button")
                    .iter()
                    .all(|button| button.key != head.key),
                "the bar offers it once, not again over the tree: {}",
                dump(view.tree())
            );
            assert_eq!(
                text_prop(of_kind(content, "ui.TextInput")[0], "placeholder"),
                "Untitled",
                "the page edits the open note's title"
            );

            // Choosing a row opens that note in the content column.
            let home = n.titled("Home");
            view.poll_patches().unwrap();
            assert_eq!(labels(&view), ["Q3 plan", "Home"]);
            let key = the_tree(&view).key.clone();
            view.fire_with(&key, "select", Some(&Value::resource(&home)))
                .unwrap();
            view.poll_patches().unwrap();

            let title = of_kind(
                part(of_kind(view.tree(), "ui.NavShell")[0], "content"),
                "ui.TextInput",
            )[0]
            .key
            .clone();
            assert_eq!(
                view.edit(&title, &Value::text("Flat")).unwrap(),
                EditOutcome::Applied
            );
            assert_eq!(
                n.title_of(&home),
                "Flat",
                "the page edits the note the person chose"
            );
            assert_eq!(n.title_of(&plan), "Q3 plan");
        }

        phase the_tree_builds_the_rows_the_window_shows;
        // The tree is a list of rows built as the window shows them: opening a notebook draws no
        // row of it, a row is read from the view when the window asks for it — of a thousand notes
        // as of three — and what it reads says where the note stands and whether it holds any.
        {
            let n = Notes::new();
            let plan = n.titled("Q3 plan");
            let meetings = n.child_of(&plan);
            n.call(
                "retitle",
                vec![Value::resource(&meetings), Value::text("Meetings")],
            );
            n.titled("Notes");
            let mut view = n.shown();
            let tree = the_tree(&view);
            let key = tree.key.clone();
            assert_eq!(view.list_len(&key), Some(3), "the tree holds three notes");
            assert!(
                of_kind(view.tree(), "ui.TreeViewNode").is_empty(),
                "no row is built before the window shows it: {}",
                dump(view.tree())
            );

            // The row the window shows first: the note it reads, how deep it stands, and that it
            // holds one of its own.
            let row = view.row(&key, 0).unwrap().expect("shown").clone();
            let node = of_kind(&row, "ui.TreeViewNode")[0];
            assert_eq!(text_prop(node, "label"), "Q3 plan");
            assert_eq!(
                node.props.get("depth"),
                Some(&Value::Int(0)),
                "the top row stands at the top"
            );
            assert!(flag(node, "branch"), "the note holds one of its own");

            // The second row stands under it, one deep.
            let under = view.row(&key, 1).unwrap().expect("shown").clone();
            let child = of_kind(&under, "ui.TreeViewNode")[0];
            assert_eq!(text_prop(child, "label"), "Meetings");
            assert_eq!(
                child.props.get("depth"),
                Some(&Value::Int(1)),
                "the note it holds stands one deep"
            );
            assert!(
                !flag(child, "branch"),
                "a note with none of its own holds none"
            );
            assert_eq!(parent_of_node(child), Some(plan));
        }

        phase the_row_over_a_note_is_the_one_beside_it;
        // The row over a note is the one beside it under the same parent, whatever the window shows
        // between them: a note following an expanded branch names that branch, never none — the
        // place its actions get and the row `Tab` indents it under.
        {
            let n = Notes::new();
            let plan = n.titled("Q3 plan");
            let first = n.child_of(&plan);
            let second = n.child_of(&plan);
            let after = n.titled("Groceries");
            let view = n.window();
            assert_eq!(
                above_of_node(node_titled(&view, "Groceries")),
                Some(plan.clone()),
                "the row over the note after the branch is the branch itself, whose own stand \
             between them"
            );
            let child = |id: &ResourceRef, title: &str| {
                n.call("retitle", vec![Value::resource(id), Value::text(title)]);
                id.clone()
            };
            child(&first, "Agenda");
            child(&second, "Minutes");
            let mut view = n.window();
            assert_eq!(
                above_of_node(node_titled(&view, "Minutes")),
                Some(first),
                "under the branch, the row over one note is the one before it"
            );
            assert_eq!(
                above_of_node(node_titled(&view, "Agenda")),
                None,
                "the first of them has no row of its own over it"
            );
            assert_eq!(
                above_of_node(node_titled(&view, "Q3 plan")),
                None,
                "and the first row at the top names none"
            );

            // What the tree reports of `Tab` on the note after the branch: the note lands inside
            // the branch, and the store holds it there.
            view.poll_patches().unwrap();
            move_on(&view, "into", &after, Some(&plan));
            assert_eq!(
                n.parent_of(&after),
                Some(plan),
                "Tab under the branch makes the note one of it"
            );
        }

        phase a_note_dragged_in_the_tree_stands_inside_its_row;
        // Dropping a note on a row makes it a note of that one: the tree indents it under the row
        // it landed on, and the store holds it there.
        {
            let n = Notes::new();
            let plan = n.titled("Q3 plan");
            let meetings = n.titled("Meetings");
            let mut view = n.window();
            move_on(&view, "into", &plan, Some(&meetings));
            assert_eq!(
                n.parent_of(&plan),
                Some(meetings.clone()),
                "a note dropped inside another is its own"
            );
            view.poll_patches().unwrap();
            assert_eq!(
                parent_of_node(node_titled(&view, "Q3 plan")),
                Some(meetings.clone()),
                "and the tree draws it under that row"
            );

            // Dropped inside a row, the note stands at the end of that row's own, the notes under it
            // with it: a tree keeps a child just after the note it stands in.
            let notes = n.titled("Notes");
            view.poll_patches().unwrap();
            assert_eq!(
                labels(&view),
                ["Meetings", "Q3 plan", "Notes"],
                "the tree keeps the order the store does"
            );

            // Dropped before a row, it takes that row's place among its own, with the notes under
            // it: the branch moves whole.
            move_on(&view, "drop", &notes, Some(&meetings));
            assert_eq!(n.parent_of(&notes), None);
            view.poll_patches().unwrap();
            assert_eq!(
                labels(&view),
                ["Notes", "Meetings", "Q3 plan"],
                "the tree keeps the order the store does"
            );

            // Dropped on a row that stands under another, it is a note of that row itself, never of
            // the row over it.
            move_on(&view, "into", &notes, Some(&plan));
            assert_eq!(
                n.parent_of(&notes),
                Some(plan),
                "a note dropped on a row of a branch is that row's own"
            );
        }

        phase the_tree_verbs_move_a_note_and_the_notes_under_it;
        // The tree verbs a person reaches from a row's menu and an agent invokes: a note goes under
        // the one over it, out beside the one it stands in, and over or under the one beside it, and
        // the notes under it go with it.
        {
            let n = Notes::new();
            let top = n.titled("A");
            let b = n.titled("B");
            let c = n.titled("C");
            assert_eq!(n.parent_of(&top), None, "the first note stands at the top");
            let under_b = n.child_of(&b);
            n.call(
                "retitle",
                vec![Value::resource(&under_b), Value::text("B1")],
            );
            let window = |n: &Notes| labels(&n.window());

            // Indent: C goes under B, at the end of the notes B holds.
            n.call(
                "indent",
                vec![Value::resource(&c), Value::some(Value::resource(&b))],
            );
            assert_eq!(n.parent_of(&c), Some(b.clone()));
            assert_eq!(window(&n), ["A", "B", "B1", "C"]);

            // Outdent: C leaves B, just after B and the notes it holds.
            n.call("outdent", vec![Value::resource(&c)]);
            assert_eq!(n.parent_of(&c), None);
            assert_eq!(window(&n), ["A", "B", "B1", "C"]);

            // Move up: C goes over B, and B keeps the note under it beside it.
            n.call(
                "move_up",
                vec![Value::resource(&c), Value::some(Value::resource(&b))],
            );
            assert_eq!(window(&n), ["A", "C", "B", "B1"]);

            // Move down: C goes under B and the note under B, its own branch with it.
            let under_c = n.child_of(&c);
            n.call(
                "retitle",
                vec![Value::resource(&under_c), Value::text("C1")],
            );
            n.call("move_down", vec![Value::resource(&c)]);
            assert_eq!(window(&n), ["A", "B", "B1", "C", "C1"]);

            // Move up with the branch: C and the note under it go over B's branch whole.
            n.call(
                "move_up",
                vec![Value::resource(&c), Value::some(Value::resource(&b))],
            );
            assert_eq!(window(&n), ["A", "C", "C1", "B", "B1"]);
        }

        phase indent_lands_under_the_row_it_names_branch;
        // The verbs take the row a view shows over the note, which may stand deeper than it: a note
        // indented under a row of another branch goes under that branch's own at its level, never
        // inside the row.
        {
            let n = Notes::new();
            let plan = n.titled("Plan");
            let meetings = n.child_of(&plan);
            n.call(
                "retitle",
                vec![Value::resource(&meetings), Value::text("Meetings")],
            );
            let agenda = n.child_of(&meetings);
            n.call(
                "retitle",
                vec![Value::resource(&agenda), Value::text("Agenda")],
            );
            let loose = n.titled("Loose");
            // The row over it is deep in another branch: the note goes under that branch's own.
            n.call(
                "indent",
                vec![
                    Value::resource(&loose),
                    Value::some(Value::resource(&agenda)),
                ],
            );
            assert_eq!(n.parent_of(&loose), Some(plan));
            assert_eq!(labels(&n.window()), ["Plan", "Meetings", "Agenda", "Loose"]);
        }

        phase the_open_notes_sub_note_is_offered_by_its_row;
        // The note a person writes is the one the window starts a note under: the open note's row
        // offers it, and the note it makes stands under the one open.
        {
            let n = Notes::new();
            let plan = n.titled("Q3 plan");
            let mut view = n.window();
            // The action is the note's own, so the row it stands for offers it.
            let button = of_kind(the_tree(&view), "ui.Button")
                .into_iter()
                .find(|button| {
                    matches!(button.props.get("label"), Some(Value::Text(label)) if label == "New sub-note")
                })
                .unwrap_or_else(|| panic!("no sub-note control in\n{}", dump(the_tree(&view))));
            view.fire(&button.key.clone(), "press").unwrap();
            view.poll_patches().unwrap();
            assert_eq!(
                labels(&n.window()),
                ["Q3 plan", "Untitled"],
                "a note is started under the one open, with no title of its own yet"
            );
            let made = n.rt.project(&n.rt.read(&n.nb, "notes").unwrap())["count"]
                .as_i64()
                .unwrap();
            assert_eq!(made, 2, "the notebook holds the note the control made");
            let _ = plan;
        }

        phase the_open_notes_headings_stand_under_the_tree;
        // The open note's headings stand under the tree in the window's sidebar, nested by the level
        // they are written at, and choosing one asks the editor beside it to show that block.
        {
            let n = Notes::new();
            n.titled("Autumn plan");
            let mut view = n.window();
            // What the editor reports as the note opens, and again as its headings change: each
            // heading's own words, and the level each stands at beside them.
            let body = of_kind(view.tree(), "ui.BlockEditor")[0].key.clone();
            let lines = ["Ship the editor", "Then", "Grow the garden"];
            let levels = [2_i64, 3, 2];
            view.fire_with(
                &body,
                "headings",
                Some(&Value::List(vec![
                    Value::List(lines.iter().map(|line| Value::text(*line)).collect()),
                    Value::List(levels.iter().map(|level| Value::Int(*level)).collect()),
                ])),
            )
            .unwrap();
            view.poll_patches().unwrap();

            let outline = of_kind(view.tree(), "ui.NavList")
                .into_iter()
                .find(|list| {
                    let title = match list.props.get("title") {
                        Some(Value::Opt(Some(held))) => Some(&**held),
                        Some(value) => Some(value),
                        None => None,
                    };
                    title == Some(&Value::text("Outline"))
                })
                .unwrap_or_else(|| panic!("no outline in\n{}", dump(view.tree())));
            let rows = of_kind(outline, "ui.NavItem");
            assert_eq!(
                rows.iter()
                    .map(|row| text_prop(row, "label"))
                    .collect::<Vec<_>>(),
                ["Ship the editor", "Then", "Grow the garden"],
                "each heading is a row of the map"
            );
            assert_eq!(
                parent_key(rows[1]),
                Some("0".to_owned()),
                "a heading stands under the shallower heading before it"
            );
            assert_eq!(parent_key(rows[2]), None, "and the next at its own level");

            // Choosing one asks the editor for that block: the place of the row, then the ask.
            view.fire(&rows[2].key.clone(), "select").unwrap();
            view.poll_patches().unwrap();
            let editor = of_kind(view.tree(), "ui.BlockEditor")[0];
            assert_eq!(
                editor.props.get("reveal"),
                Some(&Value::text("2:0")),
                "the editor is asked for the block the row names"
            );
        }

        phase a_note_never_lands_inside_itself;
        // A note cannot go inside itself, nor inside anything of its own.
        {
            let n = Notes::new();
            let plan = n.titled("Q3 plan");
            let meetings = n.child_of(&plan);
            n.call(
                "retitle",
                vec![Value::resource(&meetings), Value::text("Meetings")],
            );
            let view = n.window();
            // The note it holds cannot go inside it, nor it inside that one.
            let refused = view.fire_with(
                &the_tree(&view).key.clone(),
                "into",
                Some(&Value::List(vec![
                    Value::resource(&plan),
                    Value::some(Value::resource(&meetings)),
                ])),
            );
            assert!(
                refused.is_err(),
                "a note moved inside the note it holds is refused"
            );
            assert_eq!(n.parent_of(&meetings), Some(plan));
        }
    }

    mod rich_transport {
        use std::rc::Rc;

        use collab_types::store::wire::{Command, Reply};
        use tilo_resource_store::{LocalPort, Port};

        pub(super) struct Serialized {
            pub(super) port: Rc<LocalPort>,
            pub(super) legacy: bool,
            pub(super) writes: std::cell::Cell<usize>,
        }

        impl Serialized {
            fn record_write(&self, bytes: &[u8]) {
                self.writes.set(self.writes.get().checked_add(1).unwrap());
                assert!(String::from_utf8_lossy(bytes).contains("EditRich/1"));
            }
        }

        impl Port for Serialized {
            fn observe_rich(&self) -> bool {
                true
            }
            fn command(&self, command: Command) -> Result<Reply, String> {
                let bytes = serde_json::to_vec(&command).unwrap();
                if self.legacy && matches!(command, Command::ObserveRich { .. }) {
                    return Err("no resource command: unknown variant `ObserveRich/1`".into());
                }
                if command.writes() {
                    self.record_write(&bytes);
                }
                let reply = self.port.command(serde_json::from_slice(&bytes).unwrap())?;
                Ok(serde_json::from_slice(&serde_json::to_vec(&reply).unwrap()).unwrap())
            }
        }
    }

    #[test]
    fn native_rich_edits_negotiate_before_crossing_the_port() {
        use rich_transport::Serialized;
        use tilolang_tilo::publish::edit_action;

        let discussion = App::compile(DISCUSSION, &[]);
        let app = App::compile(SOURCE, &[discussion.meta().clone()]);
        let ws = crate::fixtures::Workspace::new();
        let open = |store| {
            let rt = Runtime::new(store, TestAuthority::new()).unwrap();
            discussion.load(&rt);
            app.load(&rt);
            rt
        };
        let writer = ws.store();
        let rt = open(writer.clone());
        let nb = rt.create("Notebook").unwrap();
        let note = returned_ref(
            rt.invoke_action(
                &me(),
                (app.action("new_note").as_str(), vec![Value::resource(&nb)]),
            )
            .unwrap(),
        );
        let edit = |store: &ResourceStore, text: &str| {
            edit_action(
                store,
                app.meta(),
                "Note",
                &note.id_string(),
                "body",
                &serde_json::json!(text),
                None,
                &tilolang_runtime::SourceWords,
            )
        };
        let read = |rt: &Runtime| {
            let Value::Rich(body) = rt.read(&note, "body").unwrap() else {
                panic!("missing body")
            };
            body.markdown()
                .lines()
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join("/")
        };
        edit(&writer, "Lake").unwrap();
        let port = Rc::new(Serialized {
            port: ws.port(),
            legacy: false,
            writes: std::cell::Cell::new(0),
        });
        let reader = open(ResourceStore::new(port.clone()));
        let view = reader
            .open_view(
                &me(),
                &app.view("note_editor"),
                vec![Value::resource(&note)],
            )
            .unwrap();
        let inputs = of_kind(view.tree(), "ui.BlockEditor");
        let [input] = inputs.as_slice() else {
            panic!("expected one body editor")
        };
        let Value::Rich(base) = reader.read(&note, "body").unwrap() else {
            panic!("missing body")
        };
        let gesture = tilo_ui_graph::rich::RichEdits {
            base: tilolang_runtime::rich::wire_of(&base),
            now: tilolang_runtime::rich::wire_of(&RichValue::from_text("Lake!")),
            record: false,
            accepted: false,
        };
        edit(&writer, "Pier").unwrap();
        let stale = view.edit_rich(&input.key, &gesture);
        assert_eq!(port.writes.get(), 1);
        assert_eq!(read(&open(ws.store())), "Pier");
        assert!(stale.is_err());
        edit(&writer, "Lake").unwrap();
        for legacy in [true, false] {
            let port = Rc::new(Serialized {
                port: ws.port(),
                legacy,
                writes: std::cell::Cell::new(0),
            });
            let store = ResourceStore::new(port.clone());
            let reader = open(store.clone());
            assert_eq!(read(&reader), "Lake");
            if legacy {
                assert!(edit(&store, "Lost").is_err());
                assert_eq!(port.writes.get(), 0);
                assert_eq!(read(&open(ws.store())), "Lake");
            } else {
                edit(&writer, "Lake\nPier").unwrap();
                edit(&store, "Lake!").unwrap();
                assert_eq!(port.writes.get(), 1);
                assert_eq!(read(&open(ws.store())), "Lake!/Pier");
            }
        }
    }

    struct WriteAfterRead {
        port: Rc<tilo_resource_store::LocalPort>,
        after_read: RefCell<Option<Box<dyn FnOnce()>>>,
    }
    impl tilo_resource_store::Port for WriteAfterRead {
        fn command(
            &self,
            command: collab_types::store::wire::Command,
        ) -> Result<collab_types::store::wire::Reply, String> {
            use collab_types::store::wire::Reply;
            let reply = self.port.command(command)?;
            if matches!(reply, Reply::Content(Some(_)))
                && let Some(write) = self.after_read.take()
            {
                write();
            }
            Ok(reply)
        }
    }

    #[test]
    fn unsigned_passage_observes_the_revision_before_reading_equal_paragraphs() {
        use tilolang_tilo::action::BLOCK_EDITS;
        use tilolang_tilo::publish::{edit_action, edit_block_action};

        let discussion = App::compile(DISCUSSION, &[]);
        let app = App::compile(SOURCE, &[discussion.meta().clone()]);
        let ws = crate::fixtures::Workspace::new();
        let writer = ws.store();
        let rt = Runtime::new(writer.clone(), TestAuthority::new()).unwrap();
        discussion.load(&rt);
        app.load(&rt);
        let nb = rt.create("Notebook").unwrap();
        let note = returned_ref(
            rt.invoke_action(
                &me(),
                (app.action("new_note").as_str(), vec![Value::resource(&nb)]),
            )
            .unwrap(),
        );
        let id = note.id_string();
        let meta = app.meta().clone();
        let target = id.clone();
        let replace = move |text: &str| {
            edit_action(
                &writer,
                &meta,
                "Note",
                &target,
                "body",
                &serde_json::json!(text),
                None,
                &tilolang_runtime::SourceWords,
            )
            .unwrap();
        };
        replace("Same\nSame");

        let between = Rc::new(WriteAfterRead {
            port: ws.port(),
            after_read: RefCell::new(None),
        });
        let reader = ResourceStore::new(between.clone());
        let second = Runtime::new(reader.clone(), TestAuthority::new()).unwrap();
        discussion.load(&second);
        app.load(&second);
        between.after_read.replace(Some(Box::new(move || {
            replace("Same");
            replace("Same\nSame");
        })));
        let args = serde_json::json!({"block":"body.1","before":"Same","text":"Changed"});
        let edit = |args: &serde_json::Value| {
            edit_block_action(
                &reader,
                app.meta(),
                "Note",
                &id,
                args.as_object().unwrap(),
                BLOCK_EDITS.into_iter().next().unwrap(),
                None,
                &tilolang_runtime::SourceWords,
            )
        };
        let Err(error) = edit(&args) else {
            panic!("the old second paragraph was removed");
        };
        assert!(error.contains("changed while reading"), "{error}");
        assert!(between.after_read.borrow().is_none());
        edit(&args).expect("a fresh read can edit the new second paragraph");
        let style = |before: &str, level| {
            edit(&serde_json::json!({
                "block":"body.1","before":before,"text":before,"heading":level
            }))
        };
        assert!(style("Same", 1).is_err());
        assert!(style("Changed", 7).is_err());
        style("Changed", 2).unwrap();
        style("Changed", 0).unwrap();
        style("Changed", 1).unwrap();
        let fresh = Runtime::new(ws.store(), TestAuthority::new()).unwrap();
        discussion.load(&fresh);
        app.load(&fresh);
        let Value::Rich(body) = fresh.read(&note, "body").unwrap() else {
            panic!("missing body")
        };
        assert_eq!(
            body.markdown()
                .lines()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>(),
            ["Same", "# Changed"]
        );
    }

    #[test]
    fn two_writers_append_from_the_same_read_of_one_note() {
        let discussion = App::compile(DISCUSSION, &[]);
        let app = App::compile(SOURCE, &[discussion.meta().clone()]);
        let ws = crate::fixtures::Workspace::new();
        let open = || {
            let rt = Runtime::new(ws.store(), TestAuthority::new()).unwrap();
            discussion.load(&rt);
            app.load(&rt);
            rt
        };
        let first = open();
        let nb = first.create("Notebook").unwrap();
        let call = |rt: &Runtime, action: &str, args| {
            rt.invoke_action(&me(), (app.action(action).as_str(), args))
                .unwrap()
        };
        let note = returned_ref(call(&first, "new_note", vec![Value::resource(&nb)]));
        call(
            &first,
            "retitle",
            vec![Value::resource(&note), Value::text("Returns")],
        );
        let append = |rt: &Runtime, text: &str| {
            call(
                rt,
                "append_to_note",
                vec![
                    Value::resource(&nb),
                    Value::text("Returns"),
                    Value::text(text),
                ],
            );
        };
        let body = |rt: &Runtime| {
            let Value::Rich(body) = rt.read(&note, "body").unwrap() else {
                panic!("missing body")
            };
            body.markdown()
        };
        append(&first, "**Friday**");
        let second = open();
        assert_eq!(body(&second), "**Friday**");
        append(&first, "Ramps");
        append(&second, "Receipt");
        let saved = body(&open());
        assert_eq!(body(&second), saved);
        assert_eq!(
            saved.lines().filter(|s| !s.is_empty()).collect::<Vec<_>>(),
            ["**Friday**", "Ramps", "Receipt"]
        );
    }

    /// One note on two people's devices, each with its editor open on it: what each writes in the
    /// body reaches the other only when they [`sync`].
    struct TwoEditors {
        store_a: Peer,
        store_b: Peer,
        rt_a: Runtime,
        rt_b: Runtime,
        note: ResourceRef,
        view_a: ViewInstance,
        view_b: ViewInstance,
    }

    impl TwoEditors {
        /// The note, its body reading as `markdown` on both devices.
        fn new(markdown: &str) -> Self {
            let discussion = App::compile(DISCUSSION, &[]);
            let app = App::compile(SOURCE, &[discussion.meta().clone()]);
            let (store_a, store_b) = (Peer::new(), Peer::new());
            let rt_a = Runtime::new(store_a.store.clone(), TestAuthority::new()).unwrap();
            let rt_b = Runtime::new(store_b.store.clone(), TestAuthority::new()).unwrap();
            for rt in [&rt_a, &rt_b] {
                discussion.load(rt);
                app.load(rt);
            }
            let nb = rt_a.create("Notebook").unwrap();
            let note = returned_ref(
                rt_a.invoke_action(
                    &me(),
                    (app.action("new_note").as_str(), vec![Value::resource(&nb)]),
                )
                .unwrap(),
            );
            sync(&store_a, &store_b).unwrap();
            let editor = |rt: &Runtime| {
                rt.open_view(
                    &me(),
                    &app.view("note_editor"),
                    vec![Value::resource(&note)],
                )
                .unwrap()
            };
            let (view_a, view_b) = (editor(&rt_a), editor(&rt_b));
            let two = Self {
                store_a,
                store_b,
                rt_a,
                rt_b,
                note,
                view_a,
                view_b,
            };
            two.write(true, markdown);
            two.sync();
            two
        }

        /// The body as the editor on device a (or else b) hands it over: reading as `markdown`.
        fn write(&self, on_a: bool, markdown: &str) {
            let view = if on_a { &self.view_a } else { &self.view_b };
            let inputs = of_kind(view.tree(), "ui.BlockEditor");
            let [input] = inputs.as_slice() else {
                panic!("the editor draws one document, the body: {inputs:#?}");
            };
            let body = RichValue::from_markdown(markdown).unwrap();
            view.edit(&input.key.clone(), &Value::Rich(body)).unwrap();
        }

        fn sync(&self) {
            sync(&self.store_a, &self.store_b).unwrap();
        }

        /// The body each device reads.
        fn bodies(&self) -> (RichValue, RichValue) {
            let body = |rt: &Runtime| match rt.read(&self.note, "body").unwrap() {
                Value::Rich(body) => body,
                other => panic!("the body is rich text, not {other:?}"),
            };
            (body(&self.rt_a), body(&self.rt_b))
        }
    }

    /// The marks of the body's one paragraph, in a fixed order.
    fn marks_of(body: &RichValue) -> Vec<tilo_doc::MarkSpan> {
        let [paragraph] = body.blocks.as_slice() else {
            panic!("the body is one paragraph: {body:#?}");
        };
        let mut marks = paragraph.marks.clone();
        marks.sort_by(|a, b| (&a.name, a.start, a.end).cmp(&(&b.name, b.start, b.end)));
        marks
    }

    #[test]
    fn archived_pins_return_to_the_selected_collection_on_restore() {
        let notes = Notes::new();
        let pinned = notes.titled("Launch");
        notes.titled("Shopping");
        notes.call("pin", vec![Value::resource(&pinned)]);
        let mut place = notes
            .rt
            .open_view(
                &me(),
                &notes.app.view("notes"),
                vec![Value::resource(&notes.nb)],
            )
            .unwrap();
        place.set_lazy_rows(false).unwrap();
        let titles = |view: &ViewInstance| {
            of_kind(view.tree(), "ui.ListRow")
                .iter()
                .map(|row| text_prop(row, "title"))
                .collect::<Vec<_>>()
        };
        let select = |view: &mut ViewInstance, index: usize| {
            let key = of_kind(view.tree(), "ui.Segment")[index].key.clone();
            view.fire(&key, "press").unwrap();
            view.poll_patches().unwrap();
        };
        assert_eq!(titles(&place), ["Launch", "Shopping"]);
        select(&mut place, 1);
        assert_eq!(titles(&place), ["Launch"]);
        notes.call("archive", vec![Value::resource(&pinned)]);
        place.poll_patches().unwrap();
        assert!(titles(&place).is_empty());
        select(&mut place, 2);
        assert_eq!(titles(&place), ["Launch"]);
        select(&mut place, 1);
        notes.call("archive", vec![Value::resource(&pinned)]);
        place.poll_patches().unwrap();
        assert_eq!(titles(&place), ["Launch"]);
    }

    tilo_test_env::scenario! {
        fn e2e_notes_2;

        phase a_pinned_note_says_so_in_its_row;
        // The pinned notes stand in a shelf over the tree, and the shelf is there only while one
        // is pinned: choosing one opens it beside the tree.
        {
            let n = Notes::new();
            let plan = n.titled("Q3 plan");
            let mut view = n.window();
            let icon = |view: &ViewInstance| {
                of_kind(the_tree(view), "ui.TreeViewRow")
                    .first()
                    .and_then(|row| row.props.get("icon").cloned())
            };
            assert_eq!(icon(&view), Some(Value::text("file-text")));
            n.call("pin", vec![Value::resource(&plan)]);
            view.poll_patches().unwrap();
            assert_eq!(
                icon(&view),
                Some(Value::text("pin")),
                "a pinned note shows a pin in its row"
            );
            // One row per note: a window shows an item once, so its actions have one address.
            assert_eq!(labels(&view), ["Q3 plan"]);
        }

        phase the_line_under_a_note_says_where_it_stands_and_when_it_was_written;
        {
            let n = Notes::at("2026-06-30T08:00:00Z");
            let plan = n.titled("Q3 plan");
            let standups = n.child_of(&plan);
            n.call(
                "retitle",
                vec![Value::resource(&standups), Value::text("Standups")],
            );
            let monday = n.child_of(&standups);
            n.call(
                "retitle",
                vec![Value::resource(&monday), Value::text("Monday")],
            );
            let mut view = n.window();
            let tree = the_tree(&view).key.clone();
            view.fire_with(&tree, "select", Some(&Value::resource(&monday)))
                .unwrap();
            view.poll_patches().unwrap();

            // Where it stands: every note over it, then the note itself, which its title says
            // again — a trail opens every place before its last.
            assert_eq!(
                trail(&view),
                ["Q3 plan", "Standups", "Monday"],
                "{}",
                dump(view.tree())
            );
            // When it was made: one moment, because nothing has written it since. A note is there
            // from the change that made it, so its line says when that was.
            assert_eq!(moments(&view), ["2026-06-30T08:00:00Z"]);
            assert!(line_says(&view, "Created"), "{}", dump(view.tree()));
            assert!(!line_says(&view, "Edited"), "nothing wrote it since");

            // The first lines share the creation time. A later revision
            // still gets a distinct timestamp.
            n.set_clock("2026-06-30T08:00:10Z");
            let body = of_kind(view.tree(), "ui.BlockEditor")[0].key.clone();
            view.edit(&body, &Value::Rich(RichValue::from_text("Ada"))).unwrap();
            view.poll_patches().unwrap();
            assert_eq!(moments(&view), ["2026-06-30T08:00:00Z"]);
            assert!(!line_says(&view, "Edited"));

            // Written into: the note holds those words, and the moment it was written is its own.
            n.set_clock("2026-06-30T08:05:00Z");
            let body = of_kind(view.tree(), "ui.BlockEditor")[0].key.clone();
            view.edit(
                &body,
                &Value::Rich(RichValue::from_text("Ada is on the sync bug.")),
            )
            .unwrap();
            view.poll_patches().unwrap();
            assert_eq!(
                moments(&view),
                ["2026-06-30T08:00:00Z", "2026-06-30T08:05:00Z"],
                "the note was made at one moment and written at another"
            );
            assert!(line_says(&view, "Edited"), "{}", dump(view.tree()));
            assert!(line_says(&view, "6 words"), "{:?}", said(&view));

            // A place over the note opens that note.
            let above = of_kind(view.tree(), "ui.BreadcrumbSegment")
                .into_iter()
                .find(|segment| text_prop(segment, "label") == "Standups")
                .unwrap_or_else(|| panic!("no Standups in\n{}", dump(view.tree())))
                .key
                .clone();
            view.fire_with(&above, "activate", None).unwrap();
            assert!(
                matches!(
                    view.poll_events().as_slice(),
                    [tilolang_runtime::ViewEvent::Open { target, .. }] if *target == standups
                ),
                "pressing a place opens the note it names"
            );

            // A phone keeps the one place above the note: the trail is shorter, and still opens it.
            view.set_space("", tilolang_runtime::Space::from_rem(24.4, 50.0));
            view.poll_patches().unwrap();
            assert_eq!(
                trail(&view),
                ["Standups", "Monday"],
                "a narrow page keeps the note it stands under"
            );

            // A note at the top of the tree stands nowhere: it shows no path.
            view.fire_with(&tree, "select", Some(&Value::resource(&plan)))
                .unwrap();
            view.poll_patches().unwrap();
            assert!(
                trail(&view).is_empty(),
                "a note of nothing shows no trail: {}",
                dump(view.tree())
            );
            assert!(
                line_says(&view, "Created"),
                "and still says when it was made"
            );
        }

        phase the_note_counts_real_checkboxes_as_the_body_changes;
        {
            let n = Notes::new();
            let plan = n.titled("Field trip");
            let mut view = n.window();
            let tree = the_tree(&view).key.clone();
            view.fire_with(&tree, "select", Some(&Value::resource(&plan))).unwrap();
            view.poll_patches().unwrap();
            let edit = |view: &mut ViewInstance, rich| {
                let body = of_kind(view.tree(), "ui.BlockEditor")[0].key.clone();
                view.edit(&body, &Value::Rich(rich)).unwrap();
                view.poll_patches().unwrap();
            };
            edit(&mut view, RichValue::from_markdown(
                "- [ ] Pack recorder\n  - [x] Charge batteries\n  - [ ] Test microphone\n- Camera\n\n```\n- [x] Example\n```"
            ).unwrap());
            assert!(line_says(&view, "1/3 done"), "{:?}", said(&view));
            edit(&mut view, RichValue::from_markdown("- [x] Pack recorder").unwrap());
            assert!(line_says(&view, "1/1 done"), "{:?}", said(&view));
            edit(&mut view, RichValue::from_text("- [ ] Type this literally"));
            assert!(of_kind(view.tree(), "ui.ProgressRing").is_empty());
        }

        phase a_page_from_another_service_says_it_moved_here;
        // A page another service held arrives here when it is imported: its line says it was moved
        // here rather than written here, which is the day its history names.
        {
            let n = Notes::new();
            let page = n.import_page(
                "Q3 plan.md",
                "# Q3 plan\n\nShip the offline editor.\n",
                "Ada",
                "Outline",
                "https://outline.example/doc/1",
            );
            let mut view = n.window();
            view.fire_with(
                &the_tree(&view).key.clone(),
                "select",
                Some(&Value::resource(&page)),
            )
            .unwrap();
            view.poll_patches().unwrap();
            assert!(line_says(&view, "Moved here"), "{}", dump(view.tree()));
            assert!(
                !line_says(&view, "Created"),
                "it was not written here: {}",
                dump(view.tree())
            );
            assert_eq!(moments(&view)[..1], ["2026-06-30T08:00:00Z"]);
        }

        phase a_page_made_from_a_block_is_a_note_titled_with_its_words;
        // The editor's `/` menu offers a picture and a page of the note's own, which only the app can
        // give it: a page made from a block is a note under the open one, titled with the words that
        // stood in the block, and the block is handed back to the editor as the link to that note.
        {
            let n = Notes::new();
            let plan = n.titled("Q3 plan");
            let mut view = n.window();
            let editors = of_kind(view.tree(), "ui.BlockEditor");
            let editor = editors.first().expect("the open note's body is the editor");
            assert_eq!(
                editor.props.get("slash"),
                Some(&Value::List(vec![
                    Value::text("image"),
                    Value::text("page"),
                ])),
                "the view offers the commands only it can carry out: {}",
                dump(view.tree())
            );
            let key = editor.key.clone();
            // What the editor reports when a person chooses a page in its `/` menu: the words the
            // block said, which title the note it makes.
            view.fire_with(&key, "slash_page", Some(&Value::text("Meeting notes")))
                .expect("the view makes the page");
            view.poll_patches().unwrap();

            assert_eq!(
                labels(&view),
                ["Q3 plan", "Meeting notes"],
                "the page stands under the open note: {}",
                dump(view.tree())
            );
            let made = node_titled(&view, "Meeting notes");
            assert_eq!(
                parent_of_node(made).map(|parent| parent.id_string()),
                Some(plan.id_string()),
                "it is the note's own page"
            );
            let made = match made.props.get("item") {
                Some(Value::Ref(at)) => ResourceRef::clone(&at.target),
                other => panic!("the row names its note, not {other:?}"),
            };
            // The block the page was made from is handed to the editor with the note it became:
            // the words the person wrote there read as the page from now on.
            let editor = of_kind(view.tree(), "ui.BlockEditor")
                .into_iter()
                .next()
                .expect("the open note's body is the editor");
            assert_eq!(
                editor.props.get("link"),
                Some(&Value::text("1")),
                "the editor is asked to link the block the page was made from: {}",
                dump(view.tree())
            );
            assert_eq!(
                note_prop(editor, "link_to").map(|note| note.id_string()),
                Some(made.id_string()),
                "the block becomes the link to the note the press made"
            );
        }

        phase a_chosen_picture_is_written_where_the_person_is_writing;
        // A picture the person chooses is handed to the editor, which writes it where they are
        // writing — the block the caret is in — rather than at the end of the note, and the note
        // keeps the name it came in as for an export.
        {
            let n = Notes::new();
            let note = returned_ref(n.call(
                "new_note",
                vec![
                    Value::resource(&n.nb),
                    Value::text("Plan"),
                    Value::text("Ship the offline editor."),
                ],
            ));
            let picture = n.device.keeping("fox.png", "image/png", &png());
            let address = picture.url();
            n.call(
                "place_image",
                vec![Value::resource(&note), Value::file(picture)],
            );
            let view = n.window();
            let editor = of_kind(view.tree(), "ui.BlockEditor")
                .into_iter()
                .next()
                .expect("the open note's body is the editor");
            assert_eq!(
                editor.props.get("insert"),
                Some(&Value::text(format!("{address}:1"))),
                "the picture is handed to the editor, which writes it in at the caret: {}",
                dump(view.tree())
            );
            assert_eq!(
                n.images_of(&note),
                vec![(Value::text(address.clone()), Value::text("fox.png"))],
                "the note keeps the picture's name, which an export writes beside it"
            );
            // The editor reports the picture it wrote in with its own word for it: the name the
            // note already holds stays.
            view.fire_with(
                &editor.key,
                "image",
                Some(&Value::List(vec![
                    Value::text("Image"),
                    Value::text(address.clone()),
                ])),
            )
            .expect("the view takes the picture");
            assert_eq!(
                n.images_of(&note),
                vec![(Value::text(address), Value::text("fox.png"))],
                "the picture keeps the name it came in as"
            );
        }

        phase the_note_page_says_where_the_note_stands;
        {
            let n = Notes::new();
            let plan = n.titled("Q3 plan");
            let meetings = n.child_of(&plan);
            n.call(
                "retitle",
                vec![Value::resource(&meetings), Value::text("Meetings")],
            );
            let editor = n.rt.open_resource(&me(), &meetings, None).unwrap();
            assert_eq!(text_prop(editor.tree(), "content_kind"), "document");
            let shell = of_kind(editor.tree(), "ui.NavShell")[0];
            assert_eq!(
                text_prop(shell, "title"),
                "Meetings",
                "the bar names the note: {}",
                dump(editor.tree())
            );
            assert_eq!(
                text_prop(of_kind(editor.tree(), "ui.TextInput")[0], "placeholder"),
                "Untitled",
                "and the page edits its title"
            );
        }

        phase concurrent_body_edits_on_two_replicas_converge;
        {
            let discussion = App::compile(DISCUSSION, &[]);
            let app = App::compile(SOURCE, &[discussion.meta().clone()]);
            let (store_a, store_b) = (Peer::new(), Peer::new());
            let rt_a = Runtime::new(store_a.store.clone(), TestAuthority::new()).unwrap();
            let rt_b = Runtime::new(store_b.store.clone(), TestAuthority::new()).unwrap();
            discussion.load(&rt_a);
            discussion.load(&rt_b);
            app.load(&rt_a);
            app.load(&rt_b);
            let nb = rt_a.create("Notebook").unwrap();
            let note = returned_ref(
                rt_a.invoke_action(
                    &me(),
                    (app.action("new_note").as_str(), vec![Value::resource(&nb)]),
                )
                .unwrap(),
            );
            sync(&store_a, &store_b).unwrap();

            let editor = |rt: &Runtime| {
                rt.open_view(
                    &me(),
                    &app.view("note_editor"),
                    vec![Value::resource(&note)],
                )
                .unwrap()
            };
            let (view_a, view_b) = (editor(&rt_a), editor(&rt_b));
            // The body is the editor's document; it hands over the whole text it holds.
            let body = |v: &tilolang_runtime::ViewInstance| {
                let inputs = of_kind(v.tree(), "ui.BlockEditor");
                let [input] = inputs.as_slice() else {
                    panic!("the editor draws one document, the body: {inputs:#?}");
                };
                input.key.clone()
            };
            let rich = |text: &str| Value::Rich(RichValue::from_text(text));
            view_a.edit(&body(&view_a), &rich("Hello")).unwrap();
            sync(&store_a, &store_b).unwrap();

            view_a.edit(&body(&view_a), &rich("Hello world")).unwrap();
            view_b.edit(&body(&view_b), &rich("Big Hello")).unwrap();
            sync(&store_a, &store_b).unwrap();

            let written = |rt: &Runtime| match rt.read(&note, "body").unwrap() {
                Value::Rich(body) => body.written_text(),
                other => panic!("the body is rich text, not {other:?}"),
            };
            let (a, b) = (written(&rt_a), written(&rt_b));
            assert_eq!(a, b, "both replicas hold the same body");
            assert_eq!(a, "Big Hello world", "and it keeps both people's words");
        }

        phase a_mark_stays_on_its_words_when_someone_types_before_them;
        // Ben makes "world" bold while Ada types before it: the bold is on "world" still, where
        // Ada's words pushed it, on both devices.
        {
            let two = TwoEditors::new("Hello world");
            two.write(true, "Big Hello world");
            two.write(false, "Hello **world**");
            two.sync();
            let (a, b) = two.bodies();
            assert_eq!(a.markdown(), "Big Hello **world**", "the bold moved with its word");
            assert_eq!(b.markdown(), a.markdown(), "both devices read alike");
        }

        phase overlapping_marks_made_at_once_both_stay;
        // Ada makes "Hello wo" bold while Ben makes "lo world" italic: both marks stay, each on
        // the words it was made on.
        {
            let two = TwoEditors::new("Hello world");
            two.write(true, "**Hello wo**rld");
            two.write(false, "Hel*lo world*");
            two.sync();
            let mut wanted = [
                RichValue::from_markdown("**Hello wo**rld").unwrap(),
                RichValue::from_markdown("Hel*lo world*").unwrap(),
            ]
            .iter()
            .flat_map(marks_of)
            .collect::<Vec<_>>();
            wanted.sort_by(|a, b| (&a.name, a.start, a.end).cmp(&(&b.name, b.start, b.end)));
            let (a, b) = two.bodies();
            assert_eq!(marks_of(&a), wanted, "both marks stay: {}", a.markdown());
            assert_eq!(marks_of(&b), wanted, "on both devices");
        }

        phase what_is_typed_at_a_bolds_end_is_bold_as_the_editor_says;
        // The editor says whether a word typed at the end of a bold run is bold: it is when the
        // editor carries the bold on, and is not when the editor types it plain. A word typed
        // there by someone else while the run is made bold stays as they typed it: the bold is on
        // the words that were there when it was made.
        {
            let two = TwoEditors::new("Hello");
            two.write(true, "**Hello**");
            two.write(true, "**Hello!**");
            assert_eq!(two.bodies().0.markdown(), "**Hello!**", "typed on in bold");
            two.write(true, "**Hello!** there");
            assert_eq!(two.bodies().0.markdown(), "**Hello!** there", "typed on plain");

            let two = TwoEditors::new("Hello");
            two.write(true, "**Hello**");
            two.write(false, "Hello there");
            two.sync();
            let (a, b) = two.bodies();
            assert_eq!(a.markdown(), "**Hello** there", "the bold stays on the words it was made on");
            assert_eq!(b.markdown(), a.markdown(), "on both devices");
        }

        phase markdown_added_to_a_note_named_by_its_title;
        // An agent that knows a note by its name writes into it by that name, whatever case it
        // types it in, and one naming no note is refused with why, the notebook unchanged.
        {
            let n = Notes::new();
            let meeting = n.titled("Meeting notes");
            n.titled("Groceries");
            n.call(
                "append_to_note",
                vec![
                    Value::resource(&n.nb),
                    Value::text(" meeting NOTES"),
                    Value::text("- follow up with Sam"),
                ],
            );
            let written = |note: &ResourceRef| match n.rt.read(note, "body").unwrap() {
                Value::Rich(body) => body.written_text(),
                other => panic!("the body is rich text, not {other:?}"),
            };
            assert!(
                written(&meeting).contains("follow up with Sam"),
                "the Markdown lands in the note of that title: {:?}",
                written(&meeting)
            );

            let id = n.app.action("append_to_note");
            let refused = n.rt.invoke_action(
                &me(),
                (
                    id.as_str(),
                    vec![
                        Value::resource(&n.nb),
                        Value::text("Errands"),
                        Value::text("Bread"),
                    ],
                ),
            );
            let why = format!("{refused:?}");
            assert!(why.contains("No note is titled Errands"), "{why}");
            assert_eq!(
                n.rt.project(&n.rt.read(&n.nb, "notes").unwrap())["count"]
                    .as_i64()
                    .unwrap(),
                2,
                "a refused write makes no note"
            );

            let other = n.titled("MEETING NOTES");
            let before = written(&meeting);
            let result = n.rt.invoke_action(
                &me(),
                (id.as_str(), vec![Value::resource(&n.nb), Value::text(" Meeting notes "), Value::text("Private details")]),
            );
            assert!(format!("{result:?}").contains("Several notes"), "{result:?}");
            assert_eq!(written(&meeting), before);
            assert!(written(&other).is_empty());
            n.call("add_text", vec![Value::resource(&other), Value::text("Private details")]);
            assert_eq!(written(&other), "Private details");
            assert_eq!(written(&meeting), before);
        }

        phase text_added_to_a_note_starts_a_paragraph_of_its_own;
        // What a person or an agent adds to a note goes under what it says, as paragraphs of their
        // own: never run on into the end of the note's last paragraph. A note named by its title
        // appends the same way, and a paragraph already written keeps its id.
        {
            let n = Notes::new();
            let note = n.titled("Groceries");
            let add = |text: &str| n.call("add_text", vec![Value::resource(&note), Value::text(text)]);
            add("Bread and milk");
            let first = n.body_of(&note).blocks[0].id.clone();
            add("The budget is for bread.");
            n.call(
                "append_to_note",
                vec![
                    Value::resource(&n.nb),
                    Value::text(" GROCERIES "),
                    Value::text("- eggs"),
                ],
            );

            let body = n.body_of(&note);
            let said: Vec<(&str, &str)> = body
                .blocks
                .iter()
                .map(|block| (block.kind.as_str(), block.text.as_str()))
                .collect();
            assert_eq!(
                said,
                [
                    ("paragraph", "Bread and milk"),
                    ("paragraph", "The budget is for bread."),
                    ("list_item", "eggs"),
                ],
                "each addition is a paragraph of its own: {:?}",
                body.written_text()
            );
            assert_eq!(
                body.blocks[0].id, first,
                "the paragraph written first keeps its id, edited rather than replaced"
            );
        }

        phase a_picture_the_editor_puts_in_is_named_by_the_note;
        // A picture the editor put into a note's body is named by the note, so an export writes it
        // beside the note under the name it came in as.
        {
            let n = Notes::new();
            let note = returned_ref(n.call(
                "new_note",
                vec![
                    Value::resource(&n.nb),
                    Value::text("Plan"),
                    Value::text("Ship the offline editor."),
                ],
            ));
            let view = n.window();
            let editor = of_kind(view.tree(), "ui.BlockEditor")
                .into_iter()
                .next()
                .expect("the open note's body is the editor")
                .key
                .clone();
            // What the editor says of a picture it wrote in at the caret: its name, then where its
            // bytes were kept.
            view.fire_with(
                &editor,
                "image",
                Some(&Value::List(vec![
                    Value::text("Pasted image.png"),
                    Value::text("tilo-blob://pixels"),
                ])),
            )
            .expect("the view takes the picture");
            assert_eq!(
                n.images_of(&note),
                vec![(
                    Value::text("tilo-blob://pixels"),
                    Value::text("Pasted image.png")
                )],
                "the note keeps the picture's name beside the address of its bytes"
            );
        }

        phase an_exported_note_names_its_picture_path_as_it_is;
        // A note's export names its picture's file as the path it is, in angle brackets: a bare
        // Markdown destination cannot hold the space a folder's name may have, and the writer would
        // percent-encode it, so a reader would find no such file.
        {
            let n = Notes::new();
            let note = n.titled("Q3 plan");
            let picture = n.device.keeping("fox.png", "image/png", &png());
            n.call(
                "insert_image",
                vec![Value::resource(&note), Value::file(picture)],
            );
            let exported = match n.call("export_note", vec![Value::resource(&note)]) {
                InvokeOutcome::Done(Value::File(file)) => (*file).clone(),
                other => panic!("a note's export: {other:?}"),
            };
            let bytes = n.device.read(&exported.hash).expect("the export's bytes");
            let files = bounded_zip::read_zip_parts(&bytes, &bounded_zip::ZipLimits::default())
                .expect("the export is an archive");
            let page = files
                .iter()
                .find(|(name, _)| name == "Q3 plan.md")
                .map(|(_, bytes)| String::from_utf8(bytes.clone()).expect("Markdown is text"))
                .expect("the note's Markdown");
            assert!(
                page.contains("](<Q3 plan/images/fox.png>)"),
                "the picture's path is the path it is, in angle brackets: {page}"
            );
            assert!(
                files
                    .iter()
                    .any(|(name, _)| name == "Q3 plan/images/fox.png"),
                "and the file it names is in the archive: {:?}",
                files.iter().map(|(name, _)| name).collect::<Vec<_>>()
            );
        }
    }

    /// Ctrl+/ opens the system's keyboard reference: the command runs the session's `shortcut`
    /// with the session's wire name, so the sheet is the desktop's own, listing the keys as the
    /// person's settings give them, rather than a second sheet of this app's.
    #[test]
    fn ctrl_slash_opens_the_systems_keyboard_reference() {
        use ui::shortcut_table::ShortcutAction;

        /// What the window sends on, kept as it goes: a host runs each and answers.
        #[derive(Clone, Default)]
        struct Sends(std::rc::Rc<std::cell::RefCell<Vec<Invocation>>>);

        impl Invoker for Sends {
            fn invoke(&self, invocation: &Invocation) -> Invoked {
                self.0.borrow_mut().push(invocation.clone());
                Invoked::Done(Value::Unit)
            }
        }

        let notes = Notes::new();
        let sends = Sends::default();
        notes.rt.set_foreign_invoker(sends.clone());
        let action = notes
            .app
            .meta()
            .action_named("keyboard_shortcuts")
            .expect("the app offers the reference");
        assert_eq!(
            action.key.as_deref(),
            Some("Ctrl+/"),
            "the chord the window answers"
        );
        // What the command asks the session for is the desktop's own guide, by its id. It
        // reaches the system, so it runs as the person's own step, admitted.
        let run = vec![Value::resource(&notes.nb)];
        let outcome =
            notes
                .rt
                .invoke_approved_through(&me(), None, (action.id.as_str(), run), None);
        assert!(
            matches!(outcome, Ok(InvokeOutcome::Done(_))),
            "the command runs: {outcome:?}"
        );
        let sent = sends
            .0
            .borrow()
            .last()
            .cloned()
            .expect("the session is asked");
        let Invocation::Action { name, args, .. } = sent else {
            panic!("the shortcut is an action of the session");
        };
        assert_eq!(name, "shortcut", "the session's shortcut verb");
        assert_eq!(sends.0.borrow().len(), 1);
        let [(key, Value::Text(id))] = args.as_slice() else {
            panic!("one shortcut argument");
        };
        assert_eq!(key, "action");
        let decode = |value: &str| {
            serde_json::from_value::<ShortcutAction>(serde_json::Value::String(value.to_owned()))
        };
        assert!(decode("unknown_shortcut").is_err());
        assert!(decode("shortcut-help").is_err());
        assert_eq!(
            decode("shortcut_help").unwrap(),
            ShortcutAction::ShortcutHelp
        );
        assert_eq!(decode(id).unwrap(), ShortcutAction::ShortcutHelp);
    }
    /// A note's link is copied as the `[[note]]` another note writes, the app says which note it
    /// copied, and the person may close that line.
    #[test]
    fn a_notes_link_is_copied_and_the_notice_closed() {
        let notes = Notes::new();
        let note = notes.new_note();
        notes.call(
            "retitle",
            vec![Value::resource(&note), Value::text("Trip to Lisbon")],
        );
        notes.call("copy_link", vec![Value::resource(&note)]);
        assert_eq!(notes.clipboard.text(), "[[Trip to Lisbon]]");
        assert_eq!(
            match notes.rt.read(&notes.nb, "notice").unwrap() {
                Value::Text(said) => said,
                other => panic!("the notice reads {other:?}"),
            },
            "Copied link to Trip to Lisbon"
        );
        notes.call("dismiss_notice", vec![Value::resource(&notes.nb)]);
        assert_eq!(
            match notes.rt.read(&notes.nb, "notice").unwrap() {
                Value::Text(said) => said,
                other => panic!("the notice reads {other:?}"),
            },
            ""
        );
    }

    /// A Markdown file larger than the words an action reads is refused with a sentence naming
    /// it: the note it would have made says why instead of holding what no person writes in one.
    #[test]
    fn a_markdown_file_too_big_to_read_is_refused_with_its_sentence() {
        let notes = Notes::new();
        let big = Value::file(FileValue::new(
            "Big.md",
            "text/markdown",
            1_048_577,
            "ab".repeat(32),
        ));
        let made =
            returned_ref(notes.call("import_markdown", vec![Value::resource(&notes.nb), big]));
        match notes.rt.read(&made, "body").unwrap() {
            Value::Rich(body) => {
                let said = body.written_text();
                assert!(
                    said.contains("Big.md") && said.contains("more than"),
                    "the note says why: {said}"
                );
            }
            other => panic!("the note reads {other:?}"),
        }
    }

    /// An archive holding more pages than a person brings over in one go is refused whole, with
    /// its own sentence, and no page of it becomes a note.
    #[test]
    fn an_archive_over_256_pages_is_refused_whole() {
        let notes = Notes::new();
        let pages: Vec<(String, Vec<u8>)> = (0..257)
            .map(|i| (format!("page-{i}.md"), b"# A page\n".to_vec()))
            .collect();
        let entries: Vec<(&str, &[u8])> = pages
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
            .collect();
        let archive = notes.device.archive("Pages.zip", &entries);
        notes.call(
            "import_archive",
            vec![Value::resource(&notes.nb), Value::file(archive)],
        );
        let made = match notes.rt.read(&notes.nb, "notes").unwrap() {
            Value::List(items) if items.len() == 1 => match items.into_iter().next() {
                Some(Value::Ref(at)) => std::rc::Rc::unwrap_or_clone(at.target),
                other => panic!("the notes hold {other:?}"),
            },
            other => panic!("only the note that says why, not: {other:?}"),
        };
        match notes.rt.read(&made, "body").unwrap() {
            Value::Rich(body) => {
                assert_eq!(body.written_text(), "The export holds more than 256 pages");
            }
            other => panic!("the note reads {other:?}"),
        }
    }
}

/// What a search answers is held to the contract the app publishes: each match by its own
/// fields — the value the code built — or by the reference to a resource it holds beside.
#[test]
fn a_note_search_answers_the_contract_it_publishes() {
    use std::sync::Arc;

    use serde_json::json;
    use tilolang_runtime::SourceWords;
    use tilolang_tilo::publish::{ActionTypes, Planner, publish_resource};

    let (ada, _) = workspace();
    let meta = ada.host.package(NOTES_APP).unwrap().meta;
    let planner: Arc<dyn Planner> = Arc::new(crate::surface::Recording);
    let note = publish_resource(
        &ActionTypes::new(&meta, &planner, &SourceWords),
        "Note",
        "n1",
        "Trip to Lisbon",
    );
    let find = note
        .actions
        .iter()
        .find(|spec| spec.id == "find_text")
        .expect("the app publishes the search");
    let held = |value: serde_json::Value| {
        find.contract.result.validate(&tilo_actions::ActionOutput {
            value: Some(value),
            resources: Vec::new(),
        })
    };
    held(json!([{"at": 2, "words": "Pack the charger cable."}]))
        .expect("a match is answered by its own fields, as the code built it");
    held(json!([{
        "app": NOTES_APP,
        "kind": "tl.so.tilo.notes.Found",
        "id": "f1",
        "label": "",
    }]))
    .expect("a match the workspace holds is answered by the reference to it");
    assert!(
        held(json!([["2", "Pack the charger cable."]])).is_err(),
        "a match is no bare pair of values"
    );
}
