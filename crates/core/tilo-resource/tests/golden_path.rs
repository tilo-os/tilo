use tilo_resource::AppNamed;
use tilo_resource::{ActionCx, Collection, Id, Invoke, Model, Replica, Resource, resource};

#[derive(Model, Default, Debug, Clone, PartialEq)]
pub struct Board {
    pub title: String,
    pub cards: Collection<Card>,
}

#[derive(Model, Default, Debug, Clone, PartialEq)]
pub struct Card {
    pub text: String,
    pub stage: Stage,
    pub created_ms: i64,
}

#[derive(Model, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Todo,
    Doing,
    Done,
}

#[resource(kind = "test.board", catalogue = "tests/locales")]
impl Board {
    /// Rename the board.
    #[action]
    pub fn rename(&mut self, #[param("New title", example = "A shared board")] title: String) {
        self.title = title;
    }

    /// Add a card.
    #[action]
    pub fn add_card(&mut self, cx: &mut ActionCx, text: String) {
        let created_ms = cx.now_ms();
        self.cards.push(
            cx.id(),
            Card {
                text,
                stage: Stage::Todo,
                created_ms,
            },
        );
    }

    /// Advance a card to the next stage.
    #[action]
    pub fn advance(&mut self, card: &Id) -> Result<(), &'static str> {
        let card = self.cards.get_mut(card).ok_or("no such card")?;
        card.stage = match card.stage {
            Stage::Todo => Stage::Doing,
            Stage::Doing | Stage::Done => Stage::Done,
        };
        Ok(())
    }

    /// Move a card to a position.
    #[action]
    pub fn move_card(&mut self, card: &Id, index: usize) {
        self.cards.move_to(card, index);
    }

    /// Delete a card.
    #[action(destructive)]
    pub fn delete_card(&mut self, card: &Id) {
        self.cards.remove(card);
    }

    /// Clear every card.
    #[action(destructive, field = "cards")]
    pub fn clear(&mut self) {
        self.cards = Collection::new();
    }
}

#[derive(Model, Default, Debug, Clone, PartialEq)]
pub struct Channel {
    pub topic: String,
    pub read: i64,
}

#[resource(kind = "test.channel", catalogue = "tests/locales")]
impl Channel {
    /// Set the topic.
    #[action]
    pub fn set_topic(&mut self, topic: String) {
        self.topic = topic;
    }

    /// Mark the channel read.
    #[action(housekeeping)]
    pub fn mark_read(&mut self, count: i64) {
        self.read = count;
    }
}

/// A device whose clock is set back stamps its next write in no earlier second than the one
/// before it, and a record a service writes through a fresh replica each time is no exception:
/// a write is committed in its stamp's second, and a replica reads the document's latest.
#[test]
fn a_clock_set_back_never_stamps_a_write_before_the_one_it_follows() {
    const HOUR_MS: u64 = 3_600_000;
    let mut record = Replica::<Board>::new().save();
    let wall = tilo_clock::unix_now_ms();
    let mut stamped = Vec::new();
    for (write, at) in [wall, wall - HOUR_MS, wall - 2 * HOUR_MS]
        .into_iter()
        .enumerate()
    {
        // The machine's clock as a whole, the origin's and the one changes are committed by.
        let mut board = Replica::<Board>::load(&record)
            .unwrap()
            .in_app("so.tilo.model", "Model");
        tilo_clock::with_wall_ms(at, || board.apply(Board::ADD_CARD.with(format!("{write}"))))
            .unwrap();
        record = board.save();
        let state = board.state().unwrap();
        stamped = state.cards.values().map(|card| card.created_ms).collect();
    }
    let wall = i64::try_from(wall).unwrap();
    let [first, second, third] = stamped[..] else {
        panic!("three cards: {stamped:?}");
    };
    // A millisecond later at most: where the clock reads the very second the record was made.
    assert!(
        (wall..=wall + 1).contains(&first),
        "the first write is stamped by the device's clock, {wall}: {stamped:?}"
    );
    assert!(
        second / 1000 >= first / 1000 && third / 1000 >= second / 1000,
        "each write is stamped no earlier than the second of the one before it: {stamped:?}"
    );
}

/// A replica that took in a write of another, stamped by a clock ahead of its own, stamps its
/// next write in no earlier second than that one.
#[test]
fn a_write_follows_one_merged_in_from_a_clock_ahead() {
    const HOUR_MS: u64 = 3_600_000;
    let mut here = Replica::<Board>::new().in_app("so.tilo.model", "Model");
    let mut there = here.fork();
    let wall = tilo_clock::unix_now_ms();
    tilo_clock::with_wall_ms(wall + HOUR_MS, || {
        there.apply(Board::ADD_CARD.with("Ahead"))
    })
    .unwrap();
    here.sync_with(&mut there).unwrap();
    tilo_clock::with_wall_ms(wall, || here.apply(Board::ADD_CARD.with("Here"))).unwrap();
    let state = here.state().unwrap();
    let stamped: Vec<i64> = state.cards.values().map(|card| card.created_ms).collect();
    let ahead = i64::try_from(wall + HOUR_MS).unwrap();
    assert!(
        stamped.iter().all(|stamp| stamp / 1000 >= ahead / 1000),
        "the write here follows the one merged in, at {ahead}: {stamped:?}"
    );
}

#[test]
fn a_housekeeping_action_says_so_in_its_change() {
    let housekeeping = |replica: &mut Replica<Channel, AppNamed>| {
        replica.versions().last().is_some_and(|version| {
            version
                .context
                .as_ref()
                .is_some_and(tilo_actions::ActionContext::is_housekeeping)
        })
    };
    let mut channel = Replica::<Channel>::new().in_app("so.tilo.model", "Model");
    channel.apply(Channel::MARK_READ.with(3)).unwrap();
    assert!(housekeeping(&mut channel));
    channel.apply(Channel::SET_TOPIC.with("Launch")).unwrap();
    assert!(!housekeeping(&mut channel));
    channel
        .apply(Invoke::group([Channel::MARK_READ.with(4)]))
        .unwrap();
    assert!(
        housekeeping(&mut channel),
        "a group of housekeeping is housekeeping"
    );
    channel
        .apply(Invoke::group([
            Channel::MARK_READ.with(5),
            Channel::SET_TOPIC.with("Ship"),
        ]))
        .unwrap();
    assert!(
        !housekeeping(&mut channel),
        "one content change makes it content"
    );
    assert_eq!(channel.state().unwrap().read, 5);
}

fn card_ids(replica: &Replica<Board, AppNamed>) -> Vec<Id> {
    replica.state().unwrap().cards.ids().cloned().collect()
}

tilo_test_env::scenario! {
    fn declared_actions_are_typed_and_apply_through_the_one_api;

    phase methods_become_declared_typed_actions;
    {
        let decls = Board::declarations();
        let ids: Vec<_> = decls.iter().map(|decl| decl.id).collect();
        assert_eq!(
            ids,
            [
                "rename",
                "add-card",
                "advance",
                "move-card",
                "delete-card",
                "clear"
            ]
        );
        let rename = decls.first().unwrap();
        assert_eq!(rename.label, "Rename the board");
        assert_eq!(rename.params.first().unwrap().name, "title");
        let clear = decls.last().unwrap();
        assert!(clear.destructive);
        assert_eq!(clear.field, Some("cards"));

        let published = tilo_resource::publish::<Board>("board", "Board", &Board::default());
        let published_ids: Vec<_> = published
            .actions
            .iter()
            .map(|spec| spec.id.as_str())
            .collect();
        assert!(published_ids.contains(&"add-card"));
        assert!(published_ids.contains(&tilo_resource::APPLY));
    }

    phase actions_apply_through_the_same_api_as_every_surface;
    {
        let mut board = Replica::<Board>::new().in_app("so.tilo.model", "Model");
        board.apply(Board::RENAME.with("Launch")).unwrap();
        board.set_now_ms(42_000);
        board.apply(Board::ADD_CARD.with("Write docs")).unwrap();
        board.apply(Board::ADD_CARD.with("Ship")).unwrap();
        let state = board.state().unwrap();
        assert_eq!(state.title, "Launch");
        let texts: Vec<_> = state
            .cards
            .values()
            .map(|card| card.text.as_str())
            .collect();
        assert_eq!(texts, ["Write docs", "Ship"]);
        assert!(state.cards.values().all(|card| card.created_ms == 42_000));

        let first = card_ids(&board).remove(0);
        board.apply(Board::ADVANCE.with(first.clone())).unwrap();
        assert_eq!(board.state().unwrap().cards[&first].stage, Stage::Doing);

        let heads = board.heads();
        let refused = board.apply(Board::ADVANCE.with(Id::from_raw("missing")));
        // A name the collection cannot read is the action's to refuse, in its
        // own words: the framework hands it over as written.
        let said = match &refused {
            Err(tilo_actions::ApiError::Failed(reason)) => reason.clone(),
            other => panic!("a missing card is refused in words: {other:?}"),
        };
        assert_eq!(said, "no such card");
        assert_eq!(board.heads(), heads);
    }

    phase a_group_is_one_change_that_replays_exactly;
    {
        let mut first = Replica::<Board>::new().in_app("so.tilo.model", "Model");
        let mut second = first.fork();
        let before = first.versions().len();
        first
            .apply(Invoke::group([
                Board::ADD_CARD.with("milk"),
                Board::ADD_CARD.with("milk"),
                Board::RENAME.with("Shopping"),
            ]))
            .unwrap();
        let state = first.state().unwrap();
        assert_eq!(state.cards.len(), 2, "each member mints its own id");
        assert_eq!(state.title, "Shopping");
        assert_eq!(first.versions().len(), before + 1, "one change");
        for envelope in first.log().to_vec() {
            second.replay(&envelope).unwrap();
        }
        assert_eq!(first.heads(), second.heads());
        assert_eq!(second.state().unwrap(), state);

        let missing = Id::from_raw("missing");
        assert!(
            first
                .apply(Invoke::group([
                    Board::ADD_CARD.with("eggs"),
                    Board::ADVANCE.with(missing),
                ]))
                .is_err()
        );
        assert_eq!(first.state().unwrap(), state);
    }

    phase actions_on_a_collection_item_are_offered_on_the_item;
    {
        let mut board = Replica::<Board>::new().in_app("so.tilo.model", "Model");
        board.apply(Board::ADD_CARD.with("Write docs")).unwrap();
        board.apply(Board::ADD_CARD.with("Ship")).unwrap();
        let state = board.state().unwrap();
        let published = tilo_resource::publish::<Board>("board", "Board", &state);

        // One child resource per card, labelled by the card's text.
        let labels: Vec<_> = published
            .children
            .iter()
            .map(|child| child.label.as_str())
            .collect();
        assert_eq!(labels, ["Write docs", "Ship"]);
        let first = state.cards.ids().next().unwrap();
        let card = published.children.first().unwrap();
        assert_eq!(
            card.id.as_str(),
            tilo_resource::items::item_resource_id::<Board>("cards", first)
        );
        assert_eq!(
            tilo_resource::items::item_of_resource::<Board>(card.id.as_str()),
            Some(("cards", first.clone()))
        );

        // Its actions are the card actions, with the card already bound: only
        // the remaining parameters are asked for; and the card's own fields.
        let actions: Vec<_> = card.actions.iter().map(|spec| spec.id.as_str()).collect();
        assert_eq!(
            actions,
            ["advance", "move-card", "delete-card", "field-edit"]
        );
        let advance = card.actions.first().unwrap();
        assert!(advance.params().is_empty());
        let move_card = card.actions.get(1).unwrap();
        let params: Vec<_> = move_card
            .params()
            .iter()
            .map(|param| param.name.as_ref())
            .collect();
        assert_eq!(params, ["index"]);
        let delete = card.actions.get(2).unwrap();
        assert_eq!(
            delete.contract.risk,
            tilo_actions::RiskLevel::Destructive,
            "a destructive item action still deletes"
        );
        assert_eq!(
            delete.contract.confirmation,
            tilo_actions::ConfirmationPolicy::None,
            "but Undo takes it back, so it asks nothing"
        );

        // The board keeps the id-taking action for a caller that names the
        // card, saying it needs one: a listing holding no card leaves it to
        // the cards, which offer it bound.
        let on_resource = published
            .actions
            .iter()
            .find(|spec| spec.id == "advance")
            .unwrap();
        assert_eq!(on_resource.contract.item.as_deref(), Some("cards"));
        assert!(!on_resource.contract.offered_to_people() && !on_resource.contract.offered_to_agents());
        assert!(
            on_resource.reaches_people(),
            "who it is for is the declaration's"
        );
        assert!(
            card.actions
                .iter()
                .all(|spec| !spec.contract.needs_an_item()),
            "on the card it holds its item"
        );
        assert!(
            published
                .actions
                .iter()
                .find(|spec| spec.id == "rename")
                .unwrap()
                .contract
                .offered_to_people()
        );
    }

    phase an_item_verb_hears_its_bound_item_passed_again_and_refuses_another;
    // An item verb with its item bound takes the item again from a caller
    // that passes it anyway, by its id or a longer form of its address, and
    // refuses another item naming the one it acts on; what it publishes
    // stays the remaining parameters.
    {
        let mut board = Replica::<Board>::new().in_app("so.tilo.model", "Model");
        board.apply(Board::ADD_CARD.with("Write docs")).unwrap();
        board.apply(Board::ADD_CARD.with("Ship")).unwrap();
        let state = board.state().unwrap();
        let published = tilo_resource::publish::<Board>("board", "Board", &state);
        let ids = card_ids(&board);
        let (first, second) = (ids[0].as_str(), ids[1].as_str());
        let card = published.children.first().unwrap();
        let move_card = card
            .actions
            .iter()
            .find(|spec| spec.id == "move-card")
            .unwrap();
        let names: Vec<_> = move_card
            .params()
            .iter()
            .map(|param| param.name.as_ref())
            .collect();
        assert_eq!(names, ["index"], "the published parameters stay unbound");
        let arguments = |card: &str| {
            serde_json::json!({"card": card, "index": 1})
                .as_object()
                .unwrap()
                .clone()
        };
        let alone = move_card
            .build_json(serde_json::json!({"index": 1}).as_object().unwrap())
            .unwrap();
        assert_ne!(
            alone.type_id,
            tilo_actions::resource::INVALID_ARGUMENTS_TYPE
        );
        for same in [
            first.to_owned(),
            format!("cards/{first}"),
            card.id.as_str().to_owned(),
        ] {
            assert_eq!(
                move_card.build_json(&arguments(&same)).unwrap().type_id,
                alone.type_id,
                "{same}"
            );
            move_card.validate_json(&arguments(&same)).unwrap();
        }
        let refused = move_card
            .build_json(&arguments(second))
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains(&format!("`card` is `{first}` here"))
                && refused.contains("acts on that item only"),
            "{refused}"
        );
        let pairs = |card: &str| {
            [
                (
                    "card".to_owned(),
                    tilo_actions::ArgValue::Text(card.to_owned()),
                ),
                ("index".to_owned(), tilo_actions::ArgValue::Integer(1)),
            ]
        };
        assert_eq!(
            move_card.build_args(pairs(first)).unwrap().type_id,
            alone.type_id
        );
        assert!(move_card.build_args(pairs(second)).is_err());
    }

    phase apply_and_group_name_the_declared_actions_instead_of_repeating_them;
    {
        use serde_json::json;

        let published = tilo_resource::publish::<Board>("board", "Board", &Board::default());
        let schema = |id: &str| {
            published
                .actions
                .iter()
                .find(|spec| spec.id == id)
                .unwrap()
                .params()
                .first()
                .unwrap()
                .schema
                .clone()
                .unwrap()
        };
        let declared = json!([
            "rename",
            "add-card",
            "advance",
            "move-card",
            "delete-card",
            "clear"
        ]);
        let apply = schema(tilo_resource::APPLY);
        let operations = apply["properties"]["op"]["oneOf"].as_array().unwrap();
        assert_eq!(operations.len(), 2, "{apply}");
        assert!(
            operations
                .iter()
                .any(|operation| operation["properties"]["action"]["enum"] == declared),
            "{apply}"
        );
        assert!(
            operations.iter().any(
                |operation| operation["properties"]["action"]["const"] == tilo_resource::FIELD_EDIT
            ),
            "{apply}"
        );
        let group = schema(tilo_resource::GROUP);
        assert_eq!(
            group["items"]["oneOf"][0]["properties"]["action"]["enum"],
            declared
        );
        assert_eq!(
            group["items"]["oneOf"][1]["properties"]["action"]["const"],
            tilo_resource::FIELD_EDIT,
            "a gesture's field edits are members too"
        );
        // An `apply` member is read as `apply` reads its value: it refers to
        // `apply`'s schema, published once, rather than copying it.
        assert_eq!(
            group["items"]["oneOf"][2]["properties"]["args"]["properties"][tilo_resource::APPLY_PARAM],
            json!({"type": "object", "description": tilo_resource::resource::APPLY_MEMBER})
        );

        let invoke = |value: serde_json::Value| {
            let mut args = serde_json::Map::new();
            args.insert(tilo_resource::APPLY_PARAM.into(), value);
            tilo_resource::build_action::<Board>(tilo_resource::APPLY, &args, 0)
        };
        assert!(invoke(json!({"op": {"action": "rename", "args": {"title": "Q3"}}})).is_ok());
        let refused = invoke(json!({"op": {"action": "rename", "args": {"title": 3}}})).unwrap_err();
        assert!(refused.starts_with("rename: "), "{refused}");
        let refused = invoke(json!({"op": {"action": "rename", "args": {"name": "Q3"}}})).unwrap_err();
        assert!(refused.contains("name"), "{refused}");

        let mut args = serde_json::Map::new();
        args.insert(
            tilo_resource::GROUP_PARAM.into(),
            json!([
                {"action": "rename", "args": {"title": "Q3"}},
                {"action": "move-card", "args": {"card": "c1"}},
            ]),
        );
        let refused = tilo_resource::group::build_group::<Board>(&args, 0).unwrap_err();
        assert!(refused.starts_with("member 1 (move-card): "), "{refused}");
    }

    phase an_action_without_arguments_is_built_when_it_is_taken;
    {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let takings = Arc::new(AtomicUsize::new(0));
        let clear = Board::declarations()
            .into_iter()
            .find(|decl| decl.id == "clear")
            .unwrap();
        let counted = Arc::clone(&takings);
        let decl = tilo_resource::ActionDecl::<Board>::new("clear", "Clear", Vec::new(), {
            move |args, now| {
                counted.fetch_add(1, Ordering::SeqCst);
                clear.build_action(args, now)
            }
        });
        let resource = tilo_actions::ResourceSpec::new("board", "test.board", "Board")
            .with_action(tilo_resource::declaration_spec(&decl));
        assert_eq!(
            takings.load(Ordering::SeqCst),
            0,
            "publishing builds nothing"
        );
        assert!(matches!(
            resource.actions[0].input(),
            tilo_actions::ActionInput::Deferred { .. }
        ));
        let address = tilo_actions::ActionAddress::new("board", "clear");
        for taken in 1..=2 {
            let encoded =
                tilo_actions::api::encode(std::slice::from_ref(&resource), &address, None).unwrap();
            assert_eq!(encoded.type_id, Board::ACTION_TYPE);
            assert_eq!(
                takings.load(Ordering::SeqCst),
                taken,
                "each taking builds anew"
            );
        }

        let refusing =
            tilo_resource::ActionDecl::<Board>::new("refuse", "Refuse", Vec::new(), |_, _| {
                Err("nothing to clear".into())
            });
        let resource = tilo_actions::ResourceSpec::new("board", "test.board", "Board")
            .with_action(tilo_resource::declaration_spec(&refusing));
        let refused = tilo_actions::api::encode(
            std::slice::from_ref(&resource),
            &tilo_actions::ActionAddress::new("board", "refuse"),
            None,
        );
        assert!(
            matches!(&refused, Err(tilo_actions::ApiError::InvalidArguments(reason)) if reason == "nothing to clear"),
            "{refused:?}"
        );
    }

    phase action_parameter_examples_are_guidance_not_a_value_restriction;
    {
        let rename = Board::declarations()
            .into_iter()
            .find(|decl| decl.id == "rename")
            .unwrap();
        assert_eq!(
            rename.params[0].schema.as_ref().unwrap()["examples"][0],
            "A shared board"
        );
        let supplied = serde_json::json!({"title": "Another valid title"});
        let bound =
            tilo_actions::ActionArgs::bind_json(&rename.params, supplied.as_object().unwrap()).unwrap();
        let action = rename.build_action(&bound, 0).unwrap();
        let mut replica = Replica::<Board>::new().in_app("so.tilo.model", "Model");
        replica.apply_action(&action).unwrap();
        assert_eq!(replica.state().unwrap().title, "Another valid title");
    }

    phase the_head_is_the_published_record_without_building_a_child;
    {
        for count in [0_usize, 1, 3] {
            let board = Board {
                title: "Plan".to_owned(),
                cards: (0..count)
                    .map(|index| {
                        let card = Card {
                            text: format!("Card {index}"),
                            stage: Stage::Todo,
                            created_ms: 0,
                        };
                        (Id::from_raw(format!("card-{index}")), card)
                    })
                    .collect(),
            };
            let mut published = tilo_resource::publish::<Board>("board", "Board", &board);
            assert_eq!(published.children.len(), count);
            published.children.clear();
            let head = tilo_resource::publish_head::<Board>("board", "Board", &board);
            assert!(head.children.is_empty());
            assert_eq!(
                tilo_actions::api::survey(&[head]),
                tilo_actions::api::survey(&[published]),
                "{count} cards: the head carries the published record's own actions"
            );
            // Counted, not built: the card actions are for scripts once a card
            // offers them.
            let offered = Board::children_offer_bound(&board);
            if count == 0 {
                assert!(offered.is_empty(), "{offered:?}");
            } else {
                assert_eq!(offered, ["advance", "move-card", "delete-card"]);
            }
        }
    }
}

tilo_test_env::scenario! {
    fn documents_replay_converge_version_index_and_migrate;

    phase replaying_the_log_reproduces_the_document_exactly;
    {
        let mut origin = Replica::<Board>::new().in_app("so.tilo.model", "Model");
        let mut peer = origin.fork();
        origin.apply(Board::ADD_CARD.with("a")).unwrap();
        origin.apply(Board::ADD_CARD.with("b")).unwrap();
        let second = card_ids(&origin).remove(1);
        origin.apply(Board::MOVE_CARD.with((second, 0))).unwrap();
        for envelope in origin.log().to_vec() {
            peer.replay(&envelope).unwrap();
        }
        assert_eq!(peer.heads(), origin.heads());
        assert_eq!(peer.state().unwrap(), origin.state().unwrap());
    }

    phase members_edit_concurrently_and_converge;
    {
        let mut alice = Replica::<Board>::new().in_app("so.tilo.model", "Model").as_author("alice");
        alice.apply(Board::ADD_CARD.with("shared")).unwrap();
        let mut bob = alice.fork().as_author("bob");
        let shared = card_ids(&alice).remove(0);

        alice.apply(Board::RENAME.with("Alice's board")).unwrap();
        alice.apply(Board::ADVANCE.with(shared.clone())).unwrap();
        bob.apply(Board::ADD_CARD.with("from bob")).unwrap();
        bob.apply(Board::MOVE_CARD.with((shared.clone(), 1)))
            .unwrap();

        alice.sync_with(&mut bob).unwrap();
        let a = alice.state().unwrap();
        assert_eq!(a, bob.state().unwrap());
        assert_eq!(a.title, "Alice's board");
        assert_eq!(a.cards.len(), 2);
        assert_eq!(a.cards[&shared].stage, Stage::Doing);
        assert_eq!(a.cards.position(&shared), Some(1));
    }

    phase history_is_attributed_and_any_version_reads_back;
    {
        let mut board = Replica::<Board>::new().in_app("so.tilo.model", "Model").as_author("alice");
        board.apply(Board::RENAME.with("v1")).unwrap();
        let v1 = board.heads();
        board.apply(Board::RENAME.with("v2")).unwrap();
        let versions = board.versions();
        let last = versions.last().unwrap();
        assert_eq!(last.actor, hex::encode(b"alice"));
        let entry = last.context.as_ref().expect("an entry");
        let Some(tilo_actions::Did::Verb(verb)) = &entry.what else {
            panic!("the rename is recorded as its verb: {entry:?}");
        };
        assert_eq!(verb.action.action, "rename");
        assert_eq!(verb.args["title"].as_str(), Some("v2"));
        assert_eq!(
            entry.resource.as_ref().map(|r| r.label.as_str()),
            Some("Board")
        );
        assert_eq!(board.state_at(&v1).unwrap().title, "v1");
        assert_eq!(board.state().unwrap().title, "v2");
    }

    phase search_indexes_text_fields_by_default;
    {
        let mut board = Replica::<Board>::new().in_app("so.tilo.model", "Model");
        board.apply(Board::RENAME.with("Roadmap")).unwrap();
        board
            .apply(Board::ADD_CARD.with("Quarterly review"))
            .unwrap();
        let entries = Board::search(&board.state().unwrap());
        assert_eq!(entries.len(), 1);
        // Found by its text, which is no preview of it.
        assert!(
            entries[0]
                .fields
                .iter()
                .any(|(text, _)| text.contains("Quarterly review"))
        );
        assert!(entries[0].text.is_empty() && entries[0].preview.is_none());
    }

    phase a_record_reads_documents_written_by_an_older_schema;
    {
        use automerge::transaction::Transactable;
        let mut doc = tilo_resource::Doc::new();
        doc.put(automerge::ROOT, "title", "legacy scalar title")
            .unwrap();
        let board = <Board as Resource>::read(&doc).unwrap();
        assert_eq!(board.title, "legacy scalar title");
        assert!(board.cards.is_empty());
    }
}

#[test]
fn schema_reuse_keeps_resource_types_and_live_children_distinct() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static SCHEMA_BUILDS: AtomicUsize = AtomicUsize::new(0);
    struct SchemaProbe;
    impl Resource for SchemaProbe {
        const KIND: &'static str = "test.schema-probe";
        const LABEL: &'static str = "Schema probe";
        const ACTION_TYPE: &'static str = Board::ACTION_TYPE;
        type State = Board;
        type Action = <Board as Resource>::Action;
        fn read(doc: &tilo_resource::Doc) -> Result<Board, tilo_resource::ModelError> {
            Board::read(doc)
        }
        fn action_schema() -> Option<serde_json::Value> {
            SCHEMA_BUILDS.fetch_add(1, Ordering::SeqCst);
            let mut schema = Board::action_schema()?;
            schema["description"] = serde_json::json!("The schema probe's board action");
            Some(schema)
        }
        fn children(state: &Board) -> Vec<tilo_actions::ResourceSpec> {
            Board::children(state)
        }
    }
    let mut replica = Replica::<Board>::new().in_app("so.tilo.model", "Model");
    let empty = tilo_resource::publish::<SchemaProbe>("probe", "Empty", &replica.state().unwrap());
    assert!(empty.children.is_empty());
    replica.apply(Board::ADD_CARD.with("Fresh card")).unwrap();
    let populated =
        tilo_resource::publish::<SchemaProbe>("probe", "Populated", &replica.state().unwrap());
    assert_eq!(populated.label, "Populated");
    assert_eq!(
        populated.children.len(),
        1,
        "live rows are never cached with type schemas"
    );
    let schema = |resource: &tilo_actions::ResourceSpec| {
        resource
            .actions
            .iter()
            .find(|action| action.id == tilo_resource::APPLY)
            .unwrap()
            .params()
            .first()
            .unwrap()
            .schema
            .clone()
            .unwrap()
    };
    assert_eq!(schema(&empty), schema(&populated));
    assert!(
        std::sync::Arc::ptr_eq(&schema(&empty), &schema(&populated)),
        "type schemas share immutable storage while live children refresh"
    );
    let board = tilo_resource::publish::<Board>("board", "Board", &replica.state().unwrap());
    assert_ne!(
        schema(&board),
        schema(&populated),
        "resources sharing one action type keep their own declaration folding"
    );
    assert_eq!(
        SCHEMA_BUILDS.load(Ordering::SeqCst),
        1,
        "repeated publications and group reuse the compiled action schema"
    );
}
