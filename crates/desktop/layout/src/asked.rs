//! The views asked of a layout ([`tilo_desktop_model::asked`]), placed by the device that holds it:
//! each is a window opened ([`LayoutAction::OpenWindow`]) as any other is.

use automerge::{AutoCommit, ROOT, transaction::Transactable as _};
use tilo_automerge::ApplyIncoming as _;
use tilo_desktop_model::asked::asked;

use crate::{Applying, LayoutAction, NotApplied, apply_to_document};

/// Put every view asked for `person` on the layout `doc` holds, and take each ask out once its
/// window is there. Whether `doc` changed: a layout not here yet keeps its asks for when it is.
///
/// # Errors
///
/// Why a view could not be placed on the layout `doc` holds, other than its holding none yet.
pub fn place_asked(doc: &mut AutoCommit, person: &str, time: i64) -> Result<bool, NotApplied> {
    let mut changed = false;
    for (id, view) in asked(doc) {
        if view.person != person {
            continue;
        }
        let action = LayoutAction::OpenWindow {
            app: view.app_id,
            title: view.title,
            record: view.document,
            opened_by: view.opened_by,
        };
        let applying = Applying {
            by_the_person: true,
            author: &view.person,
            shows: &|_, _| None,
            records: &[],
        };
        // The asker's device had no view of the person's to bring the window forward in, and the
        // person's page brings it forward as it lays the window out.
        match apply_to_document(doc, &AutoCommit::new(), &action, &applying, time) {
            Ok(written) => {
                if let Some(change) = written.layout {
                    doc.load_incoming(&change)
                        .map_err(|error| NotApplied::Unwritten(error.to_string()))?;
                }
            }
            Err(NotApplied::NoLayout) => continue,
            Err(other) => return Err(other),
        }
        doc.delete(ROOT, format!("asked:{id}").as_str())
            .map_err(|error| NotApplied::Unwritten(error.to_string()))?;
        changed = true;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_desktop_model::asked::{AskedView, ask};
    use tilo_desktop_model::ownership::{OpenedBy, SharedDesktop};
    use tilo_desktop_model::{Layout, Strip, StripId, Workspace, WorkspaceId, shared_resource};

    /// When the tests' changes are made.
    const AT: i64 = 1_763_000_000;

    fn layout() -> AutoCommit {
        let mut workspace = Workspace::new(WorkspaceId::from_u128(1), "Workspace");
        workspace.strips = vec![Strip::new(StripId(10), "Main")];
        let desktop = SharedDesktop {
            tree: Layout {
                workspaces: vec![workspace],
                ..Layout::default()
            },
            ..SharedDesktop::default()
        };
        let mut doc = AutoCommit::new();
        shared_resource::write(&mut doc, &desktop).unwrap();
        doc.commit();
        doc
    }

    fn notes(person: &str) -> AskedView {
        AskedView {
            app_id: "so.tilo.notes".into(),
            title: "Notes".into(),
            document: String::new(),
            person: person.into(),
            opened_by: Some(OpenedBy {
                run: "agent-session:1".into(),
                agent: tilo_member_types::MemberId::agent("claude-code-0a1b2c3d4e", "ada"),
                label: "Claude Code".into(),
                title: String::new(),
            }),
        }
    }

    /// A device without the layout asks in a document of its own; the person's page, holding the
    /// layout, takes the ask in and puts the window there, named as the agent session's, and the
    /// ask is gone.
    #[test]
    fn an_ask_from_a_device_without_the_layout_is_placed_by_the_page_that_holds_it() {
        let mut asking = AutoCommit::new();
        ask(&mut asking, "notes", &notes("ada")).unwrap();
        asking.commit();
        let mut page = layout();
        page.merge_incoming(&mut asking).unwrap();
        assert_eq!(asked(&page).len(), 1);
        assert!(place_asked(&mut page, "ada", AT).unwrap());
        page.commit();
        let desktop = shared_resource::read(&page, None).unwrap();
        let [(tab, shown)] = desktop.records.as_slice() else {
            panic!("one window: {desktop:?}");
        };
        assert_eq!(shown, "");
        assert_eq!(
            desktop
                .opened_by
                .get(tab)
                .map(|session| session.label.as_str()),
            Some("Claude Code")
        );
        assert!(asked(&page).is_empty(), "the ask is taken out once placed");
        assert!(
            !place_asked(&mut page, "ada", AT).unwrap(),
            "nothing left to place"
        );
    }

    /// Someone else's page leaves the ask for the person's own; a device with no layout yet keeps
    /// it for when it has one.
    #[test]
    fn an_ask_waits_for_its_persons_layout() {
        let mut page = layout();
        ask(&mut page, "notes", &notes("ada")).unwrap();
        assert!(!place_asked(&mut page, "bo", AT).unwrap());
        assert_eq!(asked(&page).len(), 1, "Bo's page leaves Ada's ask");
        let mut bare = AutoCommit::new();
        ask(&mut bare, "notes", &notes("ada")).unwrap();
        assert!(!place_asked(&mut bare, "ada", AT).unwrap());
        assert_eq!(asked(&bare).len(), 1, "kept until a layout is there");
    }
}
