//! `search { key uid }` names the Text field a type's records are addressed by; `Card.key(uid)`
//! reads the record holding it, or none, from the store's index (search.md, "A key a record is
//! addressed by").

use tilolang_runtime::{Actor, InvokeOutcome, ResourceRef, Value};
use tilolang_tilo::host::Host;

use crate::fixtures::{Replica, Workspace};

const APP: &str = "test.key";

const SOURCE: &str = r#"
app test.key "Key"
type Card (title: name) {
    name: Text
    uid: Text
    search { key uid }
}
type Book {
    cards: Collection<Card>
}
root Book
default view book for Book
view book(b: Book) {
    ui.Text("Cards")
}
action seed(b: Book, uids: Text) {
    for uid in uids.split(",") {
        b.cards.insert(Card(name: uid, uid: uid))
    }
}
action add(b: Book, uid: Text, name: Text) {
    b.cards.insert(Card(name: name, uid: uid))
}
fn found_name(uid: Text) -> Text {
    let found = Card.key(uid)
    if let card = found { card.name } else { "" }
}
action found(b: Book, uids: Text) -> Text {
    uids.split(",").map(uid -> found_name(uid)).join(",")
}
action rerename(b: Book, old: Text, new: Text) -> Text {
    let found = Card.key(old)
    if let card = found { card.uid = new }
    let gone = match Card.key(old) {
        .some(_) => "found",
        .none => "gone",
    }
    let held = match Card.key(new) {
        .some(found) => found.name,
        .none => "gone",
    }
    "{gone}|{held}"
}

/// Writes a card of `uid`: what an action its caller goes on to look a key up for wrote.
action written_by(b: Book, uid: Text) {
    b.cards.insert(Card(name: uid, uid: uid))
}

/// Calls `written_by` and finds the card it wrote in the same action: a key one action of a change
/// wrote is found by the next, before the store's index has it.
action called_through(b: Book, uid: Text) -> Text {
    written_by(b, uid)
    match Card.key(uid) {
        .some(found) => found.name,
        .none => "gone",
    }
}

/// Removes the card `uid` names and looks the key up again in the same action: none.
action dropped(b: Book, uid: Text) -> Text {
    if let card = Card.key(uid) { b.cards.remove(card) }
    match Card.key(uid) {
        .some(_) => "found",
        .none => "gone",
    }
}
action drop_card(b: Book, uid: Text) {
    let found = Card.key(uid)
    if let card = found { b.cards.remove(card) }
}

/// Writes a card per id and finds each by its key in the same action, answering how many it
/// found: every key the change writes is found by the change.
action written(b: Book, uids: Text) -> Int {
    let found: Int = 0
    for uid in uids.split(",") {
        b.cards.insert(Card(name: uid, uid: uid))
        if let card = Card.key(uid) { found = found + 1 }
    }
    found
}

"#;

fn me() -> Actor {
    Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada"))
}

fn run(host: &Host, name: &str, args: Vec<Value>) -> Value {
    let id = host
        .package(APP)
        .expect("the package is loaded")
        .meta
        .actions
        .iter()
        .find(|a| a.name == name)
        .unwrap_or_else(|| panic!("the action {name}"))
        .id
        .clone();
    match host
        .runtime()
        .invoke_action(&me(), (id.as_str(), args))
        .unwrap_or_else(|e| panic!("{name}: {e}"))
    {
        InvokeOutcome::Done(value) => value,
        other => panic!("{name}: {other:?}"),
    }
}

fn new_book(host: &Host) -> ResourceRef {
    host.runtime().create_root("Book").expect("the book")
}

fn filed(host: &Host, book: &ResourceRef, uids: &str) -> String {
    match run(
        host,
        "found",
        vec![Value::resource(book), Value::text(uids)],
    ) {
        Value::Text(names) => names,
        other => panic!("found answered {other:?}"),
    }
}

fn add(replica: &Replica, book: &ResourceRef, uid: &str, name: &str) {
    replica.call(
        APP,
        "add",
        vec![Value::resource(book), Value::text(uid), Value::text(name)],
    );
}

tilo_test_env::scenario! {
    /// The key a type addresses its records by.
    fn a_type_addresses_its_records_by_a_key;

    phase a_lookup_finds_the_record_misses_and_follows_the_key_and_a_removal;
    {
        let host = Host::new(me(), || None).expect("a host");
        host.load_builtin(SOURCE, "").expect("the package loads");
        let book = new_book(&host);
        run(&host, "seed", vec![Value::resource(&book), Value::text("u1")]);
        assert_eq!(filed(&host, &book, "u1"), "u1", "the card is found");
        assert_eq!(filed(&host, &book, "nope"), "", "a miss answers none");
        run(
            &host,
            "rerename",
            vec![Value::resource(&book), Value::text("u1"), Value::text("u2")],
        );
        assert_eq!(filed(&host, &book, "u1"), "", "the old key no longer finds it");
        assert_eq!(filed(&host, &book, "u2"), "u1", "the new key finds it");
        run(&host, "drop_card", vec![Value::resource(&book), Value::text("u2")]);
        assert_eq!(filed(&host, &book, "u2"), "", "a removed card is not found");
    }

    phase a_key_an_action_wrote_is_found_by_the_action_that_called_it;
    {
        let host = Host::new(me(), || None).expect("a host");
        host.load_builtin(SOURCE, "").expect("the package loads");
        let book = new_book(&host);
        let found = run(
            &host,
            "called_through",
            vec![Value::resource(&book), Value::text("c")],
        );
        assert_eq!(
            found,
            Value::text("c"),
            "the card the action it called wrote is found by the key, before the index has it"
        );
    }

    phase every_key_a_change_writes_is_found_by_the_change;
    {
        let host = Host::new(me(), || None).expect("a host");
        host.load_builtin(SOURCE, "").expect("the package loads");
        // One action writes each book's cards and finds every one of them by its key: the count
        // found is the count written, and a card costs the change's map about the same at twenty
        // thousand as at five.
        let book = new_book(&host);
        let mut per_card: Vec<(i32, f64)> = Vec::new();
        for count in [5_000_i32, 10_000, 20_000] {
            let uids: Vec<String> = (0..count).map(|i| format!("w{count}-{i}")).collect();
            let started = std::time::Instant::now();
            let found = run(
                &host,
                "written",
                vec![Value::resource(&book), Value::text(uids.join(","))],
            );
            let took = started.elapsed();
            assert_eq!(
                found,
                Value::Int(i64::from(count)),
                "every key of the {count} the change wrote is found by the change"
            );
            per_card.push((count, took.as_secs_f64() / f64::from(count)));
        }
        let first = per_card.first().map_or(0.0, |(_, each)| *each);
        let last = per_card.last().map_or(0.0, |(_, each)| *each);
        println!("a written card, found by its key, at 5k, 10k and 20k: {per_card:?}");
        assert!(
            last <= first * 3.0,
            "the change's key is a map's, not a walk of what it wrote: {per_card:?}"
        );
        // A key the change released is gone and the key it holds finds the card, in one action;
        // a record it removed is gone.
        let card = |uid: &str, name: &str| {
            run(
                &host,
                "add",
                vec![
                    Value::resource(&book),
                    Value::text(uid),
                    Value::text(name),
                ],
            )
        };
        card("x", "Renamed");
        assert_eq!(
            run(
                &host,
                "rerename",
                vec![Value::resource(&book), Value::text("x"), Value::text("y")],
            ),
            Value::text("gone|Renamed"),
            "the key the card held answers none and the key it holds finds it, in one action"
        );
        assert_eq!(
            run(&host, "dropped", vec![Value::resource(&book), Value::text("y")]),
            Value::text("gone"),
            "the key of a card the action removed answers none"
        );
    }

    phase two_members_inserting_one_key_resolve_to_the_same_record;
    {
        let (ada, _) = Replica::new("ada", Workspace::new(), &[(SOURCE, "")]);
        let book = ada.root(APP);
        add(&ada, &book, "same", "Ada");
        ada.commit();
        let bo = ada.fork("bo", &[(SOURCE, "")]);
        // Each writes a card of their own under the same key, offline from the other.
        add(&ada, &book, "same", "Ada2");
        let bo_book = bo.root(APP);
        add(&bo, &bo_book, "same", "Bo");
        ada.commit();
        bo.commit();
        ada.sync_with(&bo);
        let here = ada.call(APP, "found", vec![Value::resource(&book), Value::text("same")]);
        let there = bo.call(
            APP,
            "found",
            vec![Value::resource(&bo_book), Value::text("same")],
        );
        assert_eq!(here, there, "both replicas answer the same record for one key");
        assert_ne!(here, Value::text(""), "the key still finds a record");
    }

    phase a_lookup_over_ten_thousand_records_stays_constant;
    {
        let host = Host::new(me(), || None).expect("a host");
        host.load_builtin(SOURCE, "").expect("the package loads");
        let book = new_book(&host);
        let uids: Vec<String> = (0..10_000).map(|i| format!("u{i:05}")).collect();
        run(
            &host,
            "seed",
            vec![Value::resource(&book), Value::text(uids.join(","))],
        );

        // Two thousand lookups over a hundred records, then over ten thousand: an index answers
        // both in the same time, where a scan of ten thousand cannot.
        let small = Host::new(me(), || None).expect("a host");
        small.load_builtin(SOURCE, "").expect("the package loads");
        let small_book = new_book(&small);
        let small_csv: Vec<String> = (0..100).map(|i| format!("u{i:05}")).collect();
        run(
            &small,
            "seed",
            vec![Value::resource(&small_book), Value::text(small_csv.join(","))],
        );
        let keys = |stride: usize, of: usize| -> String {
            (0..2000)
                .map(|i| format!("u{:05}", (i * stride) % of))
                .collect::<Vec<_>>()
                .join(",")
        };
        let (small_keys, big_keys) = (keys(1, 100), keys(5, 10_000));
        // Warm both hosts, then time two thousand lookups in one action each.
        run(&small, "found", vec![Value::resource(&small_book), Value::text(&small_keys)]);
        run(&host, "found", vec![Value::resource(&book), Value::text(&big_keys)]);
        let small_started = std::time::Instant::now();
        run(&small, "found", vec![Value::resource(&small_book), Value::text(&small_keys)]);
        let hundred = small_started.elapsed();
        let big_started = std::time::Instant::now();
        run(&host, "found", vec![Value::resource(&book), Value::text(&big_keys)]);
        let ten_thousand = big_started.elapsed();
        println!("2000 lookups over 100 records: {hundred:?}");
        println!("2000 lookups over 10,000 records: {ten_thousand:?}");
        assert!(
            ten_thousand <= hundred * 2,
            "the key is indexed: 10,000 records took {ten_thousand:?} against {hundred:?} over 100"
        );
    }
}
