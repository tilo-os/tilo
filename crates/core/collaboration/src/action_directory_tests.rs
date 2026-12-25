use super::*;
use tilo_actions::{ActionSpec, OperationKind, ResourceSpec};

fn action(id: &str, label: &str, kind: OperationKind) -> ActionSpec {
    ActionSpec::operation(id, label, kind, "test.directory", &0usize).unwrap()
}

/// An app with two lists, each with a view and an edit, and a child item.
fn resources(items: usize) -> Vec<ResourceSpec> {
    let list = |id: &str, label: &str| {
        let mut list = ResourceSpec::new(id, "test.list", label)
            .with_action(action("view", "Show", OperationKind::View).reads_document())
            .with_action(action("add", "Add item", OperationKind::Effect));
        for item in 0..items {
            list = list.with_child(
                ResourceSpec::new(format!("{id}/{item}"), "test.item", format!("Item {item}"))
                    .with_action(action("view", "Show", OperationKind::View).reads_document()),
            );
        }
        list
    };
    vec![list("todos", "Todos"), list("done", "Done")]
}

fn published(items: usize) -> PublishedDirectory {
    let resources = resources(items);
    let mut directory = PublishedDirectory::default();
    directory.publish(&resources, &tilo_actions::api::survey(&resources));
    directory
}

fn query() -> ActionDirectoryQuery {
    ActionDirectoryQuery {
        peer_id: 1,
        revision: String::new(),
        cursor: Vec::new(),
        needle: String::new(),
        parent_resource: String::new(),
        max_results: 64,
        max_bytes: 64 * 1024,
        max_work: 512,
        max_depth: 4,
        resource_name: String::new(),
    }
}

#[test]
fn extending_a_list_publishes_the_same_directory_as_a_whole_survey() {
    // A prompted action without a fixed encoder, as in a hosted document.
    let mut before = resources(2);
    before.push(
        ResourceSpec::new("tools", "test.tools", "Tools").with_action(
            ActionSpec::prompted_operation(
                "say",
                "Say",
                "Message",
                "",
                OperationKind::Effect,
                "test.say",
                |_| unreachable!("discovery never runs an action"),
            ),
        ),
    );
    let mut directory = PublishedDirectory::default();
    directory.publish(&before, &tilo_actions::api::survey(&before));
    let old = directory.page(&ActionDirectoryQuery {
        max_results: 1,
        ..query()
    });
    let prefix = directory.children("todos").unwrap().len();
    let mut after = before.clone();
    let first = after.first_mut().unwrap();
    let added = ResourceSpec::new("next", "test.item", "Third")
        .with_action(action("view", "Show", OperationKind::View))
        .with_child(
            ResourceSpec::new("note", "test.detail", "Details").with_action(action(
                "view",
                "Show",
                OperationKind::View,
            )),
        );
    first.children.push(added.clone());
    let mut delta = first.clone();
    delta.children = vec![added];
    let mut alias = delta.clone();
    alias.children.first_mut().unwrap().semantic_identity =
        tilo_actions::ResourceSemanticIdentity::new("test.item", "todos/0");
    assert!(!directory.append_children(prefix, &alias));
    assert!(!directory.append_children(0, &delta));
    assert_eq!(directory.revision(), Some(old.revision.as_str()));
    assert!(directory.append_children(prefix, &delta));
    assert!(
        directory
            .page(&ActionDirectoryQuery {
                cursor: old.next_cursor,
                ..query()
            })
            .stale_cursor
    );
    let revision = directory.revision().unwrap().to_owned();
    assert_ne!(revision, old.revision);
    // A full publication compares all nodes, actions, disclosures and search order.
    directory.publish(&after, &tilo_actions::api::survey(&after));
    assert_eq!(directory.revision(), Some(revision.as_str()));
}

#[test]
fn explicit_disclosure_uses_the_action_in_its_own_subtree() {
    use tilo_actions::{Audience, ResourceSemanticIdentity};

    // Two components publish the same domain address with different visibility.
    let panel = |id: &str, audience| {
        let mut card = ResourceSpec::new(format!("{id}/card"), "test.card", "Card")
            .with_action(action("show", "Show", OperationKind::View).for_audience(audience));
        card.semantic_identity = ResourceSemanticIdentity::new("test.card", "shared");
        ResourceSpec::new(id, "test.panel", "Panel").with_child(card)
    };
    let resources = [
        panel("left", Audience::People),
        panel("right", Audience::Agents),
    ];
    let descriptors = tilo_actions::api::survey(&resources);
    let snapshot = ActionDirectorySnapshot::build(&resources, &descriptors, |resource| {
        (resource.kind == "test.panel").then(|| ActionAddress::new("shared", "show"))
    });
    let visible: Vec<_> = snapshot
        .roots
        .iter()
        .map(|row| {
            (
                row.resource.as_str(),
                row.visibility.as_ref().unwrap().contract.audience(),
            )
        })
        .collect();
    assert_eq!(
        visible,
        [("left", Audience::People), ("right", Audience::Agents)]
    );
    assert!(
        snapshot
            .actions
            .contains_key(&ActionAddress::new("right/card", "show"))
    );
    assert!(
        !snapshot
            .actions
            .contains_key(&ActionAddress::new("shared", "show"))
    );
}

tilo_test_env::scenario! {
    /// The action directory an app published, each case on a directory of its own.
    fn a_published_directory_pages_finds_and_resolves_its_resources;

    phase nothing_published_is_unavailable;
    {
        let directory = PublishedDirectory::default();
        let page = directory.page(&query());
        assert!(page.revision.is_empty() && page.rows.is_empty() && !page.exhausted);
        assert_eq!(
            directory.resolve("", "todos", "add"),
            ActionDirectoryResolution::Unavailable
        );
    }

    phase levels_list_resources_then_their_actions_and_children;
    {
        let directory = published(2);
        let top = directory.page(&query());
        assert!(top.exhausted);
        let names: Vec<_> = top.rows.iter().map(|row| row.resource.as_str()).collect();
        assert_eq!(names, ["todos", "done"]);
        assert!(
            top.rows
                .iter()
                .all(|row| row.has_children && row.action.is_none())
        );

        let level = directory.page(&ActionDirectoryQuery {
            parent_resource: "todos".into(),
            ..query()
        });
        let rows: Vec<_> = level
            .rows
            .iter()
            .map(|row| (row.resource.as_str(), row.action.as_deref()))
            .collect();
        assert_eq!(
            rows,
            [
                ("todos", Some("view")),
                ("todos", Some("add")),
                ("todos/0", None),
                ("todos/1", None)
            ]
        );
    }

    phase a_level_continues_from_its_cursor_and_a_moved_directory_refuses_it;
    {
        let mut directory = published(5);
        let first = directory.page(&ActionDirectoryQuery {
            parent_resource: "todos".into(),
            max_results: 3,
            ..query()
        });
        assert_eq!(first.rows.len(), 3);
        assert!(!first.exhausted && !first.next_cursor.is_empty());
        let rest = directory.page(&ActionDirectoryQuery {
            parent_resource: "todos".into(),
            cursor: first.next_cursor.clone(),
            ..query()
        });
        assert!(rest.exhausted);
        assert_eq!(rest.rows.len(), 4, "two actions and five children in all");
        assert_eq!(rest.rows[0].resource, "todos/1");

        // Another request's cursor is not this one's.
        let other = directory.page(&ActionDirectoryQuery {
            parent_resource: "done".into(),
            cursor: first.next_cursor.clone(),
            ..query()
        });
        assert!(other.stale_cursor);

        // The same publication keeps the revision; a different one moves it.
        let revision = first.revision.clone();
        let same = resources(5);
        directory.publish(&same, &tilo_actions::api::survey(&same));
        assert_eq!(directory.revision(), Some(revision.as_str()));
        let fewer = resources(1);
        directory.publish(&fewer, &tilo_actions::api::survey(&fewer));
        assert_ne!(directory.revision(), Some(revision.as_str()));
        let stale = directory.page(&ActionDirectoryQuery {
            parent_resource: "todos".into(),
            cursor: first.next_cursor,
            ..query()
        });
        assert!(stale.stale_cursor && stale.rows.is_empty());
    }

    phase a_name_finds_a_resource_by_kind_or_label;
    {
        let directory = published(3);
        let page = directory.page(&ActionDirectoryQuery {
            resource_name: "TODOS".into(),
            ..query()
        });
        assert!(page.exhausted);
        assert_eq!(page.rows.len(), 1);
        assert_eq!(page.rows[0].resource, "todos");
        let items = directory.page(&ActionDirectoryQuery {
            resource_name: "test.item".into(),
            parent_resource: "done".into(),
            ..query()
        });
        assert_eq!(items.rows.len(), 3);
        assert!(items.rows.iter().all(|row| row.parent_resource == "done"));

        // An id names the resource whole, and an item's id part names the
        // item, as a path or an answer writes it.
        let whole = directory.page(&ActionDirectoryQuery {
            resource_name: "todos/1".into(),
            parent_resource: "todos".into(),
            ..query()
        });
        assert_eq!(whole.rows.len(), 1);
        assert_eq!(whole.rows[0].resource, "todos/1");
        let item = directory.page(&ActionDirectoryQuery {
            resource_name: "2".into(),
            parent_resource: "todos".into(),
            ..query()
        });
        assert_eq!(item.rows.len(), 1);
        assert_eq!(item.rows[0].resource, "todos/2");
    }

    phase a_search_finds_actions_in_tree_order_and_resolves_them;
    {
        let directory = published(1);
        let page = directory.page(&ActionDirectoryQuery {
            needle: "add".into(),
            ..query()
        });
        assert!(page.exhausted);
        let found: Vec<_> = page
            .rows
            .iter()
            .map(|row| (row.resource.as_str(), row.action.as_deref()))
            .collect();
        assert_eq!(found, [("todos", Some("add")), ("done", Some("add"))]);
        assert!(page.rows.iter().all(|row| row.descriptor.is_some()));

        let ActionDirectoryResolution::Found { row, revision } =
            directory.resolve(&page.revision, "todos/0", "view")
        else {
            panic!("the item's view resolves");
        };
        assert_eq!(row.action.as_deref(), Some("view"));
        assert_eq!(revision.as_deref(), Some(page.revision.as_str()));
        assert_eq!(
            directory.resolve("v1:gone", "todos", "add"),
            ActionDirectoryResolution::StaleRevision
        );
        assert_eq!(
            directory.resolve("", "todos", "remove"),
            ActionDirectoryResolution::NotFound
        );
    }

    phase a_row_that_does_not_fit_is_where_the_next_page_starts;
    {
        let directory = published(0);
        let whole = directory.page(&query());
        let first = action_directory_row_wire_bytes(&whole.rows[0]);
        let page = directory.page(&ActionDirectoryQuery {
            max_bytes: u32::try_from(PAGE_WIRE_BYTES + whole.revision.len() + first).unwrap(),
            ..query()
        });
        assert_eq!(page.rows.len(), 1);
        assert!(!page.exhausted && !page.next_cursor.is_empty());
        let rest = directory.page(&ActionDirectoryQuery {
            cursor: page.next_cursor,
            ..query()
        });
        assert_eq!(rest.rows.len(), 1);
        assert_eq!(rest.rows[0].resource, "done");
    }

    phase a_page_fits_its_budget_with_what_each_action_can_run_for_now;
    {
        // An app says why each action it cannot run now is unavailable as it
        // answers: the rows a page carries are those words long, and the host
        // refuses a page over the budget it asked for.
        let directory = published(40);
        let why = "Link a messaging account first; ".repeat(10);
        let max_bytes = 8 * 1024;
        let mut cursor = Vec::new();
        let mut found = 0;
        loop {
            let (reply, mut answered) = tokio::sync::oneshot::channel();
            directory.answer_refreshed(
                crate::ActionDirectoryRequest::Query {
                    query: ActionDirectoryQuery {
                        needle: "show".into(),
                        cursor: std::mem::take(&mut cursor),
                        max_bytes,
                        ..query()
                    },
                    reply,
                },
                |row| {
                    if let Some(descriptor) = row.descriptor.as_mut() {
                        descriptor.contract.availability =
                            tilo_actions::Availability::Unavailable {
                                code: "no_account".into(),
                                reason: why.clone(),
                            };
                    }
                },
            );
            let page = answered.try_recv().expect("a page is answered at once");
            let json = serde_json::to_string(&page).unwrap();
            let page = runtime_collab::read_directory_answer(
                &json,
                u64::from(max_bytes),
                |page: &ActionDirectoryPage| page.rows.iter().collect(),
            )
            .expect("the host reads the page within its budget");
            assert!(!page.rows.is_empty(), "every page carries a row");
            assert!(page.rows.iter().all(|row| {
                row.visibility.as_ref().is_some_and(|visibility| {
                    matches!(
                        &visibility.contract.availability,
                        tilo_actions::Availability::Unavailable { reason, .. } if *reason == why
                    )
                })
            }));
            found += page.rows.len();
            if page.exhausted {
                break;
            }
            cursor = page.next_cursor;
        }
        assert_eq!(found, 2 + 2 * 40, "every list's and item's view, once");
    }
}
