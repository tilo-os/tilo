#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test fixtures: a failed step is the assertion"
)]

use automerge::AutoCommit;
use tilo_automerge::ApplyIncoming as _;
use tilo_desktop_model::ownership::{OpenedBy, SharedDesktop};
use tilo_desktop_model::{
    Layout, Strip, StripId, Tab, TileContent, WindowGroup, WindowWidth, Workspace, WorkspaceId,
    shared_resource,
};

use tilo_desktop_model::person_view::PersonView;

use crate::{Applying, LayoutAction, NotApplied, Shown, Written};

/// When the tests' changes are made.
const AT: i64 = 1_763_000_000;

const PERSON: &str = "ada";

fn agent_run() -> OpenedBy {
    OpenedBy {
        run: "agent-session:7".into(),
        agent: tilo_member_types::MemberId::agent("scribe", PERSON),
        label: "Scribe".into(),
        title: "File the receipts".into(),
    }
}

fn no_resource(_: &str, _: &str) -> Option<Shown> {
    None
}

fn applying() -> Applying<'static> {
    Applying {
        by_the_person: true,
        author: PERSON,
        shows: &no_resource,
        records: &[],
    }
}

/// The change `action` makes of the shared layout `doc`, made by someone keeping no view of it yet.
fn apply_to_document(
    doc: &AutoCommit,
    action: &LayoutAction,
    applying: &Applying<'_>,
    at: i64,
) -> Result<Option<Vec<u8>>, NotApplied> {
    crate::apply_to_document(doc, &AutoCommit::new(), action, applying, at)
        .map(|written| written.layout)
}

fn open(app: &str, record: &str) -> LayoutAction {
    LayoutAction::OpenWindow {
        app: app.into(),
        title: app.into(),
        record: record.into(),
        opened_by: Some(agent_run()),
    }
}

fn tab(id: u64, app: &str) -> Tab {
    Tab {
        id,
        title: app.into(),
        tile: TileContent::LocalApp {
            app_id: app.into(),
            label: app.into(),
            note: String::new(),
        },
        app_title: None,
        view: String::new(),
        pinned: false,
    }
}

fn group(id: u64, tab: Tab) -> WindowGroup {
    WindowGroup {
        id,
        active_tab: tab.id,
        tabs: vec![tab],
        width: WindowWidth::Normal,
        maximized: false,
        focus_history: Vec::new(),
    }
}

/// A layout of `strips`, its windows showing `records`, as one shared desktop change.
fn layout_of(strips: Vec<Strip>, records: Vec<(u64, String)>) -> AutoCommit {
    let mut workspace = Workspace::new(WorkspaceId::from_u128(1), "Workspace");
    workspace.strips = strips;
    // Every window on a layout a shell writes has its place on the canvas.
    let Workspace { strips, layout, .. } = &mut workspace;
    layout.place_missing(strips);
    let desktop = SharedDesktop {
        tree: Layout {
            workspaces: vec![workspace],
            ..Layout::default()
        },
        records,
        items: Vec::new(),
        authors: std::collections::BTreeMap::new(),
        opened_by: std::collections::BTreeMap::new(),
    };
    let mut doc = AutoCommit::new();
    shared_resource::write(&mut doc, &desktop).unwrap();
    doc.commit();
    doc
}

/// A layout with the person's strip (Chat) and the strip the agent's task runs on (Notes).
fn layout() -> AutoCommit {
    layout_of(
        vec![
            Strip {
                id: StripId(10),
                name: "Mine".into(),
                window_groups: vec![group(20, tab(21, "so.tilo.chat"))],
            },
            Strip {
                id: StripId(11),
                name: "Task".into(),
                window_groups: vec![group(30, tab(31, "so.tilo.notes"))],
            },
        ],
        vec![(21, "chat-record".into()), (31, "notes-record".into())],
    )
}

/// One Notes window, its record noted as `records` says.
fn notes_layout(records: Vec<(u64, String)>) -> AutoCommit {
    layout_of(
        vec![Strip {
            id: StripId(10),
            name: "Main".into(),
            window_groups: vec![group(20, tab(21, "so.tilo.notes"))],
        }],
        records,
    )
}

fn with(doc: &AutoCommit, change: &[u8]) -> AutoCommit {
    let mut doc = doc.clone();
    doc.load_incoming(change).unwrap();
    doc
}

fn read(doc: &AutoCommit) -> SharedDesktop {
    shared_resource::read(doc, None).expect("a desktop")
}

/// An agent's window opens on the layout as its person's, noting the record it shows and the run
/// that opened it; opening the same record again changes nothing.
#[test]
fn an_agents_window_opens_with_its_record_and_its_run() {
    let doc = layout();
    let action = open("so.tilo.files", "files-record");
    let change = apply_to_document(&doc, &action, &applying(), AT)
        .expect("the window is opened")
        .expect("a tab is added");
    let doc = with(&doc, &change);
    let desktop = read(&doc);
    let (added, _) = desktop
        .records
        .iter()
        .find(|(_, record)| record == "files-record")
        .expect("the tab shows the record the agent works in");
    let added = *added;
    assert!(
        matches!(&desktop.tree.tab(added).unwrap().tile, TileContent::LocalApp { app_id, .. } if app_id == "so.tilo.files")
    );
    assert_eq!(
        desktop.authors.get(&added).map(String::as_str),
        Some(PERSON)
    );
    assert_eq!(desktop.opened_by.get(&added), Some(&agent_run()));
    assert_eq!(
        apply_to_document(&doc, &action, &applying(), AT),
        Ok(None),
        "a record already on the layout stays where it is"
    );
}

/// A member closes a window of the shared layout: it leaves the layout with what was noted beside
/// it, the rest stays where it was, and closing it again changes nothing.
#[test]
fn a_closed_window_leaves_the_layout_with_its_record_note() {
    let doc = layout();
    let close = LayoutAction::Close { place: 21 };
    let change = apply_to_document(&doc, &close, &applying(), AT)
        .expect("the layout writes")
        .expect("the window was there");
    let doc = with(&doc, &change);
    let desktop = read(&doc);
    assert!(
        desktop.tree.tab(21).is_none(),
        "the window is gone: {desktop:?}"
    );
    assert!(
        !desktop.records.iter().any(|(tab, _)| *tab == 21),
        "its record note went with it"
    );
    assert!(desktop.tree.tab(31).is_some(), "the other window stays");
    assert_eq!(apply_to_document(&doc, &close, &applying(), AT), Ok(None));
}

/// Notes keeps its notes in its primary record, which a person's own Notes window shows and notes
/// on the layout in the wire spelling (empty): no second window opens on the same record. The
/// empty spelling is every app's primary record, so a primary of another app still gets its window.
#[test]
fn a_primary_record_a_persons_window_shows_opens_no_second_window() {
    let doc = notes_layout(vec![(21, String::new())]);
    assert_eq!(
        apply_to_document(&doc, &open("so.tilo.notes", ""), &applying(), AT),
        Ok(None),
        "the person's Notes window shows the note"
    );
    let change = apply_to_document(&doc, &open("so.tilo.chat", ""), &applying(), AT)
        .expect("the window is opened")
        .expect("another app's primary record opens its own window");
    let desktop = read(&with(&doc, &change));
    let groups = &desktop.tree.workspaces[0].strips[0].window_groups;
    assert_eq!(groups.len(), 2, "beside the Notes window: {desktop:?}");
    assert_eq!(groups[0].id, 20);
}

/// A person's Notes window still loading has noted no record yet: it is about to show Notes'
/// primary record, so the note the agent makes there opens no second window beside it.
#[test]
fn a_window_still_opening_its_apps_primary_record_gets_no_second() {
    let doc = notes_layout(Vec::new());
    assert_eq!(
        apply_to_document(&doc, &open("so.tilo.notes", ""), &applying(), AT),
        Ok(None)
    );
    assert!(
        matches!(
            apply_to_document(
                &doc,
                &open("so.tilo.notes", "a-page-record"),
                &applying(),
                AT
            ),
            Ok(Some(_))
        ),
        "a record of its own still gets its window"
    );
}

/// A device that holds no layout of the workspace starts none, and says so.
#[test]
fn a_device_without_the_layout_starts_none() {
    assert_eq!(
        crate::apply_to_document(
            &AutoCommit::new(),
            &AutoCommit::new(),
            &open("so.tilo.files", "files-record"),
            &applying(),
            AT
        ),
        Err(NotApplied::NoLayout)
    );
}

/// A window the layout no longer holds is left as it is: whoever asked saw the layout a moment
/// ago, and someone else closed it since.
#[test]
fn an_action_on_a_window_gone_changes_nothing() {
    let doc = layout();
    for action in [
        LayoutAction::Position {
            place: 99,
            x: 10,
            y: 10,
        },
        LayoutAction::Activate { place: 99 },
        LayoutAction::Close { place: 99 },
    ] {
        assert_eq!(apply_to_document(&doc, &action, &applying(), AT), Ok(None));
    }
}

/// A window just opened comes forward in its opener's view of the layout: the strip and group
/// holding it and it in front of that group, laid over the shared layout so it is the one in front.
#[test]
fn a_window_just_opened_comes_forward_in_the_persons_view() {
    let doc = layout();
    let written = crate::apply_to_document(
        &doc,
        &AutoCommit::new(),
        &open("so.tilo.tasks", ""),
        &applying(),
        AT,
    )
    .expect("the window is opened");
    let placed = with(&doc, &written.layout.expect("a tab is added"));
    let view = with(
        &AutoCommit::new(),
        &written.view.expect("the view is written"),
    );
    let desktop = read(&placed);
    let (opened, _) = desktop
        .records
        .iter()
        .find(|(tab, _)| {
            desktop
                .tree
                .tab(*tab)
                .is_some_and(|tab| tab.title == "so.tilo.tasks")
        })
        .expect("the window is on the layout");
    let kept = PersonView::read(&view);
    let mut tree = desktop.tree.clone();
    let workspace = WorkspaceId::from_u128(1);
    kept.applied(&mut tree, workspace);
    let strip = *tree
        .active_strip
        .get(&workspace)
        .expect("a strip is in front");
    let group = *tree.active_group.get(&strip).expect("a group is in front");
    assert_eq!(
        kept.front_tab.get(&group),
        Some(opened),
        "it is in front of its group"
    );
    assert!(
        tree.workspaces[0]
            .strips
            .iter()
            .find(|held| held.id == strip)
            .is_some_and(|held| held.window_groups.iter().any(|window| window.id == group)),
        "the group in front stands in the strip in front"
    );
}

/// Bringing a window forward writes the person's view and leaves the layout the workspace shares
/// as it was; bringing it forward again writes nothing.
#[test]
fn bringing_a_window_forward_is_the_persons_view_alone() {
    let doc = layout();
    let activate = LayoutAction::Activate { place: 31 };
    let written = crate::apply_to_document(&doc, &AutoCommit::new(), &activate, &applying(), AT)
        .expect("the view writes");
    assert_eq!(written.layout, None, "the shared layout does not move");
    let view = with(
        &AutoCommit::new(),
        &written.view.expect("the view is written"),
    );
    let kept = PersonView::read(&view);
    assert_eq!(kept.front_strip, Some(StripId(11)));
    assert_eq!(kept.front_group.get(&StripId(11)), Some(&30));
    assert_eq!(kept.front_tab.get(&30), Some(&31));
    assert_eq!(
        crate::apply_to_document(&doc, &view, &activate, &applying(), AT),
        Ok(Written::default()),
        "a window in front already changes nothing"
    );
}
