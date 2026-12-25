//! The index as the store drives it: commits put, move and remove resources, and queries page,
//! filter, sort and count what the commits left.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a failed unwrap or index in a test is its assertion"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

use collab_types::store::{Cell, Filter, Order, PARENT, Query, Value};
use tilo_resource_store::{Change, Commit, CommitHook as _, FieldKind, Index, Schema};

const ISSUE: &str = "Issue";
/// The workspace every store a test makes keeps the resources of.
const WORKSPACE: &str = "5d2e7c1a-9b3f-4e8d-a6c4-1f0b2e3d4c5a";

fn issue(id: &str, parent: &str, order: &str, title: &str, state: &str, points: i64) -> Change {
    let mut fields = BTreeMap::new();
    fields.insert("title".to_owned(), Cell::One(title.into()));
    fields.insert("state".to_owned(), Cell::One(state.into()));
    fields.insert("points".to_owned(), Cell::One(points.into()));
    fields.insert(
        "labels".to_owned(),
        Cell::Set(BTreeSet::from([Value::from(state), Value::from("all")])),
    );
    Change::Put {
        kind: ISSUE.to_owned(),
        id: id.to_owned(),
        parent: Some(parent.to_owned()),
        order: Some(order.to_owned()),
        fields,
    }
}

fn commit(index: &mut Index, doc: &str, changes: &[Change]) {
    index.committed(&Commit {
        doc,
        readers: "everyone",
        heads: &[],
        changes,
    });
}

/// Ten issues of one board in one document: `i0`..`i9`, open when even, worth their number.
fn board() -> Index {
    let mut index = Index::new();
    let changes: Vec<Change> = (0..10)
        .map(|n| {
            let state = if n % 2 == 0 { "open" } else { "done" };
            issue(
                &format!("i{n}"),
                "board",
                &format!("a{n}"),
                &format!("Issue {n}"),
                state,
                n,
            )
        })
        .collect();
    commit(&mut index, "doc-1", &changes);
    index
}

/// Whoever reads: every reader set admitted.
fn anyone(_: &str) -> bool {
    true
}

fn query(index: &Index, query: &Query) -> collab_types::store::Page {
    index.query(query, &anyone)
}

fn count(index: &Index, kind: &str, filters: &[Filter]) -> usize {
    index.count(kind, filters, &anyone)
}

fn ids(index: &Index, query: &Query) -> Vec<String> {
    self::query(index, query).ids().map(str::to_owned).collect()
}

/// Every resource `query` lists, page after page by cursor.
fn listed(index: &Index, query: &Query, may_read: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut all = Vec::new();
    let mut after = None;
    loop {
        let page = index.query(&query.clone().after(after), may_read);
        all.extend(page.ids().map(str::to_owned));
        match page.next {
            Some(next) => after = Some(next),
            None => return all,
        }
    }
}

#[test]
fn any_of_several_values_lists_and_counts_each_holder_of_one() {
    // What a resource is mentioned by, under each of its names: a set member or a scalar.
    let index = board();
    let filters = vec![Filter::Any(vec![
        Filter::Has("labels".into(), "open".into()),
        Filter::Is("title".into(), "Issue 3".into()),
        Filter::Has("labels".into(), "nothing holds this".into()),
    ])];
    let mut wanted: Vec<String> = (0..10)
        .filter(|n| n % 2 == 0 || *n == 3)
        .map(|n| format!("i{n}"))
        .collect();
    wanted.sort();
    let mut query = Query::of(ISSUE, 2);
    query.filters.clone_from(&filters);
    let mut shown = listed(&index, &query, &anyone);
    shown.sort();
    assert_eq!(shown, wanted);
    assert_eq!(count(&index, ISSUE, &filters), wanted.len());
    // One alternative the index keeps no values of leaves the rest to the filter itself.
    let mut walked = filters;
    if let Some(Filter::Any(any)) = walked.first_mut() {
        any.push(Filter::Not(Box::new(Filter::Present("points".into()))));
    }
    query.filters = walked;
    let mut shown = listed(&index, &query, &anyone);
    shown.sort();
    assert_eq!(shown, wanted);
}

#[test]
fn the_values_a_field_holds_are_each_named_once_of_the_resources_asked_for() {
    let mut index = board();
    let values = |index: &Index, filters: &[Filter]| -> Vec<Value> {
        index.values(ISSUE, filters, "labels", &anyone)
    };
    let parent = Filter::Is(PARENT.into(), "board".into());
    // Every issue is the board's: the counts the index keeps answer, each label once.
    assert_eq!(
        values(&index, std::slice::from_ref(&parent)),
        ["all", "done", "open"].map(Value::from)
    );
    assert_eq!(
        values(
            &index,
            &[parent.clone(), Filter::Is("state".into(), "open".into())]
        ),
        ["all", "open"].map(Value::from)
    );
    // Another board's issue is no label of this one's, and a label nothing holds any more is
    // gone.
    commit(
        &mut index,
        "doc-2",
        &[issue("j0", "other", "a0", "Elsewhere", "blocked", 1)],
    );
    for n in (1..10).step_by(2) {
        commit(
            &mut index,
            "doc-1",
            &[issue(
                &format!("i{n}"),
                "board",
                &format!("a{n}"),
                "Reopened",
                "open",
                n,
            )],
        );
    }
    assert_eq!(
        values(&index, std::slice::from_ref(&parent)),
        ["all", "open"].map(Value::from)
    );
    assert_eq!(
        values(&index, &[]),
        ["all", "blocked", "open"].map(Value::from)
    );
    assert_eq!(
        values(&index, &[Filter::Is(PARENT.into(), "none".into())]),
        Vec::<Value>::new()
    );
}

#[test]
fn several_values_asked_together_find_their_holders_in_either_order() {
    // The parent every issue holds and a title one holds: the answer is the same whichever is
    // asked first, and a value no resource holds answers nothing.
    let index = board();
    let parent = Filter::Is(PARENT.into(), "board".into());
    let title = Filter::Is("title".into(), "Issue 3".into());
    for filters in [
        vec![parent.clone(), title.clone()],
        vec![title, parent.clone()],
    ] {
        assert_eq!(count(&index, ISSUE, &filters), 1);
        let mut query = Query::of(ISSUE, 5);
        query.filters = filters;
        assert_eq!(listed(&index, &query, &anyone), ["i3"]);
    }
    let none = Filter::Is("title".into(), "nothing holds this".into());
    assert_eq!(count(&index, ISSUE, &[parent, none]), 0);
}

#[test]
fn one_value_is_listed_and_paged_in_either_order() {
    // A filter on one value an indexed field holds lists its holders alone, in the kind's order
    // and the reverse, page after page; a value nothing holds lists nothing.
    let index = board();
    let mut ascending = Query::of(ISSUE, 2);
    ascending.filters = vec![Filter::Is("state".into(), "open".into())];
    assert_eq!(
        listed(&index, &ascending, &anyone),
        ["i0", "i2", "i4", "i6", "i8"]
    );
    let mut descending = ascending.clone();
    descending.order = Order::default().descending();
    assert_eq!(
        listed(&index, &descending, &anyone),
        ["i8", "i6", "i4", "i2", "i0"]
    );
    let mut none = ascending;
    none.filters = vec![Filter::Is("state".into(), "nothing holds this".into())];
    assert_eq!(listed(&index, &none, &anyone), Vec::<String>::new());
}

#[test]
fn a_listing_kept_across_writes_answers_as_one_read_after_them() {
    use collab_types::store::Absent;
    use tilo_resource_store::Change;
    // The index keeps a listing of several filters over hundreds of resources once it is asked
    // for, and each write moves the
    // resources it changed in or out of it. One index is asked before the writes and keeps the
    // listing through them; the other is asked only after, and reads the listing whole.
    let queries = [
        Query::of(ISSUE, 5)
            .filter(Filter::Is(PARENT.into(), "board".into()))
            .filter(Filter::Not(Box::new(Filter::Is(
                "state".into(),
                "done".into(),
            )))),
        Query::of(ISSUE, 5)
            .filter(Filter::Is(PARENT.into(), "board".into()))
            .filter(Filter::Not(Box::new(Filter::Is(
                "state".into(),
                "done".into(),
            ))))
            .order(Order::by("points").absent(Absent::Last).then("title", true)),
    ];
    let seed = |index: &mut Index| {
        let changes: Vec<Change> = (0..1200)
            .map(|n| {
                issue(
                    &format!("i{n:04}"),
                    if n % 4 == 0 { "other" } else { "board" },
                    &format!("{n:04}"),
                    &format!("Issue {n}"),
                    ["open", "doing", "done"][n % 3],
                    i64::try_from(n % 7).unwrap(),
                )
            })
            .collect();
        commit(index, "doc-1", &changes);
    };
    let writes = |index: &mut Index| {
        for n in (0..1200).step_by(5) {
            // Done, then open again with other points, moves it out of the listing and back.
            let state = if n % 10 == 0 { "done" } else { "open" };
            let change = issue(
                &format!("i{n:04}"),
                "board",
                &format!("{n:04}"),
                &format!("Issue {n}"),
                state,
                i64::from(n % 13),
            );
            commit(index, "doc-1", &[change]);
        }
        commit(
            index,
            "doc-1",
            &[Change::Remove {
                kind: ISSUE.to_owned(),
                id: "i0007".to_owned(),
            }],
        );
    };
    let (mut kept, mut fresh) = (Index::new(), Index::new());
    seed(&mut kept);
    seed(&mut fresh);
    for query in &queries {
        assert!(
            kept.len(query, &anyone) > 0,
            "the listing is kept from here on"
        );
    }
    writes(&mut kept);
    writes(&mut fresh);
    for query in &queries {
        let all = listed(&fresh, query, &anyone);
        assert!(
            !all.contains(&"i0007".to_owned()),
            "a removed issue leaves it"
        );
        assert!(
            !all.contains(&"i0010".to_owned()),
            "an issue done leaves it"
        );
        assert!(
            all.contains(&"i0005".to_owned()),
            "an issue moved to it joins it"
        );
        assert_eq!(listed(&kept, query, &anyone), all, "{query:?}");
        assert_eq!(kept.len(query, &anyone), all.len(), "{query:?}");
        for (position, id) in all.iter().enumerate() {
            assert_eq!(
                kept.position(query, id, &anyone),
                Some(position),
                "{query:?} {id}"
            );
        }
        for start in [0, 3, all.len().saturating_sub(2)] {
            assert_eq!(
                kept.at(query, start, &anyone).ids().collect::<Vec<_>>(),
                all.iter()
                    .skip(start)
                    .take(5)
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
                "{query:?} at {start}"
            );
        }
    }
}

/// A copy of the index, as a commit publishes it to readers, reads as the index stood when it was
/// copied, whatever is committed after: the rows, the counts, the kept listings and the positions
/// in them. The index committed to reads every commit, as one never copied does.
#[test]
fn a_copy_of_the_index_reads_as_it_stood_while_later_commits_land() {
    let listing = Query::of(ISSUE, 5)
        .filter(Filter::Is(PARENT.into(), "board".into()))
        .filter(Filter::Not(Box::new(Filter::Is(
            "state".into(),
            "done".into(),
        ))))
        .order(Order::by("points").then("title", true));
    let seed: Vec<Change> = (0..1200)
        .map(|n| {
            issue(
                &format!("i{n:04}"),
                "board",
                &format!("{n:04}"),
                &format!("Issue {n}"),
                ["open", "doing", "done"][n % 3],
                i64::try_from(n % 7).unwrap(),
            )
        })
        .collect();
    let (mut index, mut fresh) = (Index::new(), Index::new());
    commit(&mut index, "doc-1", &seed);
    commit(&mut fresh, "doc-1", &seed);
    // Kept from here on, in the index and so in each copy of it.
    assert!(index.len(&listing, &anyone) > 0);
    let copy = index.clone();
    let before = listed(&copy, &listing, &anyone);
    let open = count(&copy, ISSUE, &[Filter::Is("state".into(), "open".into())]);
    let row = copy.get(ISSUE, "i0001").cloned();
    for n in (0..1200).step_by(3) {
        let change = issue(
            &format!("i{n:04}"),
            if n % 2 == 0 { "board" } else { "other" },
            &format!("{n:04}"),
            &format!("Issue {n} again"),
            "done",
            9,
        );
        commit(&mut index, "doc-1", std::slice::from_ref(&change));
        commit(&mut fresh, "doc-1", &[change]);
    }
    let gone = Change::Remove {
        kind: ISSUE.to_owned(),
        id: "i0001".to_owned(),
    };
    commit(&mut index, "doc-1", std::slice::from_ref(&gone));
    commit(&mut fresh, "doc-1", &[gone]);
    assert_eq!(
        listed(&copy, &listing, &anyone),
        before,
        "the copy's listing"
    );
    assert_eq!(copy.len(&listing, &anyone), before.len());
    for (position, id) in before.iter().enumerate().step_by(37) {
        assert_eq!(copy.position(&listing, id, &anyone), Some(position));
    }
    assert_eq!(
        count(&copy, ISSUE, &[Filter::Is("state".into(), "open".into())]),
        open
    );
    assert_eq!(copy.get(ISSUE, "i0001").cloned(), row);
    let now = listed(&fresh, &listing, &anyone);
    assert_ne!(now, before, "the commits moved the listing");
    assert_eq!(
        listed(&index, &listing, &anyone),
        now,
        "the index's own listing"
    );
    assert_eq!(index.len(&listing, &anyone), now.len());
    assert!(index.get(ISSUE, "i0001").is_none());
}

/// Readers on other threads read copies published while one writer commits, as a store's readers
/// read the index its writes publish: each sees whole commits only. Every commit moves one issue
/// out of `open` and another into it, so a copy that held half a commit would count one more or
/// one fewer. Readers also ask for listings no copy keeps yet, which each keeps in the copy it
/// reads while the writer moves its own.
#[test]
fn readers_of_published_copies_see_whole_commits_only() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    let open_filter = [Filter::Is("state".into(), "open".into())];
    let mut index = Index::new();
    let seed: Vec<Change> = (0..1000)
        .map(|n| {
            issue(
                &format!("i{n:04}"),
                "board",
                &format!("{n:04}"),
                &format!("Issue {n}"),
                if n % 2 == 0 { "open" } else { "done" },
                i64::from(n % 5),
            )
        })
        .collect();
    commit(&mut index, "doc-1", &seed);
    let open = count(&index, ISSUE, &open_filter);
    let published = Arc::new(Mutex::new(Arc::new(index.clone())));
    let done = Arc::new(AtomicBool::new(false));
    let readers: Vec<_> = (0..3)
        .map(|reader| {
            let (published, done) = (Arc::clone(&published), Arc::clone(&done));
            let open_filter = open_filter.clone();
            std::thread::spawn(move || {
                let listing = Query::of(ISSUE, 10)
                    .filter(Filter::Is(PARENT.into(), "board".into()))
                    .filter(Filter::Is("state".into(), "open".into()))
                    .order(Order::by("points").then("title", reader % 2 == 0));
                let mut reads = 0_u32;
                while !done.load(Ordering::Relaxed) || reads < 20 {
                    let copy = Arc::clone(&published.lock().unwrap());
                    assert_eq!(copy.count(ISSUE, &open_filter, &anyone), open);
                    assert_eq!(copy.len(&listing, &anyone), open, "the kept listing");
                    assert_eq!(listed(&copy, &listing, &anyone).len(), open);
                    reads = reads.saturating_add(1);
                }
            })
        })
        .collect();
    for step in 0..300_usize {
        let opened = step.saturating_mul(2).saturating_add(1);
        let closed = step.saturating_mul(2).saturating_add(2);
        let changes = [
            issue(
                &format!("i{opened:04}"),
                "board",
                &format!("{opened:04}"),
                &format!("Issue {opened}"),
                "open",
                i64::try_from(step % 5).unwrap(),
            ),
            issue(
                &format!("i{closed:04}"),
                "board",
                &format!("{closed:04}"),
                &format!("Issue {closed}"),
                "done",
                0,
            ),
        ];
        commit(&mut index, "doc-1", &changes);
        *published.lock().unwrap() = Arc::new(index.clone());
    }
    done.store(true, Ordering::Relaxed);
    for reader in readers {
        reader.join().unwrap();
    }
    assert_eq!(count(&index, ISSUE, &open_filter), open);
}

/// The reminders due by now, asked again each second with that second as their bound, read the
/// few resources that hold a reminder: the thousands that hold none are never walked, so no
/// listing of them is kept and pushes out the listings a window shows.
#[test]
fn a_range_of_a_field_few_hold_reads_only_its_holders() {
    let mut index = Index::new();
    let changes: Vec<Change> = (0..2000)
        .map(|n| {
            let mut change = issue(
                &format!("i{n:04}"),
                "board",
                &format!("{n:04}"),
                &format!("Issue {n}"),
                "open",
                1,
            );
            if n % 100 == 0
                && let Change::Put { fields, .. } = &mut change
            {
                fields.insert(
                    "remind".to_owned(),
                    Cell::One(format!("2026-01-{:02}", n / 100 + 1).into()),
                );
            }
            change
        })
        .collect();
    commit(&mut index, "doc-1", &changes);
    for day in 1..=40 {
        let now = format!("2026-01-{day:02}");
        let due = Query::of(ISSUE, 200)
            .filter(Filter::Present("remind".into()))
            .filter(Filter::Within {
                field: "remind".into(),
                from: Bound::Unbounded,
                to: Bound::Included(now.as_str().into()),
            });
        let expected: Vec<String> = (0..2000)
            .filter(|n| n % 100 == 0 && n / 100 < day)
            .map(|n| format!("i{n:04}"))
            .collect();
        assert_eq!(ids(&index, &due), expected, "the reminders due by {now}");
        assert_eq!(count(&index, ISSUE, &due.filters), expected.len());
    }
    assert_eq!(
        index.kept(),
        0,
        "forty asks of the reminders due, each by another bound, kept {} listings of every issue",
        index.kept()
    );
}

#[test]
fn a_row_is_found_by_its_position_and_a_position_by_its_row() {
    // Three reader sets, interleaved in the kind's order, so a listing merges their tables.
    let mut index = Index::new();
    for (n, readers) in (0..300).zip(["everyone", "ada", "team"].iter().cycle()) {
        let state = ["open", "doing", "done"][n % 7 % 3];
        let change = issue(
            &format!("i{n:03}"),
            &format!("board{}", n % 2),
            &format!("{n:04}"),
            &format!("Issue {n}"),
            state,
            i64::try_from(n % 11).unwrap(),
        );
        index.committed(&Commit {
            doc: readers,
            readers,
            heads: &[],
            changes: &[change],
        });
    }
    let not_ada = |readers: &str| readers != "ada";
    let queries = [
        Query::of(ISSUE, 7),
        Query::of(ISSUE, 7).order(Order::by("points")),
        Query::of(ISSUE, 7).order(Order::by("points").descending()),
        Query::of(ISSUE, 7).filter(Filter::Is("state".into(), "doing".into())),
        Query::of(ISSUE, 7)
            .filter(Filter::Is(PARENT.into(), "board1".into()))
            .order(Order::default().descending()),
        Query::of(ISSUE, 7).filter(Filter::Has("labels".into(), "done".into())),
        Query::of(ISSUE, 7)
            .filter(Filter::Within {
                field: "points".into(),
                from: Bound::Excluded(2.into()),
                to: Bound::Included(8.into()),
            })
            .order(Order::by("points")),
        // Not one span of any order: answered by walking the listing.
        Query::of(ISSUE, 7)
            .filter(Filter::Is("state".into(), "open".into()))
            .order(Order::by("points").descending()),
    ];
    for may_read in [&anyone as &dyn Fn(&str) -> bool, &not_ada] {
        for query in &queries {
            let all = listed(&index, query, may_read);
            assert_eq!(index.len(query, may_read), all.len(), "{query:?}");
            for start in [
                0,
                1,
                6,
                50,
                all.len().saturating_sub(3),
                all.len(),
                all.len() + 4,
            ] {
                let page = index.at(query, start, may_read);
                let expected: Vec<&String> = all.iter().skip(start).take(7).collect();
                assert_eq!(
                    page.ids().collect::<Vec<_>>(),
                    expected,
                    "{query:?} at {start}"
                );
                // The page's cursor continues where it ended.
                let rest = index.query(&query.clone().after(page.next), may_read);
                if start + 7 < all.len() {
                    assert_eq!(rest.ids().next(), all.get(start + 7).map(String::as_str));
                }
            }
            for (position, id) in all.iter().enumerate() {
                assert_eq!(
                    index.position(query, id, may_read),
                    Some(position),
                    "{query:?} {id}"
                );
            }
        }
    }
    let unlisted = Query::of(ISSUE, 7).filter(Filter::Is("state".into(), "doing".into()));
    let open = listed(
        &index,
        &Query::of(ISSUE, 300).filter(Filter::Is("state".into(), "open".into())),
        &anyone,
    );
    assert_eq!(index.position(&unlisted, &open[0], &anyone), None);
    assert_eq!(
        index.position(&Query::of(ISSUE, 7), "i001", &not_ada),
        None,
        "ada's alone"
    );
}

#[test]
#[allow(
    clippy::too_many_lines,
    clippy::unreachable,
    clippy::string_slice,
    reason = "a full sort of every issue, written out beside the index it checks"
)]
fn an_order_by_several_fields_and_any_filter_pages_as_a_full_sort_would() {
    use collab_types::store::Absent;
    // Points repeat, so the order's later fields decide; a third of the issues hold no points.
    let mut index = Index::new();
    let mut all: Vec<(String, Value, String, String)> = Vec::new();
    for (n, readers) in (0..240).zip(["everyone", "ada"].iter().cycle()) {
        let id = format!("i{n:03}");
        let state = ["open", "doing", "done"][n % 5 % 3];
        let points = if n % 3 == 0 {
            Value::Null
        } else {
            Value::from(i64::try_from(n % 4).unwrap())
        };
        let title = format!("{} issue {n}", ["fix", "add", "drop"][n % 7 % 3]);
        let Change::Put {
            kind,
            parent,
            order,
            mut fields,
            ..
        } = issue(&id, "board", &format!("{n:04}"), &title, state, 0)
        else {
            unreachable!()
        };
        fields.insert("points".to_owned(), Cell::One(points.clone()));
        index.committed(&Commit {
            doc: readers,
            readers,
            heads: &[],
            changes: &[Change::Put {
                kind,
                id: id.clone(),
                parent,
                order,
                fields,
            }],
        });
        all.push((id, points, state.to_owned(), title));
    }
    let orders = [
        Order::by("points").then("state", false),
        Order::by("points").descending().then("state", true),
        Order::by("points")
            .absent(Absent::Last)
            .then("title", false),
        Order::by("points").descending().absent(Absent::First),
        Order::default().absent(Absent::Last).then("state", false),
    ];
    let filters = [
        vec![],
        vec![Filter::Any(vec![
            Filter::Is("state".into(), "open".into()),
            Filter::Like("title".into(), "drop*1*".into()),
        ])],
        vec![
            Filter::Present("points".into()),
            Filter::Not(Box::new(Filter::Is("state".into(), "done".into()))),
        ],
    ];
    let rank = |order: &Order,
                a: &(String, Value, String, String),
                b: &(String, Value, String, String)| {
        let field = |row: &(String, Value, String, String), name: &str| match name {
            "points" => row.1.clone(),
            "state" => Value::from(row.2.as_str()),
            "title" => Value::from(row.3.as_str()),
            _ => Value::Null,
        };
        let first = |row: &(String, Value, String, String)| match &order.by {
            collab_types::store::Sort::Field(name) => field(row, name),
            collab_types::store::Sort::Position => {
                Value::from(format!("{:04}", row.0[1..].parse::<u32>().unwrap()))
            }
        };
        let compare = |x: Value, y: Value, down: bool| match (&x, &y, order.absent) {
            (Value::Null, Value::Null, Some(_)) => std::cmp::Ordering::Equal,
            (Value::Null, _, Some(Absent::First)) | (_, Value::Null, Some(Absent::Last)) => {
                std::cmp::Ordering::Less
            }
            (Value::Null, _, Some(Absent::Last)) | (_, Value::Null, Some(Absent::First)) => {
                std::cmp::Ordering::Greater
            }
            _ if down => y.cmp(&x),
            _ => x.cmp(&y),
        };
        let mut ordering = compare(first(a), first(b), order.descending);
        for (name, down) in &order.then {
            ordering = ordering.then_with(|| compare(field(a, name), field(b, name), *down));
        }
        // Then their place: the issue's number, as its order key.
        let place = a.0.cmp(&b.0);
        ordering.then(if order.descending {
            place.reverse()
        } else {
            place
        })
    };
    let holds = |filters: &[Filter], row: &(String, Value, String, String)| {
        filters.iter().all(|filter| match filter {
            Filter::Any(_) => {
                row.2 == "open" || {
                    let t = &row.3;
                    t.starts_with("drop") && t["drop".len()..].contains('1')
                }
            }
            Filter::Present(_) => row.1 != Value::Null,
            Filter::Not(_) => row.2 != "done",
            _ => true,
        })
    };
    let not_ada = |readers: &str| readers != "ada";
    for may_read in [&anyone as &dyn Fn(&str) -> bool, &not_ada] {
        for order in &orders {
            for filter in &filters {
                let mut expected: Vec<&(String, Value, String, String)> = all
                    .iter()
                    .enumerate()
                    .filter(|(n, row)| {
                        (may_read(if n % 2 == 0 { "everyone" } else { "ada" }))
                            && holds(filter, row)
                    })
                    .map(|(_, row)| row)
                    .collect();
                expected.sort_by(|a, b| rank(order, a, b));
                let expected: Vec<String> = expected.into_iter().map(|row| row.0.clone()).collect();
                let mut query = Query::of(ISSUE, 9).order(order.clone());
                query.filters = filter.clone();
                assert_eq!(
                    listed(&index, &query, may_read),
                    expected,
                    "{order:?} {filter:?}"
                );
                assert_eq!(
                    index.position(&query, &expected[expected.len() / 2], may_read),
                    Some(expected.len() / 2)
                );
            }
        }
    }
}

#[test]
fn pages_follow_the_kinds_order_and_resume_after_their_cursor() {
    let index = board();
    let first = query(&index, &Query::of(ISSUE, 4));
    assert_eq!(first.ids().collect::<Vec<_>>(), ["i0", "i1", "i2", "i3"]);
    let second = query(&index, &Query::of(ISSUE, 4).after(first.next));
    assert_eq!(second.ids().collect::<Vec<_>>(), ["i4", "i5", "i6", "i7"]);
    let last = query(&index, &Query::of(ISSUE, 4).after(second.next));
    assert_eq!(last.ids().collect::<Vec<_>>(), ["i8", "i9"]);
    assert!(last.next.is_none(), "the last page names no next one");
}

#[test]
fn a_cursor_still_resumes_after_the_resource_it_ended_at_left() {
    let mut index = board();
    let first = query(&index, &Query::of(ISSUE, 3));
    commit(
        &mut index,
        "doc-1",
        &[Change::Remove {
            kind: ISSUE.to_owned(),
            id: "i2".to_owned(),
        }],
    );
    let next = ids(&index, &Query::of(ISSUE, 3).after(first.next));
    assert_eq!(next, ["i3", "i4", "i5"]);
}

#[test]
fn filters_narrow_by_value_member_range_and_text() {
    let index = board();
    let open = Query::of(ISSUE, 100).filter(Filter::Is("state".into(), "open".into()));
    assert_eq!(ids(&index, &open), ["i0", "i2", "i4", "i6", "i8"]);

    let labelled = Query::of(ISSUE, 100).filter(Filter::Has("labels".into(), "done".into()));
    assert_eq!(ids(&index, &labelled), ["i1", "i3", "i5", "i7", "i9"]);

    let middle = Query::of(ISSUE, 100).filter(Filter::Within {
        field: "points".into(),
        from: Bound::Excluded(Value::Int(3)),
        to: Bound::Included(Value::Float(6.0)),
    });
    assert_eq!(ids(&index, &middle), ["i4", "i5", "i6"]);

    let both = Query::of(ISSUE, 100)
        .filter(Filter::Is("state".into(), "open".into()))
        .filter(Filter::Contains("title".into(), "ISSUE 4".into()));
    assert_eq!(ids(&index, &both), ["i4"]);

    assert_eq!(count(&index, ISSUE, &[]), 10);
    assert_eq!(count(&index, ISSUE, &open.filters), 5);
    assert_eq!(count(&index, ISSUE, &both.filters), 1);
}

#[test]
fn a_filtered_page_resumes_after_its_cursor() {
    let index = board();
    let open = Query::of(ISSUE, 2).filter(Filter::Is("state".into(), "open".into()));
    let first = query(&index, &open);
    assert_eq!(first.ids().collect::<Vec<_>>(), ["i0", "i2"]);
    let second = query(&index, &open.after(first.next));
    assert_eq!(second.ids().collect::<Vec<_>>(), ["i4", "i6"]);
}

#[test]
fn a_field_sorts_either_way() {
    let index = board();
    let most = Query::of(ISSUE, 3).order(Order::by("points").descending());
    let first = query(&index, &most);
    assert_eq!(first.ids().collect::<Vec<_>>(), ["i9", "i8", "i7"]);
    assert_eq!(ids(&index, &most.after(first.next)), ["i6", "i5", "i4"]);
}

#[test]
fn a_change_moves_a_resource_between_values_and_places() {
    let mut index = board();
    commit(
        &mut index,
        "doc-1",
        &[issue("i1", "board", "a99", "Issue 1", "open", 1)],
    );
    let open = Query::of(ISSUE, 100).filter(Filter::Is("state".into(), "open".into()));
    assert_eq!(ids(&index, &open), ["i0", "i2", "i4", "i6", "i8", "i1"]);
    let done = Query::of(ISSUE, 100).filter(Filter::Has("labels".into(), "done".into()));
    assert_eq!(ids(&index, &done), ["i3", "i5", "i7", "i9"]);
}

#[test]
fn nested_resources_are_listed_by_their_parent_across_documents() {
    let mut index = board();
    commit(
        &mut index,
        "doc-2",
        &[issue("j0", "other-board", "a0", "Elsewhere", "open", 0)],
    );
    let other = Query::of(ISSUE, 100).filter(Filter::Is(PARENT.into(), "other-board".into()));
    assert_eq!(ids(&index, &other), ["j0"]);
    assert_eq!(
        count(&index, ISSUE, &[Filter::Is(PARENT.into(), "board".into())]),
        10
    );
    assert_eq!(index.get(ISSUE, "j0").unwrap().doc, "doc-2");
}

#[test]
fn a_resource_moved_to_another_document_stays_whichever_commit_comes_first() {
    let mut index = board();
    let moved = issue("i3", "board", "a3", "Issue 3", "done", 3);
    // The new document's commit arrives before the old one's removal.
    commit(&mut index, "doc-2", std::slice::from_ref(&moved));
    commit(
        &mut index,
        "doc-1",
        &[Change::Remove {
            kind: ISSUE.to_owned(),
            id: "i3".to_owned(),
        }],
    );
    assert_eq!(index.get(ISSUE, "i3").unwrap().doc, "doc-2");

    index.forget("doc-1");
    assert_eq!(ids(&index, &Query::of(ISSUE, 100)), ["i3"]);
}

#[test]
fn a_surface_declares_types_their_indexed_fields_and_what_nests_in_them() {
    let surface: tilo_actions::surface::Surface = toml_like(serde_json::json!({
        "kind": "tasks.tracker",
        "label": "Tracker",
        "version": 1,
        "types": [
            {"name": "Tracker", "fields": [
                {"name": "name", "type": "text"},
                {"name": "issues", "type": {"collection": {"named": "Issue"}}},
            ]},
            {"name": "Issue", "fields": [
                {"name": "title", "type": "text"},
                {"name": "body", "type": "rich_text"},
                {"name": "state", "type": {"named": "State"}},
                {"name": "due", "type": {"option": "date"}},
                {"name": "labels", "type": {"set": "text"}},
                {"name": "comments", "type": {"collection": {"named": "Comment"}}},
            ]},
            {"name": "Comment", "fields": [{"name": "text", "type": "text"}]},
            {"name": "State", "cases": [{"name": "open"}, {"name": "done"}]},
        ],
    }));
    let schema = Schema::of_app("so.tilo.test", &surface);
    let names: Vec<&str> = schema.types.iter().map(|ty| ty.name.as_str()).collect();
    assert_eq!(names, ["Tracker", "Issue", "Comment", "tasks.tracker"]);
    let issue = schema.get("Issue").unwrap();
    let fields: Vec<(&str, FieldKind)> = issue
        .fields
        .iter()
        .map(|field| (field.name.as_str(), field.kind))
        .collect();
    assert_eq!(
        fields,
        [
            ("title", FieldKind::Scalar),
            ("state", FieldKind::Scalar),
            ("due", FieldKind::Scalar),
            ("labels", FieldKind::Set),
        ]
    );
    assert_eq!(
        issue.nested,
        [("comments".to_owned(), "Comment".to_owned())]
    );
    assert_eq!(
        schema.get("Tracker").unwrap().nested,
        [("issues".to_owned(), "Issue".to_owned())]
    );
}

/// A type's newer version only adds fields and containers: one that drops, renames, moves or
/// retypes what an older version declares is refused, and the store keeps the older type.
#[test]
fn a_type_version_only_adds_fields_and_containers() {
    use tilo_actions::surface::Surface;
    // `tracker_surface` at version 2, as `edit` changes it.
    let later = |edit: fn(&mut serde_json::Value)| {
        let mut surface = serde_json::to_value(tracker_surface()).expect("a surface");
        surface["version"] = 2.into();
        edit(&mut surface);
        toml_like(surface)
    };
    let refused = |store: &mut tilo_resource_store::Store, surface: &Surface| {
        store
            .declare(Schema::of_app("so.tilo.test", surface))
            .expect_err("a version that does not only add is refused")
    };
    let mut store = tilo_resource_store::Store::new(crate::WORKSPACE);
    store
        .declare(Schema::of_app("so.tilo.test", &tracker_surface()))
        .expect("the first version is declared");

    let dropped = later(|surface| {
        surface["types"][0]["fields"]
            .as_array_mut()
            .expect("the tracker's fields")
            .retain(|field| field["name"] != "name");
    });
    assert!(refused(&mut store, &dropped).contains("drops the field `name`"));
    let retyped = later(|surface| surface["types"][0]["fields"][0]["type"] = "int".into());
    assert!(refused(&mut store, &retyped).contains("retypes the field `name`"));
    let moved = later(|surface| surface["types"][0]["fields"][1]["name"] = "rows".into());
    assert!(refused(&mut store, &moved).contains("no longer nests `Issue` in `issues`"));
    assert!(
        store
            .schema()
            .get("Tracker")
            .is_some_and(|tracker| tracker.field("name").is_some()),
        "the store keeps the type the first version declared"
    );

    let added = later(|surface| {
        surface["types"][0]["fields"]
            .as_array_mut()
            .expect("the tracker's fields")
            .push(serde_json::json!({"name": "due", "type": {"option": "date"}}));
    });
    store
        .declare(Schema::of_app("so.tilo.test", &added))
        .expect("a version that only adds is declared");
    assert!(
        store
            .schema()
            .get("Tracker")
            .is_some_and(|tracker| tracker.field("due").is_some())
    );
}

/// A tracker whose issues are part of it and whose comments are a storage unit of their own.
fn tracker_surface() -> tilo_actions::surface::Surface {
    toml_like(serde_json::json!({
        "kind": "tasks.tracker",
        "label": "Tracker",
        "version": 1,
        "verbs": [
            {"id": "rename", "kind": "undoable"},
            {"id": "comment", "kind": "undoable", "writes": ["comments.*"]},
        ],
        "fields": [
            {"path": "issues.*.state", "owner": "issue", "type": "text", "readonly": true},
            {"path": "issues.*.comments", "owner": "issue", "stored": "collection",
             "type": {"collection": {"named": "Comment"}}, "unit": true},
        ],
        "types": [
            {"name": "Tracker", "fields": [
                {"name": "name", "type": "text"},
                {"name": "issues", "type": {"collection": {"named": "Issue"}}},
            ]},
            {"name": "Issue", "fields": [
                {"name": "title", "type": "text"},
                {"name": "state", "type": "text"},
                {"name": "comments", "type": {"collection": {"named": "Comment"}}},
            ]},
            {"name": "Comment", "fields": [{"name": "text", "type": "text"}]},
        ],
    }))
}

/// A board whose notices are a storage unit of their own that only their verbs write, as the
/// person's devices keep theirs: a direct edit of the record names the record unit alone.
fn notice_board_surface() -> tilo_actions::surface::Surface {
    toml_like(serde_json::json!({
        "kind": "test.notice-board",
        "label": "NoticeBoard",
        "version": 1,
        "verbs": [
            {"id": "type", "kind": "undoable", "writes": ["record"]},
            {"id": "show-notice", "kind": "undoable", "writes": ["record", "notices.*"]},
        ],
        "fields": [
            {"path": "value", "owner": "board", "type": "text"},
            {"path": "notices", "owner": "board", "stored": "keyed", "readonly": true,
             "unit": true, "type": {"map": {"named": "Notice"}}},
        ],
        "types": [
            {"name": "Notice", "fields": [{"name": "title", "type": "text"}]},
        ],
    }))
}

/// A surface holding a record of another kind in a field, with one verb: the kind the verb
/// writes is the one that surface declares, and this one declares no unit of it.
fn outer_surface() -> tilo_actions::surface::Surface {
    toml_like(serde_json::json!({
        "kind": "test.outer",
        "label": "Outer",
        "version": 1,
        "verbs": [{"id": "act", "kind": "undoable"}],
        "fields": [
            {"path": "inner", "stored": "record", "type": {"resource": "test.inner"}},
        ],
        "types": [],
    }))
}

/// The kind `outer_surface` holds a record of, whose `extra` is a unit collection of its own.
fn inner_surface() -> tilo_actions::surface::Surface {
    toml_like(serde_json::json!({
        "kind": "test.inner",
        "label": "Inner",
        "version": 1,
        "verbs": [{"id": "edit-inner", "kind": "undoable"}],
        "fields": [
            {"path": "value", "owner": "inner", "type": "text"},
            {"path": "extra", "owner": "inner", "stored": "collection", "unit": true,
             "type": {"collection": {"named": "Extra"}}},
        ],
        "types": [
            {"name": "Inner", "fields": [
                {"name": "value", "type": "text"},
                {"name": "extra", "type": {"collection": {"named": "Extra"}}},
            ]},
            {"name": "Extra", "fields": [{"name": "text", "type": "text"}]},
        ],
    }))
}

/// A tilolang package's surface, as `package_surfaces` writes one: its record is described by
/// the fields it lists, under the ids a document stores them by, and `types` names its enums
/// only. The record is the surface's own kind, and no `types` entry names it.
fn tilolang_surface() -> tilo_actions::surface::Surface {
    toml_like(serde_json::json!({
        "kind": "tl.so.tilo.lang.gallery.Gallery",
        "label": "Gallery",
        "version": 1,
        "verbs": [
            {"id": "$create", "kind": "undoable"},
            {"id": "edit-text", "kind": "undoable"},
        ],
        "fields": [
            {"path": "bmdkc22s", "owner": "gallery", "title": "name", "type": "text"},
            {"path": "5fbblehc", "owner": "gallery", "title": "backlog_items",
             "stored": "collection",
             "type": {"collection": {"resource": "tl.so.tilo.lang.gallery.Item"}}},
            {"path": "5fbblehc.*.y5gdkqew", "owner": "item", "title": "title", "type": "text"},
        ],
        "types": [
            {"name": "Urgency", "cases": [{"name": "none"}, {"name": "low"}]},
        ],
    }))
}

/// The surface of a tilolang package's list type: `add` and `move` write the list, and the items
/// they make and move are the kind its collection nests, declared by a surface of its own.
fn tilolang_list_surface() -> tilo_actions::surface::Surface {
    toml_like(serde_json::json!({
        "kind": "tl.so.tilo.todo.TodoList",
        "label": "TodoList",
        "version": 1,
        "verbs": [
            {"id": "$create", "kind": "undoable"},
            {"id": "add", "kind": "undoable"},
            {"id": "move", "kind": "undoable"},
            {"id": "remove", "kind": "undoable"},
            {"id": "mention", "kind": "undoable"},
        ],
        "fields": [
            {"path": "n1", "owner": "todolist", "title": "name", "type": "text"},
            {"path": "i5", "owner": "todolist", "title": "items", "stored": "collection",
             "type": {"collection": {"resource": "tl.so.tilo.todo.Todo"}}},
            {"path": "i5.*.t7", "owner": "todo", "title": "title", "type": "text"},
        ],
    }))
}

/// The surface of the type the list's items are: a record of its own app, with a collection of
/// comments of a third.
fn tilolang_todo_surface() -> tilo_actions::surface::Surface {
    toml_like(serde_json::json!({
        "kind": "tl.so.tilo.todo.Todo",
        "label": "Todo",
        "version": 1,
        "verbs": [
            {"id": "$create", "kind": "undoable"},
            {"id": "toggle", "kind": "undoable"},
        ],
        "fields": [
            {"path": "t7", "owner": "todo", "title": "title", "type": "text"},
            {"path": "d1", "owner": "todo", "title": "done", "type": "bool"},
            {"path": "c3", "owner": "todo", "title": "comments", "stored": "collection",
             "type": {"collection": {"resource": "tl.so.tilo.todo.Comment"}}},
        ],
    }))
}

/// The surface of the type a todo's comments are.
fn tilolang_comment_surface() -> tilo_actions::surface::Surface {
    toml_like(serde_json::json!({
        "kind": "tl.so.tilo.todo.Comment",
        "label": "Comment",
        "version": 1,
        "verbs": [{"id": "$create", "kind": "undoable"}],
        "fields": [
            {"path": "x1", "owner": "comment", "title": "text", "type": "text"},
        ],
    }))
}

/// The surface of a tilolang package's item type, as `package_surfaces` writes one: `$create`
/// and a title a document keeps under its name.
fn tilolang_item_surface() -> tilo_actions::surface::Surface {
    toml_like(serde_json::json!({
        "kind": "tl.so.tilo.lang.gallery.Item",
        "label": "Item",
        "version": 1,
        "verbs": [
            {"id": "$create", "kind": "undoable"},
        ],
        "fields": [
            {"path": "y5gdkqew", "owner": "item", "title": "title", "type": "text"},
        ],
    }))
}

/// The surface of a tilolang package whose record holds one record of another kind in a field
/// (`stored = "record"`), not in a collection.
fn tilolang_holding_surface() -> tilo_actions::surface::Surface {
    toml_like(serde_json::json!({
        "kind": "tl.so.tilo.clocks.Clocks",
        "label": "Clocks",
        "version": 1,
        "verbs": [{"id": "$create", "kind": "undoable"}],
        "fields": [
            {"path": "n1", "owner": "clocks", "title": "name", "type": "text"},
            {"path": "s2", "owner": "clocks", "title": "stopwatch", "stored": "record",
             "type": {"resource": "tl.so.tilo.clocks.Stopwatch"}},
        ],
    }))
}

/// The surface of the record [`tilolang_holding_surface`]'s field holds.
fn tilolang_held_surface() -> tilo_actions::surface::Surface {
    toml_like(serde_json::json!({
        "kind": "tl.so.tilo.clocks.Stopwatch",
        "label": "Stopwatch",
        "version": 1,
        "verbs": [{"id": "$create", "kind": "undoable"}],
        "fields": [
            {"path": "l3", "owner": "stopwatch", "title": "label", "type": "text"},
        ],
    }))
}

/// A record whose collection holds a union of types nests each of them: a channel, a category
/// and a conversation each stand in the one list a chat's root keeps them in.
#[test]
fn a_collection_of_a_union_nests_each_of_its_types() {
    let surface: tilo_actions::surface::Surface = toml_like(serde_json::json!({
        "kind": "tl.so.tilo.chat.Conversations",
        "label": "Conversations",
        "version": 1,
        "verbs": [{"id": "$create", "kind": "undoable"}],
        "fields": [
            {"path": "c1", "owner": "conversations", "title": "channels", "stored": "collection",
             "type": {"collection": {"union": [
                 {"resource": "tl.so.tilo.chat.Category"},
                 {"resource": "tl.so.tilo.chat.TextChannel"},
             ]}}},
        ],
    }));
    let schema = Schema::of_app("so.tilo.test", &surface);
    assert_eq!(
        schema.get("tl.so.tilo.chat.Conversations").unwrap().nested,
        [
            ("channels".to_owned(), "tl.so.tilo.chat.Category".to_owned()),
            (
                "channels".to_owned(),
                "tl.so.tilo.chat.TextChannel".to_owned()
            ),
        ]
    );
}

/// A surface that names no type of its own kind still declares the record it describes: the store
/// knows the kind its resources are, the fields they hold, and what each verb writes of them.
#[test]
fn a_surface_describes_its_own_record_and_what_its_verbs_write() {
    let schema = Schema::of_app("so.tilo.test", &tilolang_surface());
    let kind = "tl.so.tilo.lang.gallery.Gallery";
    let gallery = schema
        .get(kind)
        .expect("the surface's own record is declared");
    let fields: Vec<&str> = gallery
        .fields
        .iter()
        .map(|field| field.name.as_str())
        .collect();
    assert_eq!(
        fields,
        ["name"],
        "its scalar fields, by the names a document keeps them under"
    );
    assert_eq!(
        gallery.nested,
        [(
            "backlog_items".to_owned(),
            "tl.so.tilo.lang.gallery.Item".to_owned()
        )],
        "the kinds it nests"
    );
    for verb in ["$create", "edit-text"] {
        let writes = schema.verb(verb).expect("the verb is declared");
        let own = writes
            .writes
            .get(kind)
            .unwrap_or_else(|| panic!("{verb} writes the surface's own kind: {writes:?}"));
        assert!(
            own.fields.contains("name"),
            "{verb} writes its fields: {own:?}"
        );
    }
}

#[test]
fn a_verb_writes_what_its_type_holds_and_the_units_it_declares() {
    use tilo_resource_store::FIELD_EDIT;
    let schema = Schema::of_app("so.tilo.test", &tracker_surface());
    let kinds =
        |verb: &str| -> Vec<String> { schema.verb(verb).unwrap().writes.keys().cloned().collect() };
    assert_eq!(kinds("rename"), ["Issue", "Tracker"]);
    assert_eq!(kinds("comment"), ["Comment", "Issue", "Tracker"]);
    let edit = schema.verb(FIELD_EDIT).unwrap();
    assert!(edit.writes["Issue"].sets_only);
    assert!(edit.writes["Issue"].fields.contains("title"));
    assert!(!edit.writes["Issue"].fields.contains("state"));
    assert!(edit.writes["Comment"].fields.contains("text"));
    assert!(!schema.verb("comment").unwrap().writes["Comment"].sets_only);
}

/// A newer declaration of a verb replaces what it may write of a kind, as it replaces the
/// kind's patterns: a unit the earlier version declared and this one does not is no longer its
/// to write.
#[test]
fn a_newer_declaration_replaces_what_a_verb_may_write_of_a_kind() {
    use tilo_actions::PathStep;
    use tilo_resource_store::Store;
    let surface = |version: u32, read_only: bool| {
        let writes = if read_only {
            serde_json::json!(["record"])
        } else {
            serde_json::json!(["record", "status"])
        };
        toml_like(serde_json::json!({
            "kind": "tasks.tracker",
            "label": "Tracker",
            "version": version,
            "verbs": [{"id": "type", "kind": "undoable", "writes": writes}],
            "fields": [
                {"path": "title", "owner": "tracker", "type": "text"},
                {"path": "status", "owner": "tracker", "type": "text",
                 "readonly": read_only, "unit": true},
            ],
            "types": [
                {"name": "Tracker", "fields": [
                    {"name": "title", "type": "text"},
                    {"name": "status", "type": "text"},
                ]},
            ],
        }))
    };
    let mut store = Store::new(WORKSPACE);
    store
        .declare(Schema::of_app("so.tilo.test", &surface(1, false)))
        .unwrap();
    store
        .declare(Schema::of_app("so.tilo.test", &surface(2, true)))
        .unwrap();
    let declared = store.schema().verb("type").expect("the verb is declared");
    let units = &declared.units["tasks.tracker"];
    assert!(
        !units.contains(&vec![PathStep::Field("status".to_owned())]),
        "the newer declaration replaces the earlier one: {units:?}"
    );
}

fn toml_like(value: serde_json::Value) -> tilo_actions::surface::Surface {
    serde_json::from_value(value).expect("a surface")
}

mod placed_reads;

mod store {
    mod compound;
    mod retired;
    use super::*;
    use collab_types::store::Resource;
    use tilo_resource_store::store::DOCUMENT_LIMIT;
    use tilo_resource_store::{
        Proposal, Received, Refusal, Stamp, Store, StoreError, Written, content_resource,
    };

    const MEMBERS: &str = "*";

    fn fields(title: &str, state: &str) -> BTreeMap<String, Cell> {
        BTreeMap::from([
            ("title".to_owned(), Cell::One(title.into())),
            ("state".to_owned(), Cell::One(state.into())),
            (
                "labels".to_owned(),
                Cell::Set(BTreeSet::from([Value::from("bug")])),
            ),
        ])
    }

    /// A store that declares the issues these tests write, as every workspace store declares the
    /// types of the surfaces it holds: one that declares none admits no change it receives.
    fn issues() -> Store {
        issues_titled(false)
    }

    /// [`issues`], whose titles merge character by character when `merging`.
    fn issues_titled(merging: bool) -> Store {
        let field = |name: &str, kind: FieldKind| tilo_resource_store::Field {
            name: name.to_owned(),
            kind,
            value: if merging && name == "title" {
                tilo_resource_store::Expected::Text
            } else {
                tilo_resource_store::Expected::Any
            },
            optional: true,
            merges: merging && name == "title",
        };
        let mut store = Store::new(crate::WORKSPACE);
        store
            .declare(Schema {
                types: vec![tilo_resource_store::Type {
                    name: ISSUE.to_owned(),
                    fields: vec![
                        field("title", FieldKind::Scalar),
                        field("state", FieldKind::Scalar),
                        field("labels", FieldKind::Set),
                    ],
                    nested: Vec::new(),
                    live: None,
                    founding: Vec::new(),
                    origin: None,
                    version: 1,
                }],
                ..Schema::default()
            })
            .unwrap();
        store
    }

    /// A store that declares the files tree's type, as a workspace that holds files declares it:
    /// its chunks are content of the tree's record, and keep their nodes as the tree protocol
    /// writes them.
    fn files_tree() -> Store {
        let mut store = Store::new(crate::WORKSPACE);
        store
            .declare(Schema {
                types: vec![tilo_resource_store::Type {
                    name: collab_types::FILES_TREE_KIND.to_owned(),
                    fields: Vec::new(),
                    nested: Vec::new(),
                    live: None,
                    founding: Vec::new(),
                    origin: None,
                    version: 1,
                }],
                ..Schema::default()
            })
            .unwrap();
        store
    }

    /// [`issues`], with one verb declared: what makes a change's verb checked at all, as every
    /// workspace store that declares any verb does.
    fn verbed() -> Store {
        let mut store = issues();
        store
            .declare(Schema {
                verbs: vec![tilo_resource_store::Verb {
                    name: "edit".to_owned(),
                    writes: BTreeMap::from([(
                        ISSUE.to_owned(),
                        tilo_resource_store::Writes::default(),
                    )]),
                    ..tilo_resource_store::Verb::default()
                }],
                ..Schema::default()
            })
            .unwrap();
        store
    }

    /// [`issues`] with an app's own verb named `undo`, which writes only the issue's title:
    /// the platform writes under `$undo`, so no app needs the plain name for it.
    fn app_undo() -> Store {
        let mut store = issues();
        store
            .declare(Schema {
                verbs: vec![tilo_resource_store::Verb {
                    name: "undo".to_owned(),
                    writes: BTreeMap::from([(
                        ISSUE.to_owned(),
                        tilo_resource_store::Writes {
                            fields: BTreeSet::from(["title".to_owned()]),
                            sets_only: false,
                        },
                    )]),
                    ..tilo_resource_store::Verb::default()
                }],
                ..Schema::default()
            })
            .unwrap();
        store
    }

    fn resource(parent: &str, order: &str, title: &str, state: &str) -> Resource {
        read_by(MEMBERS, parent, order, title, state)
    }

    fn read_by(readers: &str, parent: &str, order: &str, title: &str, state: &str) -> Resource {
        Resource {
            readers: readers.to_owned(),
            parent: Some(parent.to_owned()),
            order: Some(order.to_owned()),
            fields: fields(title, state),
            read: None,
        }
    }

    /// A type `name` whose records hold what [`fields`] writes.
    fn record_type(name: &str) -> tilo_resource_store::Type {
        use tilo_resource_store::{Expected, Field, FieldKind};
        let field = |name: &str, kind| Field {
            name: name.to_owned(),
            kind,
            value: Expected::Text,
            optional: true,
            merges: false,
        };
        tilo_resource_store::Type {
            name: name.to_owned(),
            fields: vec![
                field("title", FieldKind::Scalar),
                field("state", FieldKind::Scalar),
                field("labels", FieldKind::Set),
            ],
            nested: Vec::new(),
            live: None,
            founding: Vec::new(),
            origin: None,
            version: 1,
        }
    }

    fn put(store: &mut Store, id: &str, resource: Resource) -> Vec<Written> {
        store.put(ISSUE, id, resource, &Stamp::default()).unwrap()
    }

    /// Carries every change written to `to`, as sync does.
    fn send(written: &[Written], to: &mut Store) {
        for write in written {
            let refused = to
                .receive(
                    &write.doc,
                    &write.readers,
                    vec![Received {
                        change: write.change.clone(),
                        author: [0; 32],
                        claimed: None,
                    }],
                    &|_: &Proposal<'_>| true,
                )
                .unwrap();
            assert!(refused.is_empty(), "{refused:?}");
        }
    }

    /// A document the store accepted never becomes unreadable: a commit that names no readers —
    /// a content change for a document whose placement the store was not told — files the
    /// document's resources under the set the document stands for, never under none, and leaves
    /// what it held readable.
    #[test]
    fn a_commit_naming_no_readers_leaves_the_documents_resources_readable() {
        let mut index = Index::new();
        let doc = "*/Issue#0";
        index.committed(&Commit {
            doc,
            readers: MEMBERS,
            heads: &[],
            changes: &[issue("i1", "", "a00001", "One", "open", 1)],
        });
        assert_eq!(index.filed(ISSUE, "i1"), Some(MEMBERS), "filed as its set");
        // The commit a content write carries for the same document, naming no readers of it.
        index.committed(&Commit {
            doc,
            readers: "",
            heads: &[],
            changes: &[issue("i1", "", "a00001", "One", "doing", 1)],
        });
        assert_eq!(
            index.filed(ISSUE, "i1"),
            Some(MEMBERS),
            "still filed under the set the document stands for"
        );
        assert!(
            index.get(ISSUE, "i1").is_some()
                && index
                    .filed(ISSUE, "i1")
                    .is_some_and(|readers| readers == MEMBERS),
            "a member still reads what the store accepted"
        );
    }

    /// A document let go of memory is read back from the source, so a store that let it go never
    /// answers a resource it accepted with nothing.
    #[test]
    fn a_document_let_go_is_readable_again_from_the_source() {
        let anyone = |_: &str| true;
        let kept: std::sync::Arc<std::sync::Mutex<BTreeMap<String, Vec<u8>>>> =
            std::sync::Arc::default();
        let source = std::sync::Arc::clone(&kept);
        let mut store = Store::with_source(
            crate::WORKSPACE,
            Box::new(move |doc| {
                source
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get(doc)
                    .cloned()
            }),
        );
        store
            .declare(Schema {
                types: vec![record_type(ISSUE)],
                ..Schema::default()
            })
            .unwrap();
        let written = put(
            &mut store,
            "i1",
            resource("board", "a00001", "Issue", "done"),
        );
        let doc = written[0].doc.clone();
        let bytes = store.evict(&doc).expect("the document was in memory");
        kept.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(doc.clone(), bytes);
        assert!(
            store.get(ISSUE, "i1", &anyone).is_some(),
            "the document read back from the source holds what it held"
        );
    }

    fn listed(store: &Store, query: &Query, may_read: &dyn Fn(&str) -> bool) -> Vec<String> {
        store
            .query(query, may_read)
            .ids()
            .map(str::to_owned)
            .collect()
    }

    /// What a write costs follows what it touched, never how much its kind holds: retitling one
    /// issue of a hundred and one of three thousand writes one change to one document, of the
    /// same operations, and the index answers the new title either way.
    #[test]
    fn a_write_costs_what_it_touched_whatever_its_kind_holds() {
        let retitled = |held: usize| {
            let mut store = issues();
            for n in 0..held {
                put(
                    &mut store,
                    &format!("i{n}"),
                    resource("board", &format!("a{n:05}"), "Issue", "open"),
                );
            }
            let written = put(
                &mut store,
                "i7",
                resource("board", "a00007", "Renamed", "open"),
            );
            assert_eq!(written.len(), 1, "one document is written");
            let found = store.query(
                &Query::of(ISSUE, 10).filter(Filter::Is("title".to_owned(), "Renamed".into())),
                &anyone,
            );
            assert_eq!(found.ids().collect::<Vec<_>>(), ["i7"]);
            let change = &written[0].change;
            (change.len(), change.raw_bytes().len())
        };
        let (small_ops, small_bytes) = retitled(100);
        let (large_ops, large_bytes) = retitled(3_000);
        assert_eq!(large_ops, small_ops, "the same operations at either size");
        assert!(
            large_bytes.abs_diff(small_bytes) <= 8,
            "the change is as large at 3000 issues ({large_bytes} bytes) as at 100 ({small_bytes})"
        );
    }

    /// A type that says when one of it is live keeps a row for each that is, derived from what
    /// the store holds: it comes with the change that made it live, naming that change's device
    /// and time, stays as it was while the resource stays live, goes when it stops, and is read
    /// only by whom its document lets read it.
    #[test]
    fn a_resource_is_live_while_its_types_condition_holds_and_read_as_its_document_is() {
        use tilo_resource_store::{Expected, Field, Type};
        let mut store = Store::new(crate::WORKSPACE);
        store
            .declare(Schema {
                types: vec![Type {
                    name: ISSUE.to_owned(),
                    fields: ["title", "state"]
                        .map(|name| Field {
                            name: name.to_owned(),
                            kind: FieldKind::Scalar,
                            value: Expected::Any,
                            optional: true,
                            merges: false,
                        })
                        .to_vec(),
                    nested: Vec::new(),
                    live: Some(vec![Filter::Is("state".to_owned(), "playing".into())]),
                    founding: Vec::new(),
                    origin: None,
                    version: 1,
                }],
                ..Schema::default()
            })
            .unwrap();
        let on = |device: &str, name: &str, at: &str| Stamp {
            device: device.to_owned(),
            device_name: name.to_owned(),
            at: at.to_owned(),
            ..Stamp::default()
        };
        let song = |title: &str, state: &str| read_by("ada", "board", "a0", title, state);
        let ada = |readers: &str| readers == "ada";
        let bob = |readers: &str| readers == "bob";

        store
            .put(
                ISSUE,
                "song",
                song("Song", "stopped"),
                &on("aa", "Laptop", "2026-11-23T10:00:00Z"),
            )
            .unwrap();
        assert!(store.live(&ada).is_empty(), "a stopped track is not live");
        let before = store.live_revision();

        store
            .put(
                ISSUE,
                "song",
                song("Song", "playing"),
                &on("bb", "Phone", "2026-11-23T10:01:00Z"),
            )
            .unwrap();
        let live = store.live(&ada);
        assert_eq!(
            live.iter()
                .map(|row| (
                    row.kind.as_str(),
                    row.id.as_str(),
                    row.device.as_str(),
                    row.device_name.as_str(),
                    row.since.as_str()
                ))
                .collect::<Vec<_>>(),
            [(ISSUE, "song", "bb", "Phone", "2026-11-23T10:01:00Z")],
            "the change that made it live names where and when"
        );
        assert_ne!(
            store.live_revision(),
            before,
            "whoever shows the rows is told"
        );
        assert!(
            store.live(&bob).is_empty(),
            "who may not read the track sees no row of it"
        );

        store
            .put(
                ISSUE,
                "song",
                song("Song, live", "playing"),
                &on("cc", "Tablet", "2026-11-23T10:02:00Z"),
            )
            .unwrap();
        assert_eq!(
            store.live(&ada)[0].device,
            "bb",
            "a change that leaves it live leaves its row as it was"
        );

        store
            .put(
                ISSUE,
                "song",
                song("Song, live", "stopped"),
                &on("cc", "Tablet", "2026-11-23T10:03:00Z"),
            )
            .unwrap();
        assert!(store.live(&ada).is_empty(), "stopped, it is live no more");
    }

    /// A write taken back leaves the store as it stood before it: a changed resource reads
    /// its earlier fields, one the write made is gone and not counted as removed, and an open
    /// query over the kind is told.
    #[test]
    fn a_write_taken_back_leaves_the_store_as_it_was() {
        let mut store = issues();
        let held = put(&mut store, "a", resource("board", "a0", "Kept", "open"));
        let watch = store.watch(ISSUE);
        let _ = store.changed();
        let renamed = put(&mut store, "a", resource("board", "a0", "Unsent", "open"));
        let made = put(&mut store, "b", resource("board", "a1", "Unsent", "open"));
        assert_eq!(made[0].doc, held[0].doc, "both resources share a document");
        for write in renamed.iter().chain(&made).rev() {
            store.take_back(&write.doc, write.change.deps()).unwrap();
        }
        let title = |store: &Store, id: &str| {
            store
                .get(ISSUE, id, &anyone)
                .and_then(|held| held.fields.get("title").cloned())
        };
        assert_eq!(title(&store, "a"), Some(Cell::One("Kept".into())));
        assert!(
            store.get(ISSUE, "b", &anyone).is_none(),
            "the made resource is gone"
        );
        assert!(
            store.removed(ISSUE, None, &anyone).is_empty(),
            "nothing was removed"
        );
        assert!(store.changed().contains(&watch), "the open query is told");

        let founded = put(
            &mut store,
            "c",
            read_by("ada", "board", "a0", "Alone", "open"),
        );
        assert_ne!(
            founded[0].doc, held[0].doc,
            "another reader set founds its document"
        );
        store
            .take_back(&founded[0].doc, founded[0].change.deps())
            .unwrap();
        assert!(store.get(ISSUE, "c", &anyone).is_none());
        assert!(
            store.document(&founded[0].doc).is_none(),
            "the founded document is let go"
        );
    }

    /// The first and the last version of a resource read alone are the ends of its whole
    /// history, for a root whose history is mostly what was put in it and taken out of it, at
    /// every step, its own removal last.
    #[test]
    fn the_ends_of_a_history_read_alone_are_those_of_the_whole_of_it() {
        let mut store = issues();
        let at = |invocation: &str, moment: u64| Stamp {
            invocation: invocation.to_owned(),
            moment,
            ..Stamp::default()
        };
        let root = |title: &str| Resource {
            readers: MEMBERS.to_owned(),
            parent: None,
            order: None,
            fields: fields(title, "open"),
            read: None,
        };
        let ends_agree = |store: &Store, step: &str| {
            for id in ["board", "board/a", "board/b"] {
                let all = store.versions(ISSUE, id);
                assert_eq!(
                    store.version_end(ISSUE, id, false),
                    all.first().cloned(),
                    "{id}'s first version after {step}"
                );
                assert_eq!(
                    store.version_end(ISSUE, id, true),
                    all.last().cloned(),
                    "{id}'s last version after {step}"
                );
            }
        };
        store
            .put(ISSUE, "board", root("Board"), &at("make", 1))
            .unwrap();
        ends_agree(&store, "the making");
        for (id, moment) in [("board/a", 2), ("board/b", 3)] {
            store
                .put(
                    ISSUE,
                    id,
                    resource("board", id, id, "open"),
                    &at(id, moment),
                )
                .unwrap();
            ends_agree(&store, id);
        }
        store
            .put(ISSUE, "board", root("Renamed"), &at("rename", 4))
            .unwrap();
        ends_agree(&store, "the rename");
        store
            .put(
                ISSUE,
                "board/a",
                resource("board", "a", "Changed", "done"),
                &at("change", 5),
            )
            .unwrap();
        ends_agree(&store, "an item's change");
        store.remove(ISSUE, "board/b", &at("take out", 6)).unwrap();
        ends_agree(&store, "an item's removal");
        let last = store.version_end(ISSUE, "board", true).unwrap();
        assert_eq!(
            last.stamp.map(|stamp| stamp.invocation).as_deref(),
            Some("take out")
        );
        assert!(
            !last.nested.is_empty(),
            "the root's last version names what it took out"
        );
        store.remove(ISSUE, "board/a", &at("empty", 7)).unwrap();
        store.remove(ISSUE, "board", &at("remove", 8)).unwrap();
        ends_agree(&store, "the root's removal");
    }

    fn write_issue_body(store: &mut Store, id: &str, stamp: &Stamp) {
        use automerge::transaction::Transactable as _;
        let ((), written) = store
            .edit_content(ISSUE, id, stamp, |tx, root| {
                let text = tx.put_object(root, "body", automerge::ObjType::Text)?;
                tx.splice_text(&text, 0, 0, "Hello")?;
                Ok(())
            })
            .unwrap();
        assert!(written.is_some(), "the body is written");
    }

    /// The newest version of each resource under a document, most recent first, a page of
    /// them: what changed last stands first, a removed one too, and a resource elsewhere is not
    /// among them.
    #[test]
    fn the_newest_versions_under_a_document_are_read_most_recent_first_a_page_at_a_time() {
        use collab_types::store::wire::{Command, Reply};
        use tilo_resource_store::wire::read;
        let mut store = issues();
        let at = |invocation: &str, moment: u64| Stamp {
            invocation: invocation.to_owned(),
            moment,
            ..Stamp::default()
        };
        for (id, moment) in [
            ("board/a", 1),
            ("board/b", 2),
            ("board/c", 3),
            ("elsewhere/d", 4),
        ] {
            store
                .put(
                    ISSUE,
                    id,
                    resource("board", id, id, "open"),
                    &at(id, moment),
                )
                .unwrap();
        }
        // The first is changed last, and the third removed after that.
        store
            .put(
                ISSUE,
                "board/a",
                resource("board", "a", "First", "done"),
                &at("change", 5),
            )
            .unwrap();
        store.remove(ISSUE, "board/c", &at("remove", 6)).unwrap();
        // What is written in a resource's content is a version of it too, in a document of its
        // own: the second's body is written after all that, and a body elsewhere after that.
        write_issue_body(&mut store, "board/b", &at("b's body", 7));
        write_issue_body(&mut store, "elsewhere/d", &at("d's body", 8));
        let newest = |store: &Store, limit| match read(
            store,
            &Command::Newest {
                within: "board".to_owned(),
                limit,
            },
            &anyone,
        ) {
            Some(Reply::Newest { versions, more }) => (
                versions
                    .into_iter()
                    .map(|(_, id, version)| {
                        (
                            id,
                            version
                                .stamp
                                .map(|stamp| stamp.invocation)
                                .unwrap_or_default(),
                        )
                    })
                    .collect::<Vec<_>>(),
                more,
            ),
            other => panic!("the newest versions are read: {other:?}"),
        };
        let owned = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs
                .iter()
                .map(|(id, invocation)| ((*id).to_owned(), (*invocation).to_owned()))
                .collect()
        };
        assert_eq!(
            newest(&store, 10),
            (
                owned(&[
                    ("board/b", "b's body"),
                    ("board/c", "remove"),
                    ("board/a", "change"),
                ]),
                false
            )
        );
        assert_eq!(
            newest(&store, 2),
            (
                owned(&[("board/b", "b's body"), ("board/c", "remove")]),
                true
            ),
            "a page, saying there are more"
        );
        // A body written after the page was read stands first in the next.
        write_issue_body(&mut store, "board/a", &at("a's body", 9));
        assert_eq!(newest(&store, 1), (owned(&[("board/a", "a's body")]), true));
        // The same version should mark a parent in the overview and in its
        // own window, even when the change was the addition of a child.
        store
            .put(
                ISSUE,
                "board/reply",
                resource("board/a", "reply", "Follow up", "open"),
                &at("reply", 10),
            )
            .unwrap();
        let (rows, _) = newest(&store, 10);
        assert!(rows.contains(&("board/a".to_owned(), "reply".to_owned())));
    }

    #[test]
    fn newest_reorders_warm_documents_after_edits_and_rollback_for_each_reader() {
        let mut store = issues();
        let stamp = |moment| Stamp {
            moment,
            ..Stamp::default()
        };
        let page = |store: &Store, allow: bool| {
            let (rows, more) = store.newest("board", 2, &|set| allow || set == MEMBERS);
            assert!(more);
            rows.into_iter().map(|(_, id, _)| id).collect::<Vec<_>>()
        };
        for i in 1..=64 {
            let holder = format!("board/{i}");
            store
                .put(
                    ISSUE,
                    &format!("{holder}/item"),
                    resource(&holder, "a", "Item", "open"),
                    &stamp(i),
                )
                .unwrap();
        }
        store
            .put(
                ISSUE,
                "board/hidden",
                read_by("limited", "board", "b", "Item", "open"),
                &stamp(65),
            )
            .unwrap();
        assert_eq!(page(&store, true), ["board/hidden", "board/64/item"]);
        let original = page(&store, false);
        assert_eq!(original, ["board/64/item", "board/63/item"]);
        let id = "board/1/item";
        let doc = store.index().get(ISSUE, id).unwrap().doc.clone();
        let before = store.document(&doc).unwrap().get_heads();
        store
            .put(
                ISSUE,
                id,
                resource("board/1", "a", "Updated", "done"),
                &stamp(66),
            )
            .unwrap();
        assert_eq!(page(&store, false), [id, "board/64/item"]);
        store.take_back(&doc, &before).unwrap();
        assert_eq!(page(&store, false), original);
        assert_eq!(page(&store, true), ["board/hidden", "board/64/item"]);
    }

    /// A call that made many resources stamps each with its argument: the page of the newest
    /// versions says who made them, by the call they signed, and not again with what for each,
    /// while each resource's own versions keep it.
    #[test]
    fn the_newest_versions_name_the_signed_call_without_its_argument() {
        use collab_types::store::wire::{Command, Reply};
        use tilo_resource_store::wire::read;
        let mut store = issues();
        let statement = tilo_actions::remote::signed_invocation::InvocationStatement {
            workspace: "w".to_owned(),
            invocation: tilo_actions::InvocationId::new(),
            target: tilo_actions::remote::RemoteActionTarget {
                provider: "so.tilo.issues".to_owned(),
                address: tilo_actions::ActionAddress::new("board", "new_issues"),
            },
            arguments: [0; 32],
            on_behalf_of: None,
            issued_at_ns: 1,
            signer: [0; 32],
        };
        let signed = tilo_actions::remote::SignedInvocation::new(statement, [0; 64], Vec::new());
        let titles =
            tilo_actions::remote::InvokeArgument::Text("a long list of titles".repeat(1000));
        let called = Stamp {
            invocation: "new issues".to_owned(),
            moment: 7,
            signed: Some(Box::new(tilo_actions::remote::SignedCall {
                signed: signed.clone(),
                argument: Some(titles.clone()),
                allowed: None,
                salt: None,
            })),
            ..Stamp::default()
        };
        for id in ["board/d", "board/e"] {
            store
                .put(ISSUE, id, resource("board", id, id, "open"), &called)
                .unwrap();
        }
        let Some(Reply::Newest { versions, .. }) = read(
            &store,
            &Command::Newest {
                within: "board".to_owned(),
                limit: 2,
            },
            &anyone,
        ) else {
            panic!("the newest versions are read");
        };
        for (_, id, version) in versions {
            let call = version.stamp.and_then(|stamp| stamp.signed).unwrap();
            assert_eq!(call.signed, signed, "{id} keeps the call its caller signed");
            assert_eq!(
                call.argument, None,
                "{id} is read without the call's argument"
            );
        }
        assert_eq!(
            store
                .version_end(ISSUE, "board/d", true)
                .unwrap()
                .stamp
                .and_then(|stamp| stamp.signed)
                .and_then(|call| call.argument),
            Some(titles),
            "the resource's own versions keep it"
        );
    }

    #[test]
    fn a_write_is_queried_at_once_and_reaches_a_peer() {
        let mut here = issues();
        let mut there = issues();
        let mut written = put(&mut here, "a", resource("board", "a0", "First", "open"));
        written.extend(put(
            &mut here,
            "b",
            resource("board", "a1", "Second", "done"),
        ));
        let open = Query::of(ISSUE, 10).filter(Filter::Is("state".into(), "open".into()));
        assert_eq!(listed(&here, &open, &anyone), ["a"]);

        send(&written, &mut there);
        assert_eq!(listed(&there, &open, &anyone), ["a"]);
        assert_eq!(
            there.query(&Query::of(ISSUE, 10), &anyone).resources,
            here.query(&Query::of(ISSUE, 10), &anyone).resources
        );
    }

    #[test]
    fn two_devices_changing_different_fields_keep_both() {
        let mut here = issues();
        let mut there = issues();
        let made = put(&mut here, "a", resource("board", "a0", "First", "open"));
        send(&made, &mut there);

        let titled = put(&mut here, "a", resource("board", "a0", "Renamed", "open"));
        let closed = put(&mut there, "a", resource("board", "a0", "First", "done"));
        send(&titled, &mut there);
        send(&closed, &mut here);
        for store in [&here, &there] {
            let stored = store.index().get(ISSUE, "a").unwrap();
            assert_eq!(stored.scalar("title"), Value::from("Renamed"));
            assert_eq!(stored.scalar("state"), Value::from("done"));
        }
    }

    #[test]
    fn two_devices_typing_in_one_merging_text_keep_both() {
        let mut here = issues_titled(true);
        let mut there = issues_titled(true);
        let made = put(&mut here, "a", resource("board", "a0", "Buy milk", "open"));
        send(&made, &mut there);

        let oat = put(
            &mut here,
            "a",
            resource("board", "a0", "Buy oat milk", "open"),
        );
        let today = put(
            &mut there,
            "a",
            resource("board", "a0", "Buy milk today", "done"),
        );
        send(&oat, &mut there);
        send(&today, &mut here);
        for store in [&here, &there] {
            let stored = store.index().get(ISSUE, "a").unwrap();
            assert_eq!(
                stored.scalar("title"),
                Value::from("Buy oat milk today"),
                "both splices are kept"
            );
            assert_eq!(stored.scalar("state"), Value::from("done"));
        }
        // A text that is not declared to merge stays one value: of two writes, one stands.
        let mut here = issues();
        let mut there = issues();
        send(
            &put(&mut here, "a", resource("board", "a0", "Buy milk", "open")),
            &mut there,
        );
        let oat = put(
            &mut here,
            "a",
            resource("board", "a0", "Buy oat milk", "open"),
        );
        let today = put(
            &mut there,
            "a",
            resource("board", "a0", "Buy milk today", "open"),
        );
        send(&oat, &mut there);
        send(&today, &mut here);
        let title = here.index().get(ISSUE, "a").unwrap().scalar("title");
        assert!(
            [Value::from("Buy oat milk"), Value::from("Buy milk today")].contains(&title),
            "{title:?}"
        );
        assert_eq!(
            there.index().get(ISSUE, "a").unwrap().scalar("title"),
            title
        );
    }

    #[test]
    fn a_removal_reaches_a_peer() {
        let mut here = issues();
        let mut there = issues();
        let made = put(&mut here, "a", resource("board", "a0", "First", "open"));
        let gone = here.remove(ISSUE, "a", &Stamp::default()).unwrap();
        send(&made, &mut there);
        assert_eq!(there.count(ISSUE, &[], &anyone), 1);
        send(&[gone], &mut there);
        assert_eq!(there.count(ISSUE, &[], &anyone), 0);
        assert_eq!(here.count(ISSUE, &[], &anyone), 0);
    }

    #[test]
    fn a_reader_is_shown_and_counted_only_what_they_may_read() {
        let mut store = issues();
        put(
            &mut store,
            "shared",
            resource("board", "a0", "Shared", "open"),
        );
        put(
            &mut store,
            "mine",
            read_by("ada-only", "board", "a1", "Private", "open"),
        );
        let ada = |readers: &str| readers == MEMBERS || readers == "ada-only";
        let bob = |readers: &str| readers == MEMBERS;
        let open = Query::of(ISSUE, 10).filter(Filter::Is("state".into(), "open".into()));
        assert_eq!(listed(&store, &open, &ada), ["shared", "mine"]);
        assert_eq!(listed(&store, &open, &bob), ["shared"]);
        assert_eq!(store.count(ISSUE, &open.filters, &bob), 1);
        assert_eq!(store.count(ISSUE, &[], &bob), 1);
        assert!(store.get(ISSUE, "mine", &bob).is_none());
        assert!(store.get(ISSUE, "mine", &ada).is_some());

        // A page that ends in what one reader set holds resumes in the other's.
        let first = store.query(&Query::of(ISSUE, 1), &ada);
        assert_eq!(first.ids().collect::<Vec<_>>(), ["shared"]);
        let next = store.query(&Query::of(ISSUE, 1).after(first.next), &ada);
        assert_eq!(next.ids().collect::<Vec<_>>(), ["mine"]);
    }

    #[test]
    fn a_resource_whose_readers_change_moves_to_a_document_of_theirs() {
        let mut here = issues();
        let mut there = issues();
        let made = put(&mut here, "a", resource("board", "a0", "Draft", "open"));
        send(&made, &mut there);
        let moved = put(
            &mut here,
            "a",
            read_by("ada-only", "board", "a0", "Draft", "open"),
        );
        let docs: Vec<(&str, &str)> = moved
            .iter()
            .map(|write| (write.doc.as_str(), write.readers.as_str()))
            .collect();
        assert_eq!(docs[0], ("*/board#0", MEMBERS));
        let (ada_only, readers) = docs[1];
        assert_eq!(readers, "ada-only");
        assert!(
            ada_only.ends_with("/board#0") && !ada_only.contains("ada"),
            "a reader set other than the group is named by a digest: {ada_only}"
        );
        let ada_only = ada_only.to_owned();
        send(&moved, &mut there);
        let members = |readers: &str| readers == MEMBERS;
        for store in [&here, &there] {
            assert_eq!(store.count(ISSUE, &[], &members), 0);
            assert_eq!(store.count(ISSUE, &[], &anyone), 1);
            assert_eq!(store.index().get(ISSUE, "a").unwrap().doc, ada_only);
        }
    }

    #[test]
    fn a_moved_resources_history_follows_it_for_whoever_read_it_where_it_was() {
        let mut here = issues();
        let stamp = |invocation: &str, moment: u64| Stamp {
            invocation: invocation.to_owned(),
            moment,
            ..Stamp::default()
        };
        let made = here
            .put(
                ISSUE,
                "a",
                resource("board", "a0", "Draft", "open"),
                &stamp("made", 1),
            )
            .unwrap();
        let moved = here
            .put(
                ISSUE,
                "a",
                read_by("ada-only", "board", "a0", "Draft", "open"),
                &stamp("moved", 2),
            )
            .unwrap();
        let steps = |store: &Store, may_read: &dyn Fn(&str) -> bool| -> Vec<String> {
            store
                .versions_read(ISSUE, "a", may_read)
                .into_iter()
                .filter_map(|version| version.stamp.map(|stamp| stamp.invocation))
                .collect()
        };
        // The move is one step, no removal beside it, after what was written where it was.
        assert_eq!(steps(&here, &anyone), ["made", "moved"]);
        // One who reads only where it went reads its history from the move on.
        assert_eq!(steps(&here, &|readers| readers == "ada-only"), ["moved"]);
        // Started again from what was kept, in either order, it reads the same.
        let mut docs: Vec<String> = made.iter().chain(&moved).map(|w| w.doc.clone()).collect();
        docs.dedup();
        for order in [docs.clone(), docs.iter().rev().cloned().collect()] {
            let mut started = issues();
            for doc in &order {
                let bytes = here.document(doc).unwrap().save();
                started.load(doc, &bytes).unwrap();
            }
            assert_eq!(steps(&started, &anyone), ["made", "moved"], "{order:?}");
        }
        // Taken back, it is held where it was first again, and the move stays a step of its
        // history as it was written, the undo one more.
        let undone = here.undo("moved", &stamp("undone", 3)).unwrap();
        let read = |store: &Store| -> Vec<(String, collab_types::history::VersionKind, usize)> {
            store
                .versions(ISSUE, "a")
                .into_iter()
                .map(|version| {
                    let invocation = version.stamp.map(|stamp| stamp.invocation);
                    (
                        invocation.unwrap_or_default(),
                        version.kind,
                        version.fields.len(),
                    )
                })
                .collect()
        };
        let one = collab_types::history::VersionKind::Made;
        let wanted = [
            ("made".to_owned(), one, 3),
            ("moved".to_owned(), one, 3),
            ("undone".to_owned(), one, 3),
        ];
        assert_eq!(read(&here), wanted);
        docs.extend(undone.iter().map(|w| w.doc.clone()));
        docs.sort();
        docs.dedup();
        let mut started = issues();
        for doc in &docs {
            let bytes = here.document(doc).unwrap().save();
            started.load(doc, &bytes).unwrap();
        }
        assert_eq!(read(&started), wanted, "started again");
    }

    #[test]
    fn content_is_written_beside_its_resource_and_moves_with_its_readers() {
        use automerge::marks::{ExpandMark, Mark};
        use automerge::transaction::Transactable as _;
        use automerge::{ObjType, ReadDoc as _};

        let mut here = issues();
        let mut there = issues();
        let mut written = put(&mut here, "a", resource("board", "a0", "Draft", "open"));
        let ((), body) = here
            .edit_content(ISSUE, "a", &Stamp::default(), |tx, root| {
                let text = tx.put_object(root, "body", ObjType::Text)?;
                tx.splice_text(&text, 0, 0, "Hello world")?;
                tx.mark(
                    &text,
                    Mark::new("bold".into(), true, 0, 5),
                    ExpandMark::After,
                )?;
                let steps = tx.put_object(root, "steps", ObjType::List)?;
                tx.insert(&steps, 0, "first")?;
                Ok(())
            })
            .unwrap();
        let body = body.expect("a change");
        assert_eq!(
            body.readers, MEMBERS,
            "content is read by its resource's readers"
        );
        assert_ne!(
            body.doc,
            here.index().get(ISSUE, "a").unwrap().doc,
            "content is in a document of its own"
        );
        written.push(body);
        // An edit that changes nothing writes nothing.
        let ((), none) = here
            .edit_content(ISSUE, "a", &Stamp::default(), |_, _| Ok(()))
            .unwrap();
        assert!(none.is_none());

        send(&written, &mut there);
        let text_of = |store: &mut Store| {
            let (doc, root) = store.content(ISSUE, "a").unwrap()?;
            let (_, text) = doc.get(&root, "body").unwrap()?;
            let marks = doc.marks(&text).unwrap();
            Some((doc.text(&text).unwrap(), marks.len()))
        };
        assert_eq!(text_of(&mut there), Some(("Hello world".to_owned(), 1)));

        // Its readers change: the content moves to a document of theirs, and the old one is
        // emptied, so a member who lost access is sent nothing more of it.
        let moved = put(
            &mut here,
            "a",
            read_by("ada-only", "board", "a0", "Draft", "open"),
        );
        let emptied = moved
            .iter()
            .find(|write| write.readers == MEMBERS && write.doc.contains('~'))
            .expect("the old content emptied");
        assert!(
            moved
                .iter()
                .any(|write| write.readers == "ada-only" && write.doc.contains('~')),
            "the content copied for its new readers"
        );
        assert_eq!(text_of(&mut here), Some(("Hello world".to_owned(), 1)));
        send(&moved, &mut there);
        assert_eq!(text_of(&mut there), Some(("Hello world".to_owned(), 1)));
        let old = there.document(&emptied.doc).unwrap();
        assert_eq!(old.length(automerge::ROOT), 0, "the old content is emptied");
    }

    /// A record whose id is bound to a sealed kind (Mail's root, which Mail declares sealed) is
    /// refused under any other kind on its first write, while the same write of an unbound id
    /// lands.
    #[test]
    fn a_first_write_naming_another_kind_for_a_sealed_id_is_refused() {
        let mailbox = collab_types::workspace_document_id("tl.so.tilo.mail");
        assert!(collab_types::is_sealed_kind("tl.so.tilo.mail"));
        let mut here = issues();
        let mut there = issues();
        let sealed = put(
            &mut here,
            &mailbox,
            resource("board", "a0", "Draft", "open"),
        );
        assert!(
            matches!(
                &deliver(&sealed, &mut there, &|_: &Proposal<'_>| true)[..],
                [Refusal::Underived(why)] if why.contains("tl.so.tilo.mail")
            ),
            "an issue cannot be what the mailbox's id names"
        );
        // Written where nothing was refused before it: what follows a refused change is refused
        // with it.
        let (mut here, mut there) = (issues(), issues());
        let open = put(&mut here, "a", resource("board", "a1", "Plan", "open"));
        assert!(deliver(&open, &mut there, &|_: &Proposal<'_>| true).is_empty());
    }

    /// Carries `written` to `to` as sync does, judged by `admit`; answers why each refused one
    /// was refused.
    fn deliver(
        written: &[Written],
        to: &mut Store,
        admit: &dyn tilo_resource_store::Admit,
    ) -> Vec<tilo_resource_store::Refusal> {
        let mut refused = Vec::new();
        for write in written {
            refused.extend(
                to.receive(
                    &write.doc,
                    &write.readers,
                    vec![Received {
                        change: write.change.clone(),
                        author: [7; 32],
                        claimed: None,
                    }],
                    admit,
                )
                .unwrap()
                .into_iter()
                .map(|(_, why)| why),
            );
        }
        refused
    }

    /// `stamp`, keeping the call a caller signed for it, whose argument names `titles` records.
    fn signed_stamp(verb: &str, titles: usize) -> Stamp {
        use tilo_actions::remote::signed_invocation::InvocationStatement;
        use tilo_actions::remote::{InvokeRequest, SignedCall, SignedInvocation};
        let titles: Vec<String> = (0..titles)
            .map(|at| format!("Task {at}, written by the person who asked for it"))
            .collect();
        let request: InvokeRequest = serde_json::from_value(serde_json::json!({
            "invocation": tilo_actions::InvocationId::new(),
            "target": {"provider": "so.tilo.tasks", "address": {"resource": "so.tilo.tasks", "action": verb}},
            "argument": {"Json": {"titles": &titles}},
        }))
        .unwrap();
        let statement = InvocationStatement::of(crate::WORKSPACE, &request, 9, [5; 32]);
        let call = SignedCall::with(
            &request,
            SignedInvocation::new(statement, [7; 64], vec![1; 512]),
        );
        // The runtime records the arguments beside the call, as an app's action does.
        Stamp {
            signed: Some(Box::new(call)),
            args: vec![serde_json::json!(titles)],
            ..stamp(verb, "i1")
        }
    }

    /// A call that writes many records of one document keeps itself once there, in its first
    /// change, and every other change names it by digest: what the call writes grows with how
    /// many records it writes, never with that times its argument. A holder reads each change
    /// with the call whole, and refuses one whose call is not kept, or not the one it names.
    #[test]
    fn a_call_writing_many_records_keeps_itself_once_per_document() {
        use collab_types::store::wire::Command;
        let drafted = |count: usize| {
            let mut store = issues();
            let stamp = signed_stamp("make", count);
            let command = Command::Batch(
                (0..count)
                    .map(|at| Command::Put {
                        kind: ISSUE.to_owned(),
                        id: format!("t{at}"),
                        resource: resource("board", &format!("a{at:04}"), "Task", "open"),
                        stamp: stamp.clone(),
                    })
                    .collect(),
            );
            let written = tilo_resource_store::wire::draft(&mut store, command).unwrap();
            assert_eq!(written.len(), count);
            let bytes: usize = written
                .iter()
                .map(|write| write.change.raw_bytes().len())
                .sum();
            (written, bytes)
        };
        let (hundred, _) = drafted(100);
        let (written, bytes) = drafted(200);
        let hundred: usize = hundred
            .iter()
            .map(|write| write.change.raw_bytes().len())
            .sum();
        // Twice the records, about twice the bytes: each change past the first names the call
        // in a fixed few bytes, whatever its argument holds.
        assert!(
            bytes * 10 < hundred * 22,
            "200 records: {bytes} bytes; 100: {hundred}"
        );
        let keeping = written
            .iter()
            .filter(|write| Stamp::of(&write.change).unwrap().signed.is_some())
            .count();
        let documents: BTreeSet<&str> = written.iter().map(|write| write.doc.as_str()).collect();
        assert_eq!(keeping, documents.len(), "one copy per document");
        let naming = written
            .iter()
            .filter(|write| Stamp::of(&write.change).unwrap().signed.is_none())
            .map(|write| write.change.raw_bytes().len())
            .max()
            .unwrap();
        assert!(
            naming < 1024,
            "a change naming its call takes {naming} bytes"
        );

        // Every holder reads every change with the call it was made for.
        let mut there = issues();
        let signed = |proposal: &Proposal<'_>| {
            proposal
                .stamp
                .and_then(|stamp| stamp.signed.as_deref())
                .is_some_and(|call| call.argument_signed() == Some(true))
        };
        assert!(deliver(&written, &mut there, &signed).is_empty());
        assert_eq!(there.index().ids_of(ISSUE).count(), 200);

        // A change naming a call no change of its document keeps, or keeping another call than
        // the one it names, is refused.
        let forge = |named: Option<&Stamp>, kept: bool| {
            let mut forger = issues();
            let mut stamp = signed_stamp("make", 3);
            stamp.name_call(kept);
            if let Some(other) = named {
                stamp.call.clone_from(&other.call);
            }
            let written = forger
                .put(
                    ISSUE,
                    "f",
                    resource("board", "f0", "Forged", "open"),
                    &stamp,
                )
                .unwrap();
            deliver(&written, &mut issues(), &signed)
        };
        assert_eq!(
            forge(None, true),
            [Refusal::Uncalled(
                tilo_actions::stamp::CallUnresolved::Missing
            )]
        );
        let mut other = signed_stamp("make", 4);
        other.name_call(false);
        assert_eq!(
            forge(Some(&other), false),
            [Refusal::Uncalled(
                tilo_actions::stamp::CallUnresolved::Mismatch
            )]
        );
    }

    /// `stamp`, keeping the call a caller signed with `argument`, its parts signed too
    /// ([`tilo_actions::remote::SignedCall::of_parts`]), as the request brings it to the host.
    fn parted_stamp(
        verb: &str,
        argument: &serde_json::Value,
        args: Vec<serde_json::Value>,
    ) -> Stamp {
        use tilo_actions::remote::signed_invocation::InvocationStatement;
        use tilo_actions::remote::{InvokeRequest, SignedCall, SignedInvocation};
        let mut request: InvokeRequest = serde_json::from_value(serde_json::json!({
            "invocation": tilo_actions::InvocationId::new(),
            "target": {"provider": "so.tilo.tasks", "address": {"resource": "so.tilo.tasks", "action": verb}},
            "argument": {"Json": argument},
        }))
        .unwrap();
        let statement = InvocationStatement::of(crate::WORKSPACE, &request, 9, [5; 32]);
        let salt = [3; 32];
        let parts = statement.clone().over_parts(&request.argument, &salt);
        request.signed = Some(Box::new(SignedInvocation::new(
            statement,
            [6; 64],
            vec![1; 64],
        )));
        request.context = Some(tilo_actions::ActionContext {
            signed: Some(Box::new(SignedCall::signed_over_parts(
                SignedInvocation::new(parts, [7; 64], vec![1; 64]),
                &salt,
            ))),
            ..tilo_actions::ActionContext::default()
        });
        let call = SignedCall::of(&request).unwrap();
        assert!(call.in_flight());
        Stamp {
            signed: Some(Box::new(call)),
            args,
            ..stamp(verb, "i1")
        }
    }

    /// One call writes a record its whole workspace reads and one only its caller reads, its
    /// caller having signed its argument's parts: each document keeps the call without its
    /// argument, and of the argument only the parts its own changes hold, with their proof. The
    /// shared document's readers never receive the private part, in any byte of it; every
    /// holder admits both documents' changes, and refuses a part changed, a proof changed, or
    /// the other document's part under this one's proof.
    #[test]
    fn a_call_writing_a_shared_and_a_private_record_keeps_in_each_only_its_own_part() {
        use collab_types::store::wire::Command;
        let (shared, private) = ("Plan the offsite SHARED-7f3", "Ada's diagnosis PRIVATE-91c");
        let call = parted_stamp(
            "make",
            &serde_json::json!({"shared": shared, "private": private, "count": 2}),
            vec![serde_json::json!(shared), serde_json::json!(private)],
        );
        let mut store = issues();
        let written = tilo_resource_store::wire::draft(
            &mut store,
            Command::Batch(vec![
                Command::Put {
                    kind: ISSUE.to_owned(),
                    id: "s".to_owned(),
                    resource: resource("board", "a0", shared, "open"),
                    stamp: call.clone(),
                },
                Command::Put {
                    kind: ISSUE.to_owned(),
                    id: "p".to_owned(),
                    resource: read_by("ada-only", "board", "a1", private, "open"),
                    stamp: call,
                },
            ]),
        )
        .unwrap();
        apart(&written, shared, private);
        for write in &written {
            let stamp = Stamp::of(&write.change).unwrap();
            let parts = stamp.parts.as_ref().expect("each change keeps its parts");
            let paths: Vec<&str> = parts.parts.iter().map(|part| part.path.as_str()).collect();
            let call = stamp.signed.as_deref().unwrap();
            assert!(call.argument.is_none() && call.salt.is_none());
            assert!(parts.proves(&call.signed.statement().arguments));
            if write.readers == MEMBERS {
                assert_eq!(paths, ["/shared"]);
                assert_eq!(
                    stamp.args,
                    [serde_json::json!(shared), serde_json::Value::Null]
                );
            } else {
                assert_eq!(paths, ["/private"]);
                assert_eq!(
                    stamp.args,
                    [serde_json::Value::Null, serde_json::json!(private)]
                );
            }
        }

        // Every holder admits both, each with parts that prove against its call.
        let proven = |proposal: &Proposal<'_>| {
            proposal.stamp.is_some_and(|stamp| {
                stamp
                    .signed
                    .as_deref()
                    .zip(stamp.parts.as_ref())
                    .is_some_and(|(call, parts)| parts.proves(&call.signed.statement().arguments))
            })
        };
        let mut there = issues();
        assert!(deliver(&written, &mut there, &proven).is_empty());
        assert_eq!(there.index().ids_of(ISSUE).count(), 2);

        forgeries_are_refused(&written, shared);
    }

    /// What the shared document's readers receive of `written`, uncompressed, holds `shared`
    /// and not `private`, in any byte; what only Ada reads, the other way around.
    fn apart(written: &[Written], shared: &str, private: &str) {
        let received = |readers: &str| {
            let mut doc = automerge::Automerge::new();
            doc.apply_changes(
                written
                    .iter()
                    .filter(|write| write.readers == readers)
                    .map(|write| write.change.clone()),
            )
            .unwrap();
            doc.save_nocompress()
        };
        let holds = |bytes: &[u8], text: &str| {
            bytes
                .windows(text.len())
                .any(|window| window == text.as_bytes())
        };
        let (everyone, ada) = (received(MEMBERS), received("ada-only"));
        assert!(holds(&everyone, shared) && !holds(&everyone, private));
        assert!(holds(&ada, private) && !holds(&ada, shared));
    }

    /// One call no one signed writes a record its whole workspace reads and one only its caller
    /// reads, its arguments recorded beside it: each document keeps of them only what it holds
    /// once written, every other value null, so the shared document's readers never receive the
    /// private one.
    #[test]
    fn an_unsigned_call_writing_a_shared_and_a_private_record_keeps_in_each_only_its_own_args() {
        use collab_types::store::wire::Command;
        let (shared, private) = ("Plan the offsite SHARED-2d8", "Ada's diagnosis PRIVATE-c40");
        let call = Stamp {
            args: vec![serde_json::json!(shared), serde_json::json!(private)],
            ..stamp("make", "i1")
        };
        let written = tilo_resource_store::wire::draft(
            &mut issues(),
            Command::Batch(vec![
                Command::Put {
                    kind: ISSUE.to_owned(),
                    id: "s".to_owned(),
                    resource: resource("board", "a0", shared, "open"),
                    stamp: call.clone(),
                },
                Command::Put {
                    kind: ISSUE.to_owned(),
                    id: "p".to_owned(),
                    resource: read_by("ada-only", "board", "a1", private, "open"),
                    stamp: call,
                },
            ]),
        )
        .unwrap();
        apart(&written, shared, private);
        for write in &written {
            let args = Stamp::of(&write.change).unwrap().args;
            if write.readers == MEMBERS {
                assert_eq!(args, [serde_json::json!(shared), serde_json::Value::Null]);
            } else {
                assert_eq!(args, [serde_json::Value::Null, serde_json::json!(private)]);
            }
        }
        let mut there = issues();
        assert!(deliver(&written, &mut there, &|_: &Proposal<'_>| true).is_empty());
        assert_eq!(there.index().ids_of(ISSUE).count(), 2);
    }

    /// A part changed, a proof changed, or the private part under the shared one's proof, of the
    /// call [`a_call_writing_a_shared_and_a_private_record_keeps_in_each_only_its_own_part`]
    /// wrote, are refused; the change as written is not.
    fn forgeries_are_refused(written: &[Written], shared: &str) {
        use tilo_actions::stamp::CallUnresolved;
        let of = |readers: &str| {
            let write = written
                .iter()
                .find(|write| write.readers == readers)
                .unwrap();
            Stamp::of(&write.change).unwrap()
        };
        let (kept, other) = (of(MEMBERS), of("ada-only"));
        let forged = |edit: &dyn Fn(&mut Stamp)| {
            let mut stamp = kept.clone();
            edit(&mut stamp);
            let mut forger = issues();
            let written = forger
                .put(ISSUE, "f", resource("board", "f0", shared, "open"), &stamp)
                .unwrap();
            deliver(&written, &mut issues(), &|_: &Proposal<'_>| true)
        };
        let unproven = [Refusal::Uncalled(CallUnresolved::Unproven)];
        assert_eq!(
            forged(&|stamp| stamp.parts.as_mut().unwrap().parts[0].value = serde_json::json!("x")),
            unproven
        );
        assert_eq!(
            forged(&|stamp| stamp.parts.as_mut().unwrap().proof[0] = "01".repeat(32)),
            unproven
        );
        assert_eq!(
            forged(&|stamp| stamp
                .parts
                .as_mut()
                .unwrap()
                .parts
                .clone_from(&other.parts.as_ref().unwrap().parts)),
            unproven
        );
        assert!(forged(&|_| {}).is_empty());
    }

    fn stamp(verb: &str, invocation: &str) -> Stamp {
        Stamp {
            invoked: String::new(),
            verb: verb.to_owned(),
            invoker: "ada".to_owned(),
            invocation: invocation.to_owned(),
            membership: vec!["m1".to_owned()],
            ..Stamp::default()
        }
    }

    /// Two devices that made a note and its body as one action, then edited its text and counter
    /// at once: `i2` here, `i3` there, each with the other's change.
    fn edited_on_two_devices() -> (Store, Store) {
        use collab_types::store::wire::{Command, Edit};
        use serde_json::json;
        use tilo_resource_store::wire::write;

        let mut here = issues();
        let mut there = issues();
        // One action, one request: the note and its body.
        let made = write(
            &mut here,
            Command::Batch(vec![
                Command::Put {
                    kind: ISSUE.to_owned(),
                    id: "a".to_owned(),
                    resource: resource("board", "a0", "Draft", "open"),
                    stamp: stamp("make", "i1"),
                },
                Command::Edit {
                    kind: ISSUE.to_owned(),
                    id: "a".to_owned(),
                    edits: vec![
                        Edit::Splice {
                            field: "body".to_owned(),
                            at: 0,
                            delete: 0,
                            insert: "Hello".to_owned(),
                        },
                        Edit::Add {
                            field: "votes".to_owned(),
                            by: 1,
                        },
                        Edit::Set {
                            field: "meta".to_owned(),
                            value: json!({"tags": ["a", "b"]}),
                        },
                    ],
                    stamp: stamp("make", "i1"),
                },
            ]),
        )
        .unwrap();
        send(&made, &mut there);
        // Two devices edit the same text and counter at once: both edits are kept.
        let edit = |store: &mut Store, insert: &str, at: usize, invocation: &str| {
            write(
                store,
                Command::Edit {
                    kind: ISSUE.to_owned(),
                    id: "a".to_owned(),
                    edits: vec![
                        Edit::Splice {
                            field: "body".to_owned(),
                            at,
                            delete: 0,
                            insert: insert.to_owned(),
                        },
                        Edit::Add {
                            field: "votes".to_owned(),
                            by: 1,
                        },
                    ],
                    stamp: stamp("edit", invocation),
                },
            )
            .unwrap()
        };
        let mine = edit(&mut here, "Oh, ", 0, "i2");
        let theirs = edit(&mut there, " world", 5, "i3");
        send(&theirs, &mut here);
        send(&mine, &mut there);
        (here, there)
    }

    /// The content of the issue `a`, as everyone may read it; `None` for any other answer.
    fn content_of(store: &Store) -> Option<serde_json::Value> {
        use collab_types::store::wire::{Command, Reply};
        use tilo_resource_store::wire::read;
        match read(
            store,
            &Command::Content {
                kind: ISSUE.to_owned(),
                id: "a".to_owned(),
            },
            &|_| true,
        ) {
            Some(Reply::Content(content)) => content,
            _ => None,
        }
    }

    fn draft_issue_store() -> Store {
        use collab_types::store::wire::Command;
        use tilo_resource_store::wire::write;
        let mut here = issues();
        write(
            &mut here,
            Command::Put {
                kind: ISSUE.into(),
                id: "a".into(),
                resource: resource("board", "a0", "Draft", "open"),
                stamp: stamp("make", "i1"),
            },
        )
        .unwrap();
        here
    }

    fn draft_edit(
        edit: collab_types::store::wire::Edit,
        call: &str,
    ) -> collab_types::store::wire::Command {
        collab_types::store::wire::Command::Edit {
            kind: ISSUE.into(),
            id: "a".into(),
            stamp: stamp("edit", call),
            edits: vec![edit],
        }
    }

    fn observed_heads(here: &Store) -> Vec<String> {
        use collab_types::store::wire::{Command, Reply};
        use tilo_resource_store::wire::read;
        let observe = Command::ObserveRich {
            kind: ISSUE.into(),
            id: "a".into(),
        };
        assert!(read(here, &observe, &|_| false).is_none());

        let bytes = serde_json::to_vec(&observe).unwrap();
        let reply = read(here, &serde_json::from_slice(&bytes).unwrap(), &|_| true).unwrap();
        let Reply::ObservedRich { heads, .. } =
            serde_json::from_slice(&serde_json::to_vec(&reply).unwrap()).unwrap()
        else {
            panic!("missing observation")
        };
        heads
    }

    mod paragraph_history {
        use super::{Store, content_of, draft_edit, draft_issue_store, observed_heads, stamp};
        use collab_types::store::wire::Edit;
        use serde_json::{Value as Json, json};
        use tilo_resource_store::wire::write;

        fn block(text: &str) -> Json {
            json!({"kind":"paragraph","text":text,"marks":[]})
        }

        fn read(store: &Store) -> Json {
            content_of(store).unwrap()["body"]["blocks"].clone()
        }

        fn send(store: &mut Store, blocks: &Json, id: &str) {
            let edit = Edit::ObservedRich {
                field: "body".into(),
                value: json!({"blocks":blocks}),
                heads: observed_heads(store),
                gesture: false,
            };
            write(store, draft_edit(edit, id)).unwrap();
        }

        fn reverse(store: &mut Store, id: &str, call: &str) {
            let mut undo = stamp("edit", call);
            undo.undoes = Some(id.to_owned());
            assert!(!store.undo(id, &undo).unwrap().is_empty());
        }

        #[test]
        fn marks_and_links_are_changes_even_when_words_match() {
            let mut store = draft_issue_store();
            let plain = block("Pier");
            send(&mut store, &json!([plain]), "base");
            let unmarked = read(&store);
            assert!(unmarked[0].get("marks").is_none());
            for (name, value) in [("bold", json!(true)), ("link", json!("local:berth"))] {
                let mut marked = plain.clone();
                marked["marks"] = json!([{"name":name,"value":value,"start":0,"end":4}]);
                send(&mut store, &json!([marked]), name);
                assert_eq!(read(&store), json!([marked]));
                send(&mut store, &json!([plain]), &format!("clear-{name}"));
                assert_eq!(read(&store), unmarked);
            }
        }

        #[test]
        fn inserting_among_repeats_keeps_the_later_paragraph_across_undo_and_redo() {
            for at in [0, 1, 3, 4] {
                let mut store = draft_issue_store();
                let mut blocks = vec![block("Top"), block("Same"), block("Same"), block("End")];
                send(&mut store, &json!(blocks), "base");
                blocks.insert(at, block("Same"));
                send(&mut store, &json!(blocks), "insert");
                let edited = if at == 4 { 3 } else { 4 };
                blocks[edited] = block("Corrected");
                send(&mut store, &json!(blocks), "edit");
                let corrected = read(&store);
                let mut expected = corrected.clone();
                expected.as_array_mut().unwrap().remove(at);
                reverse(&mut store, "insert", "undo");
                assert_eq!(read(&store), expected);
                reverse(&mut store, "undo", "redo");
                assert_eq!(read(&store), corrected);
            }
        }

        #[test]
        fn deleting_the_middle_keeps_equal_neighbours_and_their_metadata() {
            let mut store = draft_issue_store();
            let mut first = block("Same");
            first["attrs"] = json!({"level":1});
            let mut last = block("Same");
            last["attrs"] = json!({"level":2});
            send(&mut store, &json!([first, block("Same"), last]), "base");
            let original = read(&store);
            send(&mut store, &json!([first, last]), "delete");
            last["attrs"]["level"] = json!(3);
            send(&mut store, &json!([first, last]), "level");
            let changed = read(&store);
            assert_eq!(changed[1]["attrs"]["level"], 3);
            reverse(&mut store, "delete", "undo");
            let mut expected = original;
            expected[2]["attrs"]["level"] = json!(3);
            assert_eq!(read(&store), expected);
            reverse(&mut store, "undo", "redo");
            assert_eq!(read(&store), changed);
        }

        #[test]
        fn ordinary_lists_keep_explicit_arrays_and_text_fields() {
            let mut store = draft_issue_store();
            for (id, value) in [
                ("base", json!([{"text":"Same","nested":{"label":"A"}}])),
                (
                    "empty",
                    json!([{"text":"Same","nested":{"label":"A"},"marks":[]}]),
                ),
                (
                    "other",
                    json!([{"text":"Same","nested":{"label":"B"},"marks":[]}]),
                ),
            ] {
                let edit = Edit::Merge {
                    field: "rows".into(),
                    texts: vec!["label".into()],
                    value: value.clone(),
                };
                write(&mut store, draft_edit(edit, id)).unwrap();
                assert_eq!(content_of(&store).unwrap()["rows"], value);
            }
        }
    }

    fn edit_body(store: &mut Store, id: &str, body: &str, call: &str) {
        use collab_types::store::wire::{Command, Edit};
        use tilo_resource_store::wire::write;
        write(
            store,
            Command::Edit {
                kind: ISSUE.into(),
                id: id.into(),
                stamp: stamp("edit", call),
                edits: vec![Edit::Set {
                    field: "body".into(),
                    value: serde_json::json!(body),
                }],
            },
        )
        .unwrap();
    }

    fn saved_issues(
        saved: &std::sync::Arc<std::sync::Mutex<BTreeMap<String, Vec<u8>>>>,
        loads: &std::sync::Arc<std::sync::atomic::AtomicUsize>,
    ) -> Store {
        let source = saved.clone();
        let reads = loads.clone();
        let mut here = Store::with_source(
            crate::WORKSPACE,
            Box::new(move |doc| {
                reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                source.lock().unwrap().get(doc).cloned()
            }),
        );
        here.declare(issues().schema().clone()).unwrap();
        for id in ["a", "b", "c"] {
            put(&mut here, id, resource("board", id, id, "open"));
        }
        edit_body(&mut here, "a", "Workshop", "i1");
        edit_body(&mut here, "b", "Garden", "i2");
        here
    }

    #[test]
    fn saved_content_survives_eviction_on_the_wire() {
        use collab_types::store::wire::{Command, Reply};
        use serde_json::json;
        use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
        use std::sync::{Arc, Mutex};
        use tilo_resource_store::wire::read_sourced;

        let saved = Arc::new(Mutex::new(BTreeMap::new()));
        let loads = Arc::new(AtomicUsize::new(0));
        let mut here = saved_issues(&saved, &loads);
        let one = Command::Content {
            kind: ISSUE.into(),
            id: "a".into(),
        };
        let rich = Command::ObserveRich {
            kind: ISSUE.into(),
            id: "a".into(),
        };
        let batch = Command::Contents {
            kind: ISSUE.into(),
            ids: vec!["b".into(), "a".into(), "c".into()],
        };
        let expected = json!({"body":"Workshop"});
        assert_eq!(content_of(&here), Some(expected.clone()));
        let heads = observed_heads(&here);
        assert!(!heads.is_empty());
        let doc = here.content_doc(ISSUE, "a").unwrap();
        let bytes = here.evict(&doc).unwrap();
        let resident = here.in_memory();
        let before = loads.load(Relaxed);
        assert_eq!(
            listed(&here, &Query::of(ISSUE, 10), &anyone),
            ["a", "b", "c"]
        );
        // The resident-only reader cannot distinguish this row from an unwritten one.
        assert!(content_of(&here).is_none());
        assert!(matches!(
            read_sourced(&mut here, &one, &|_| false),
            Ok(Some(Reply::Content(None)))
        ));
        assert!(
            read_sourced(&mut here, &rich, &|_| false)
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            read_sourced(&mut here, &batch, &|_| false),
            Ok(Some(Reply::Contents(values))) if values == [None, None, None]
        ));
        assert_eq!(loads.load(Relaxed), before);
        for command in [&one, &rich, &batch] {
            assert!(read_sourced(&mut here, command, &anyone).is_err());
        }
        saved.lock().unwrap().insert(doc.clone(), vec![0xff]);
        assert!(read_sourced(&mut here, &batch, &anyone).is_err());
        assert_eq!(here.in_memory(), resident);
        saved.lock().unwrap().insert(doc.clone(), bytes);
        let before = loads.load(Relaxed);
        // Even with the saved source available, the previous wire path still sees no body.
        assert!(content_of(&here).is_none());
        for _ in 0..16 {
            assert!(matches!(
                read_sourced(&mut here, &batch, &anyone),
                Ok(Some(Reply::Contents(values))) if values == [Some(json!({"body":"Garden"})), Some(expected.clone()), None]
            ));
            assert_eq!(here.in_memory(), resident);
        }
        assert_eq!(loads.load(Relaxed), before + 16);
        let Some(Reply::ObservedRich {
            content,
            heads: seen,
        }) = read_sourced(&mut here, &rich, &anyone).unwrap()
        else {
            panic!("missing observation");
        };
        assert_eq!(
            seen.into_iter().collect::<BTreeSet<_>>(),
            heads.iter().cloned().collect()
        );
        assert_eq!(content, Some(expected.clone()));
        assert!(
            matches!(read_sourced(&mut here, &one, &anyone), Ok(Some(Reply::Content(Some(value)))) if value == expected)
        );
        assert_eq!(here.in_memory(), resident);
        let empty = here.content_doc(ISSUE, "c").unwrap();
        assert!(here.document(&empty).is_none());
        here.content_document(ISSUE, "a").unwrap().unwrap();
        assert_eq!(content_of(&here), Some(expected));
        edit_body(&mut here, "a", "Workshop moved", "i3");
        assert!(matches!(
            read_sourced(&mut here, &one, &anyone),
            Ok(Some(Reply::Content(Some(value)))) if value == json!({"body":"Workshop moved"})
        ));
        let changed = here.evict(&doc).unwrap();
        // The previous saved bytes cannot answer a newer committed version.
        assert!(read_sourced(&mut here, &one, &anyone).is_err());
        assert!(here.document(&doc).is_none());
        saved.lock().unwrap().insert(doc, changed);
        assert!(
            matches!(read_sourced(&mut here, &one, &anyone), Ok(Some(Reply::Content(Some(value)))) if value == json!({"body":"Workshop moved"}))
        );
    }

    #[test]
    fn observed_rich_allows_only_fresh_deletion_after_a_remote_note() {
        use collab_types::store::wire::Edit;
        use serde_json::json;
        use tilo_resource_store::wire::write;

        let (mut here, mut there) = (issues(), issues());
        let made = here
            .put(
                ISSUE,
                "a",
                resource("board", "a0", "Draft", "open"),
                &stamp("make", "make"),
            )
            .unwrap();
        send(&made, &mut there);
        let first = json!({"kind":"paragraph","text":"Keep"});
        let second = json!({"kind":"paragraph","text":"Remove"});
        let edit = |heads, blocks, call| {
            draft_edit(
                Edit::ObservedRich {
                    field: "body".into(),
                    value: json!({"blocks":blocks}),
                    heads,
                    gesture: false,
                },
                call,
            )
        };
        let start = edit(observed_heads(&here), json!([first, second]), "start");
        send(&write(&mut here, start).unwrap(), &mut there);
        let stale = observed_heads(&here);
        let note = Edit::Set {
            field: "note".into(),
            value: json!("Remote"),
        };
        send(
            &write(&mut there, draft_edit(note, "note")).unwrap(),
            &mut here,
        );
        let fresh = observed_heads(&here);
        assert_ne!(fresh, stale);
        let before = content_of(&here).unwrap();
        assert_eq!(before["note"], "Remote");
        assert_eq!(before["body"]["blocks"], json!([first, second]));
        let Err(refused) = write(&mut here, edit(stale, json!([first]), "old")) else {
            panic!("stale deletion accepted");
        };
        assert!(refused.written.is_empty());
        assert_eq!(observed_heads(&here), fresh);
        assert_eq!(content_of(&here).unwrap(), before);
        let removed = write(&mut here, edit(fresh, json!([first]), "current")).unwrap();
        assert_eq!(removed.len(), 1);
        send(&removed, &mut there);
        let after = content_of(&here).unwrap();
        assert_eq!(after["body"]["blocks"], json!([first]));
        assert_eq!(after["note"], "Remote");
        assert_eq!(content_of(&there).unwrap(), after);
    }

    #[test]
    fn observed_rich_checks_the_transaction_start_and_rolls_back_a_late_refusal() {
        use collab_types::store::wire::{Command, Edit};
        use serde_json::json;
        use tilo_resource_store::wire::write;

        let mut here = draft_issue_store();
        let block = |text: &str| json!({"kind":"paragraph","text":text});
        let body = |heads: &[String], blocks: serde_json::Value| Edit::ObservedRich {
            field: "body".into(),
            heads: heads.to_vec(),
            value: json!({"blocks":blocks}),
            gesture: false,
        };
        let batch = |edits, call: &str| Command::Edit {
            kind: ISSUE.into(),
            id: "a".into(),
            edits,
            stamp: stamp("edit", call),
        };
        let initial = observed_heads(&here);
        let first = block("First");
        let second = block("Second");
        let seed = body(&initial, json!([first, second]));
        write(&mut here, draft_edit(seed, "seed")).unwrap();
        let stale = observed_heads(&here);
        let note = Edit::Set {
            field: "note".into(),
            value: json!("Keep this note"),
        };
        write(&mut here, draft_edit(note, "note")).unwrap();
        let fresh = observed_heads(&here);
        assert_ne!(fresh, stale);
        let before = content_of(&here).unwrap();
        let revised = block("Revised first");
        let change = || body(&fresh, json!([revised, second]));
        let refused = batch(vec![change(), body(&stale, json!([revised]))], "old");
        let Err(error) = write(&mut here, refused) else {
            panic!("a stale deletion followed an accepted edit");
        };
        assert!(error.written.is_empty());
        assert_eq!(observed_heads(&here), fresh);
        assert_eq!(content_of(&here).unwrap(), before);

        // Both full values describe one ordered action against the same observation.
        let accepted = batch(vec![change(), body(&fresh, json!([revised]))], "current");
        assert_eq!(write(&mut here, accepted).unwrap().len(), 1);
        let saved = content_of(&here).unwrap();
        assert_eq!(saved["body"]["blocks"], json!([revised]));
        assert_eq!(saved["note"], "Keep this note");
        assert_ne!(observed_heads(&here), fresh);
    }

    #[test]
    fn observed_rich_refuses_a_suffix_on_a_reused_unnamed_map() {
        use automerge::ReadDoc as _;
        use collab_types::store::wire::Edit;
        use serde_json::json;
        use tilo_resource_store::wire::write;

        let mut here = draft_issue_store();
        let send = |store: &mut Store, heads, text: &str, call| {
            let edit = Edit::ObservedRich {
                gesture: true,
                field: "body".into(),
                value: json!({"blocks":[{"kind":"paragraph","text":text}]}),
                heads,
            };
            let bytes = serde_json::to_vec(&draft_edit(edit, call)).unwrap();
            write(store, serde_json::from_slice(&bytes).unwrap())
        };
        let paragraph = |store: &mut Store| {
            let doc = store.content_document(ISSUE, "a").unwrap().unwrap();
            let (_, body) = doc.get(automerge::ROOT, "body").unwrap().unwrap();
            let (_, blocks) = doc.get(&body, "blocks").unwrap().unwrap();
            doc.get(&blocks, 0).unwrap().unwrap().1
        };
        send(&mut here, vec![], "Lake", "lake").unwrap();
        let old = observed_heads(&here);
        let anchor = paragraph(&mut here);
        send(&mut here, old.clone(), "Pier", "pond").unwrap();
        assert_eq!(paragraph(&mut here), anchor);
        let current = observed_heads(&here);
        let stale = send(&mut here, old, "Lake!", "stale");
        assert_eq!(
            content_of(&here).unwrap()["body"]["blocks"][0]["text"],
            "Pier"
        );
        assert!(stale.is_err());
        assert_eq!(observed_heads(&here), current);
        send(&mut here, current, "Pier!", "fresh").unwrap();
        assert_eq!(
            content_of(&here).unwrap()["body"]["blocks"][0]["text"],
            "Pier!"
        );
    }

    #[test]
    fn observed_rich_survives_serialization_and_checks_the_original_object() {
        use collab_types::store::wire::{Command, Edit};
        use serde_json::json;
        use tilo_resource_store::wire::write;
        let mut here = draft_issue_store();
        let block = |text: &str| json!({"kind":"paragraph","text":text});
        let send = |here: &mut Store, heads: Vec<String>, blocks: serde_json::Value, inv: &str| {
            let command = draft_edit(
                Edit::ObservedRich {
                    gesture: true,
                    field: "body".into(),
                    value: json!({"blocks":blocks}),
                    heads,
                },
                inv,
            );
            let bytes = serde_json::to_vec(&command).unwrap();
            assert!(String::from_utf8_lossy(&bytes).contains("EditRich/1"));
            write(here, serde_json::from_slice(&bytes).unwrap())
        };
        let heads = observed_heads;
        send(&mut here, vec![], json!([block("Lake")]), "i2").unwrap();
        let seen = heads(&here);
        send(
            &mut here,
            seen.clone(),
            json!([block("Lake"), block("Pier")]),
            "i3",
        )
        .unwrap();
        send(&mut here, seen.clone(), json!([block("Lake!")]), "i4").unwrap();
        let body = |s: &Store| content_of(s).unwrap()["body"]["blocks"].clone();
        assert_eq!(body(&here), json!([block("Lake!"), block("Pier")]));
        assert!(send(&mut here, seen, json!([]), "i5").is_err());
        assert_eq!(body(&here), json!([block("Lake!"), block("Pier")]));
        let invalid = vec!["ab".repeat(32)];
        assert!(send(&mut here, invalid, json!([block("Lost")]), "bad").is_err());
        write(
            &mut here,
            Command::Undo {
                invocation: "i4".into(),
                stamp: stamp("edit", "undo"),
            },
        )
        .unwrap();
        assert_eq!(body(&here), json!([block("Lake"), block("Pier")]));
        let prior = heads(&here);
        send(
            &mut here,
            prior.clone(),
            json!([block("Lake!"), block("Pier")]),
            "type",
        )
        .unwrap();
        send(
            &mut here,
            prior,
            json!([block("Lake"), block("New"), block("Pier")]),
            "insert",
        )
        .unwrap();
        assert_eq!(
            body(&here),
            json!([block("Lake!"), block("New"), block("Pier")])
        );
        let now = heads(&here);
        send(&mut here, now, json!([block("Same"), block("Same")]), "i6").unwrap();
        let old = heads(&here);
        send(&mut here, old.clone(), json!([block("Same")]), "i7").unwrap();
        let one = heads(&here);
        send(&mut here, one, json!([block("Same"), block("Same")]), "i8").unwrap();
        assert!(send(&mut here, old, json!([block("Same"), block("Lost")]), "i9").is_err());
        assert_eq!(body(&here), json!([block("Same"), block("Same")]));
        let both = heads(&here);
        send(
            &mut here,
            both.clone(),
            json!([block("Same"), block("Same!")]),
            "i10",
        )
        .unwrap();
        send(
            &mut here,
            both,
            json!([block("Same"), block("?Same")]),
            "i11",
        )
        .unwrap();
        assert_eq!(body(&here), json!([block("Same"), block("?Same!")]));
        let now = heads(&here);
        send(&mut here, now, json!([]), "i12").unwrap();
        assert_eq!(body(&here), json!([]));
    }

    #[test]
    fn a_rich_base_matches_reordered_marks_but_not_changed_anchors() {
        use collab_types::store::wire::Edit;
        use serde_json::json;
        use tilo_resource_store::wire::write;

        let mut here = draft_issue_store();
        let edit = |before, value, call| {
            draft_edit(
                Edit::Rich {
                    field: "body".into(),
                    texts: vec!["text".into()],
                    before,
                    value,
                    append_from: None,
                },
                call,
            )
        };
        let original = json!({"blocks":[{"kind":"paragraph","text":"Ship Tuesday","marks":[
            {"name":"comment","value":"first","start":0,"end":4},
            {"name":"comment","value":"second","start":5,"end":12}
        ]}]});
        write(&mut here, edit(None, original, "i2")).unwrap();
        let body = |s: &Store| content_of(s).unwrap()["body"].clone();
        let mut reversed = body(&here);
        reversed["blocks"][0]["marks"]
            .as_array_mut()
            .unwrap()
            .reverse();
        let mut wanted = reversed.clone();
        wanted["blocks"][0]["text"] = json!("Ship Tuesday.");
        let heads = observed_heads(&here);
        for key in ["start", "end", "name", "value"] {
            let mut stale = reversed.clone();
            stale["blocks"][0]["marks"][0][key] = match key {
                "start" => json!(1),
                "end" => json!(3),
                _ => json!("changed"),
            };
            assert!(write(&mut here, edit(Some(stale), wanted.clone(), "bad")).is_err());
        }
        let mut duplicate = reversed.clone();
        duplicate["blocks"][0]["marks"][0] = reversed["blocks"][0]["marks"][1].clone();
        assert!(write(&mut here, edit(Some(duplicate), wanted.clone(), "dup")).is_err());
        assert_eq!(observed_heads(&here), heads);
        write(&mut here, edit(Some(reversed.clone()), wanted, "i3")).unwrap();
        let saved = body(&here);
        assert_eq!(saved["blocks"][0]["text"], "Ship Tuesday.");
        assert!(
            write(
                &mut here,
                edit(Some(reversed), json!({"blocks":[]}), "stale")
            )
            .is_err()
        );
        assert_eq!(body(&here), saved);
    }

    #[test]
    fn repeated_links_in_text_order_match_the_same_grouped_ranges() {
        use collab_types::store::wire::Edit;
        use serde_json::json;
        use tilo_resource_store::wire::write;

        let mut here = draft_issue_store();
        let edit = |before, value, call| {
            draft_edit(
                Edit::Rich {
                    field: "body".into(),
                    texts: vec!["text".into()],
                    before,
                    value,
                    append_from: None,
                },
                call,
            )
        };
        let original = json!({"blocks":[{"kind":"paragraph","text":"A B A","marks":[
            {"name":"link","value":"Guide","start":0,"end":1},
            {"name":"link","value":"Index","start":2,"end":3},
            {"name":"link","value":"Guide","start":4,"end":5},
            {"name":"size","value":12,"start":0,"end":5}
        ]},{"kind":"paragraph","text":"Keep this row"}]});
        write(&mut here, edit(None, original.clone(), "i2")).unwrap();
        let mut wanted = original.clone();
        wanted["blocks"][0]["text"] = json!("A B A.");
        let heads = observed_heads(&here);
        for different in [json!("12"), json!(13), json!(12.5)] {
            let mut stale = original.clone();
            stale["blocks"][0]["marks"][3]["value"] = different;
            assert!(write(&mut here, edit(Some(stale), wanted.clone(), "numeric")).is_err());
        }
        let mut stale = original.clone();
        stale["blocks"][1]["text"] = json!("Earlier row");
        assert!(write(&mut here, edit(Some(stale), wanted.clone(), "row")).is_err());
        assert_eq!(observed_heads(&here), heads);
        write(&mut here, edit(Some(original), wanted.clone(), "i3")).unwrap();
        let mut saved = content_of(&here).unwrap()["body"].clone();
        saved["blocks"][0]["marks"]
            .as_array_mut()
            .unwrap()
            .sort_by_key(|m| (m["name"].as_str().unwrap().to_owned(), m["start"].as_u64()));
        assert_eq!(saved, wanted);
    }

    #[test]
    fn rich_edits_refuse_order_sensitive_marks_and_moved_children() {
        use collab_types::store::wire::Edit;
        use serde_json::json;
        use tilo_resource_store::wire::write;

        for (name, end, start) in [
            ("link", 4, 2),
            ("link", 2, 3), // Public links expose distinct targets in encounter order.
            ("color", 4, 2),
            ("embed", 5, 0),
            ("transclusion", 5, 0),
            ("comment", 4, 2),
            ("ins", 4, 2),
        ] {
            let mut here = draft_issue_store();
            let edit = |before, value, call| {
                draft_edit(
                    Edit::Rich {
                        field: "body".into(),
                        texts: vec!["text".into()],
                        before,
                        value,
                        append_from: None,
                    },
                    call,
                )
            };
            let original = json!({"blocks":[{"kind":"group","children":[
                {"kind":"paragraph","text":"Guide","marks":[
                    {"name":name,"value":"one","start":0,"end":end},
                    {"name":name,"value":"two","start":start,"end":5}
                ]},
                {"kind":"paragraph","text":"Guide"}
            ]}]});
            write(&mut here, edit(None, original, "init")).unwrap();
            let body = |s: &Store| content_of(s).unwrap()["body"].clone();
            let live = body(&here);
            let heads = observed_heads(&here);
            let mut changed = live.clone();
            let children = &mut changed["blocks"][0]["children"];
            let marks = children[0]["marks"].as_array_mut().unwrap();
            assert_eq!(marks.len(), 2);
            marks.reverse();
            let mut moved = live.clone();
            moved["blocks"][0]["children"]
                .as_array_mut()
                .unwrap()
                .reverse();
            for base in [changed, moved] {
                assert!(
                    write(&mut here, edit(Some(base), json!({"blocks":[]}), "replace")).is_err(),
                    "{name} {end} {start}"
                );
                assert_eq!(body(&here), live);
                assert_eq!(observed_heads(&here), heads);
            }
        }
    }

    #[test]
    fn concurrent_rich_writes_keep_appends_and_refuse_stale_replacements() {
        use collab_types::store::wire::Edit;
        use serde_json::json;
        use tilo_resource_store::wire::write;
        let plan = draft_edit;

        let paragraph = |words: &str| {
            json!({"kind":"paragraph", "text":words, "id":"anchor",
            "marks":[{"name":"bold","value":true,"start":0,"end":4}]})
        };
        let base = json!({"blocks":[paragraph("Lake")]});
        let append = |words: &str| Edit::Rich {
            texts: vec!["text".into()],
            field: "body".into(),
            before: Some(base.clone()),
            append_from: Some(1),
            value: json!({"blocks":[paragraph("Lake"),{"kind":"paragraph","text":words}]}),
        };
        for reverse in [false, true] {
            let mut here = draft_issue_store();
            write(
                &mut here,
                plan(
                    Edit::Rich {
                        texts: vec!["text".into()],
                        field: "body".into(),
                        before: None,
                        value: base.clone(),
                        append_from: None,
                    },
                    "i2",
                ),
            )
            .unwrap();
            let typing = plan(
                Edit::SpliceBlocks {
                    field: "body".into(),
                    total: 1,
                    start: 0,
                    before: vec!["Lake".to_owned()],
                    resolved: Some(collab_types::store::wire::ResolvedPassage {
                        blocks: vec![paragraph("Lake")],
                        revision: None,
                    }),
                    after: vec![paragraph("Lake 🌊")],
                },
                "i3",
            );
            if !reverse {
                write(&mut here, typing.clone()).unwrap();
            }
            let mut additions = [plan(append("Pier"), "i4"), plan(append("Ramps"), "i5")];
            if reverse {
                additions.reverse();
            }
            for change in additions {
                write(&mut here, change).unwrap();
            }
            if reverse {
                write(&mut here, typing).unwrap();
            }
            let paragraphs = content_of(&here).unwrap()["body"]["blocks"].clone();
            let (first, second) = if reverse {
                ("Ramps", "Pier")
            } else {
                ("Pier", "Ramps")
            };
            assert_eq!(
                paragraphs,
                json!([paragraph("Lake 🌊"),
                {"kind":"paragraph","text":first},{"kind":"paragraph","text":second}])
            );
            let replace = Edit::Rich {
                texts: vec!["text".into()],
                field: "body".into(),
                before: Some(base.clone()),
                append_from: None,
                value: json!({"blocks":[paragraph("Pond")]}),
            };
            let error = write(&mut here, plan(replace, "i6")).unwrap_err();
            assert!(error.to_string().contains("Read it again"));
            assert_eq!(content_of(&here).unwrap()["body"]["blocks"], paragraphs);

            // Same position and words, but the original paragraph is gone.
            let mut other = paragraph("Lake 🌊");
            other["id"] = json!("previous-paragraph");
            let stale = Edit::SpliceBlocks {
                field: "body".into(),
                total: 3,
                start: 0,
                before: vec!["Lake 🌊".to_owned()],
                resolved: Some(collab_types::store::wire::ResolvedPassage {
                    blocks: vec![other],
                    revision: None,
                }),
                after: vec![paragraph("Lake overwritten")],
            };
            assert!(write(&mut here, plan(stale, "i7")).is_err());
            assert_eq!(content_of(&here).unwrap()["body"]["blocks"], paragraphs);
        }
    }

    #[test]
    fn a_heading_cannot_silently_disappear_when_rebased_over_typing() {
        use collab_types::store::wire::{Edit, ResolvedPassage};
        use serde_json::json;
        use tilo_resource_store::wire::write;
        let mut here = draft_issue_store();
        let live = json!([{"kind":"paragraph","text":"Lake 🌊","id":"anchor"}]);
        let put = Edit::Merge {
            field: "body".into(),
            texts: vec!["text".into()],
            value: json!({"blocks":live}),
        };
        write(&mut here, draft_edit(put, "i2")).unwrap();
        let heading = Edit::SpliceBlocks {
            field: "body".into(),
            total: 1,
            start: 0,
            before: vec!["Lake".to_owned()],
            resolved: Some(ResolvedPassage {
                blocks: vec![json!({"kind":"paragraph","text":"Lake","id":"anchor"})],
                revision: None,
            }),
            after: vec![json!({"kind":"heading","attrs":{"level":1},"text":"Lake","id":"anchor"})],
        };
        assert!(write(&mut here, draft_edit(heading, "i3")).is_err());
        assert_eq!(content_of(&here).unwrap()["body"]["blocks"], live);
    }

    #[test]
    fn a_passage_cannot_take_another_id_or_follow_an_identical_new_paragraph() {
        use collab_types::store::wire::{Edit, ResolvedPassage};
        use serde_json::json;
        use tilo_resource_store::wire::write;
        let plan = draft_edit;
        let mut here = draft_issue_store();
        let line = json!({"kind":"paragraph","text":"Same","id":""});
        let put = |blocks| Edit::Merge {
            field: "body".into(),
            texts: vec!["text".into()],
            value: json!({"blocks":blocks}),
        };
        let pair = json!([line, line]);
        let first = write(&mut here, plan(put(pair.clone()), "i2")).unwrap();
        let gesture = |revision: String, id: &str| Edit::SpliceBlocks {
            field: "body".into(),
            start: 1,
            total: 2,
            before: vec!["Same".into()],
            after: vec![json!({"kind":"paragraph","text":"Changed","id":id})],
            resolved: Some(ResolvedPassage {
                blocks: vec![line.clone()],
                revision: Some(revision),
            }),
        };
        let old = first.last().unwrap().change.hash().to_string();
        assert!(write(&mut here, plan(gesture(old.clone(), "foreign"), "i3")).is_err());
        write(&mut here, plan(put(json!([line])), "i4")).unwrap();
        let new = write(&mut here, plan(put(pair.clone()), "i5")).unwrap();
        assert!(write(&mut here, plan(gesture(old, ""), "i6")).is_err());
        assert_eq!(content_of(&here).unwrap()["body"]["blocks"], pair);
        let current = new.last().unwrap().change.hash().to_string();
        write(&mut here, plan(gesture(current, ""), "i7")).unwrap();
        assert_eq!(
            content_of(&here).unwrap()["body"]["blocks"][1]["text"],
            "Changed"
        );
    }

    #[test]
    fn local_rich_guards_leave_the_wire_encoding_unchanged() {
        use collab_types::store::wire::{Edit, MAX_WIRE_BYTES, ResolvedPassage};
        use serde_json::json;
        let body = json!({"blocks":[{"text":"a".repeat(2_100_000)}]});
        let rich = Edit::Rich {
            field: "body".into(),
            value: body.clone(),
            texts: vec!["text".into()],
            before: Some(body.clone()),
            append_from: None,
        };
        let original = Edit::Merge {
            field: "body".into(),
            value: body,
            texts: vec!["text".into()],
        };
        let bytes = serde_json::to_vec(&rich).unwrap();
        assert!(bytes.len() < MAX_WIRE_BYTES);
        assert_eq!(bytes, serde_json::to_vec(&original).unwrap());
        assert!(matches!(
            serde_json::from_slice::<Edit>(&bytes),
            Ok(Edit::Merge { .. })
        ));
        let splice = Edit::SpliceBlocks {
            field: "body".into(),
            total: 1,
            start: 0,
            before: vec!["A".into()],
            after: vec![json!({"text":"AB"})],
            resolved: Some(ResolvedPassage {
                blocks: vec![json!({"text":"A"})],
                revision: Some("local".into()),
            }),
        };
        let old = json!({"SpliceBlocks":{"field":"body","total":1,"start":0,"before":["A"],"after":[{"text":"AB"}]}});
        assert_eq!(serde_json::to_value(splice).unwrap(), old);
        assert!(matches!(
            serde_json::from_value::<Edit>(old),
            Ok(Edit::SpliceBlocks { resolved: None, .. })
        ));
    }

    #[test]
    fn two_plans_on_one_store_rebase_in_either_order_and_refuse_overlap() {
        use collab_types::store::wire::{Command, Edit};
        use serde_json::json;
        use tilo_resource_store::wire::write;

        let paragraph = |words: &str, start: usize| {
            json!({
                "kind":"paragraph","text":words,
                "marks":[{"name":"bold","value":true,"start":start,"end":start+4}]
            })
        };
        let edit = |before: &str, after, invocation: &str| Command::Edit {
            kind: ISSUE.to_owned(),
            id: "a".to_owned(),
            stamp: stamp("edit", invocation),
            edits: vec![Edit::SpliceBlocks {
                field: "body".to_owned(),
                total: 1,
                start: 0,
                before: vec![before.to_owned()],
                resolved: None,
                after: vec![after],
            }],
        };
        for reverse in [false, true] {
            let mut here = issues();
            write(
                &mut here,
                Command::Put {
                    kind: ISSUE.to_owned(),
                    id: "a".to_owned(),
                    resource: resource("board", "a0", "Draft", "open"),
                    stamp: stamp("make", "i1"),
                },
            )
            .unwrap();
            write(
                &mut here,
                Command::Edit {
                    kind: ISSUE.to_owned(),
                    id: "a".to_owned(),
                    stamp: stamp("edit", "i2"),
                    edits: vec![Edit::Merge {
                        field: "body".to_owned(),
                        texts: vec!["text".to_owned()],
                        value: json!({"blocks":[paragraph("Lake",0)]}),
                    }],
                },
            )
            .unwrap();
            let mut plans = [
                edit("Lake", paragraph("Blue Lake", 5), "i3"),
                edit("Lake", paragraph("Lake shore", 0), "i4"),
            ];
            if reverse {
                plans.reverse();
            }
            for plan in plans {
                write(&mut here, plan).unwrap();
            }
            assert_eq!(
                content_of(&here).unwrap()["body"]["blocks"][0],
                paragraph("Blue Lake shore", 5)
            );
            write(
                &mut here,
                edit("Blue Lake shore", paragraph("Blue Pond shore", 5), "i5"),
            )
            .unwrap();
            assert!(
                write(
                    &mut here,
                    edit("Blue Lake shore", paragraph("Blue Hill shore", 5), "i6")
                )
                .is_err()
            );
            assert_eq!(
                content_of(&here).unwrap()["body"]["blocks"][0],
                paragraph("Blue Pond shore", 5)
            );

            // Two stale plans insert at the same marked edge. Neither edit may disappear.
            let mut prefixes = [
                edit("Blue Pond shore", paragraph("Blue 🌲Pond shore", 6), "i7"),
                edit("Blue Pond shore", paragraph("Blue APond shore", 6), "i8"),
            ];
            if reverse {
                prefixes.reverse();
            }
            for plan in prefixes {
                write(&mut here, plan).unwrap();
            }
            let block = &content_of(&here).unwrap()["body"]["blocks"][0];
            assert!(
                block == &paragraph("Blue 🌲APond shore", 7)
                    || block == &paragraph("Blue A🌲Pond shore", 7),
                "{block}"
            );
        }
    }

    /// Two copies of a note made with a counter at zero and a rich body, each counting once and
    /// typing in the body's one paragraph before either hears of the other: once they sync, both
    /// read both counts and both people's words.
    #[test]
    fn concurrent_counts_and_body_edits_on_two_copies_converge() {
        use collab_types::store::wire::{Command, Edit};
        use serde_json::json;
        use tilo_resource_store::wire::write;

        // A rich body as the store is handed it: its paragraphs, each with its words.
        let body =
            |words: &str| json!({"blocks": [{"id": "", "kind": "paragraph", "text": words}]});
        let edits = |count: i64, words: &str| {
            vec![
                Edit::Add {
                    field: "votes".to_owned(),
                    by: count,
                },
                Edit::Merge {
                    field: "body".to_owned(),
                    value: body(words),
                    texts: vec!["text".to_owned()],
                },
            ]
        };
        let edit = |store: &mut Store, edits: Vec<Edit>, invocation: &str| {
            write(
                store,
                Command::Edit {
                    kind: ISSUE.to_owned(),
                    id: "a".to_owned(),
                    edits,
                    stamp: stamp("edit", invocation),
                },
            )
            .unwrap()
        };
        let mut here = issues();
        let mut there = issues();
        let made = write(
            &mut here,
            Command::Put {
                kind: ISSUE.to_owned(),
                id: "a".to_owned(),
                resource: resource("board", "a0", "Draft", "open"),
                stamp: stamp("make", "i1"),
            },
        )
        .unwrap();
        send(&made, &mut there);
        let started = edit(&mut here, edits(0, "Hello"), "i2");
        send(&started, &mut there);
        assert_eq!(
            content_of(&there),
            Some(json!({"votes": 0, "body": body("Hello")}))
        );

        let mine = edit(&mut here, edits(1, "Hello world"), "i3");
        let theirs = edit(&mut there, edits(1, "Big Hello"), "i4");
        send(&theirs, &mut here);
        send(&mine, &mut there);
        assert_eq!(
            content_of(&here),
            Some(json!({"votes": 2, "body": body("Big Hello world")})),
            "both counts and both people's words stay"
        );
        assert_eq!(
            content_of(&here),
            content_of(&there),
            "both copies read alike"
        );
    }

    /// Marks written beside a paragraph's words are marks on the words: one made while someone
    /// types before it stays on its words, and two made at once on overlapping words both stay.
    #[test]
    fn marks_stay_on_their_words_on_two_copies() {
        use collab_types::store::wire::{Command, Edit};
        use serde_json::{Value as Json, json};
        use tilo_resource_store::wire::write;

        // A paragraph, and its marks when it has any.
        let body = |words: &str, marks: Json| {
            let mut paragraph = json!({"kind": "paragraph", "text": words});
            if marks != json!([]) {
                paragraph["marks"] = marks;
            }
            json!({"blocks": [paragraph]})
        };
        let mark = |start: usize, end: usize, name: &str| json!({"start": start, "end": end, "name": name, "value": true});
        let edit = |store: &mut Store, value: Json, invocation: &str| {
            write(
                store,
                Command::Edit {
                    kind: ISSUE.to_owned(),
                    id: "a".to_owned(),
                    edits: vec![Edit::Merge {
                        field: "body".to_owned(),
                        value,
                        texts: vec!["text".to_owned()],
                    }],
                    stamp: stamp("edit", invocation),
                },
            )
            .unwrap()
        };
        let copies = || {
            let mut here = issues();
            let mut there = issues();
            let made = write(
                &mut here,
                Command::Put {
                    kind: ISSUE.to_owned(),
                    id: "a".to_owned(),
                    resource: resource("board", "a0", "Draft", "open"),
                    stamp: stamp("make", "i1"),
                },
            )
            .unwrap();
            send(&made, &mut there);
            let started = edit(&mut here, body("Hello world", json!([])), "i2");
            send(&started, &mut there);
            (here, there)
        };

        let (mut here, mut there) = copies();
        let mine = edit(&mut here, body("Big Hello world", json!([])), "i3");
        let theirs = edit(
            &mut there,
            body("Hello world", json!([mark(6, 11, "strong")])),
            "i4",
        );
        send(&theirs, &mut here);
        send(&mine, &mut there);
        let moved = body("Big Hello world", json!([mark(10, 15, "strong")]));
        assert_eq!(
            content_of(&here),
            Some(json!({"body": moved})),
            "the bold moved with its word"
        );
        assert_eq!(content_of(&here), content_of(&there));

        let (mut here, mut there) = copies();
        let mine = edit(
            &mut here,
            body("Hello world", json!([mark(0, 8, "strong")])),
            "i3",
        );
        let theirs = edit(
            &mut there,
            body("Hello world", json!([mark(3, 11, "em")])),
            "i4",
        );
        send(&theirs, &mut here);
        send(&mine, &mut there);
        let marks = |store: &Store| {
            let mut marks = content_of(store).unwrap()["body"]["blocks"][0]["marks"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            marks.sort_by_key(|mark| mark["name"].as_str().map(str::to_owned));
            marks
        };
        assert_eq!(
            marks(&here),
            [mark(3, 11, "em"), mark(0, 8, "strong")],
            "both marks stay"
        );
        assert_eq!(marks(&here), marks(&there));
    }

    /// A writer merging twice in a row while another copy's change arrives between the two, to
    /// the same field or to another one, and with its first merge undone between them or not:
    /// its second merge, made on what it reads then, keeps the other copy's change, and both
    /// copies read alike once each has the other's.
    #[test]
    fn a_merge_after_a_received_change_or_an_undo_keeps_both_sides() {
        use collab_types::store::wire::{Command, Edit};
        use serde_json::{Value as Json, json};
        use tilo_resource_store::wire::write;

        let paragraph = |words: &str, bold: usize| {
            json!({"blocks": [{"kind": "paragraph", "text": words, "marks": [
                {"start": bold, "end": bold + 5, "name": "strong", "value": true},
            ]}]})
        };
        let merge = |store: &mut Store, field: &str, value: Json, invocation: &str| {
            write(
                store,
                Command::Edit {
                    kind: ISSUE.to_owned(),
                    id: "a".to_owned(),
                    edits: vec![Edit::Merge {
                        field: field.to_owned(),
                        value,
                        texts: vec!["text".to_owned()],
                    }],
                    stamp: stamp("edit", invocation),
                },
            )
            .unwrap()
        };
        for same_field in [true, false] {
            for undone in [false, true] {
                let case = format!("same field: {same_field}, undone: {undone}");
                let mut here = issues();
                let mut there = issues();
                let made = write(
                    &mut here,
                    Command::Put {
                        kind: ISSUE.to_owned(),
                        id: "a".to_owned(),
                        resource: resource("board", "a0", "Draft", "open"),
                        stamp: stamp("make", "i1"),
                    },
                )
                .unwrap();
                send(&made, &mut there);
                let started = merge(&mut here, "body", paragraph("Hello world", 6), "i2");
                send(&started, &mut there);

                let mut mine = merge(&mut here, "body", paragraph("Hello world!", 6), "i3");
                let theirs = if same_field {
                    merge(&mut there, "body", paragraph("Big Hello world", 10), "i4")
                } else {
                    merge(&mut there, "summary", json!({"text": "Notes"}), "i4")
                };
                send(&theirs, &mut here);
                if undone {
                    mine.extend(
                        write(
                            &mut here,
                            Command::Undo {
                                invocation: "i3".to_owned(),
                                stamp: Stamp {
                                    undoes: Some("i3".to_owned()),
                                    ..stamp("edit", "i5")
                                },
                            },
                        )
                        .unwrap(),
                    );
                }
                // The writer types on at the end of what it reads now.
                let mut read = content_of(&here).unwrap()["body"].clone();
                let words = format!("{} again", read["blocks"][0]["text"].as_str().unwrap());
                read["blocks"][0]["text"] = json!(words);
                mine.extend(merge(&mut here, "body", read, "i6"));
                send(&mine, &mut there);

                let words = format!(
                    "{}Hello world{} again",
                    if same_field { "Big " } else { "" },
                    if undone { "" } else { "!" },
                );
                let mut expected =
                    json!({"body": paragraph(&words, if same_field { 10 } else { 6 })});
                if !same_field {
                    expected["summary"] = json!({"text": "Notes"});
                }
                assert_eq!(content_of(&here), Some(expected), "{case}");
                assert_eq!(content_of(&there), content_of(&here), "{case}");
            }
        }
    }

    #[test]
    fn the_contents_of_several_resources_read_as_one_are_each_as_read_alone() {
        use collab_types::store::wire::{Command, Reply};
        use tilo_resource_store::wire::read;
        let (here, _) = edited_on_two_devices();
        let contents = |may_read: &dyn Fn(&str) -> bool| match read(
            &here,
            &Command::Contents {
                kind: ISSUE.to_owned(),
                ids: vec![
                    "a".to_owned(),
                    "nothing by this id".to_owned(),
                    "a".to_owned(),
                ],
            },
            may_read,
        ) {
            Some(Reply::Contents(contents)) => contents,
            other => panic!("contents are read: {other:?}"),
        };
        let alone = content_of(&here);
        assert!(alone.is_some(), "the issue holds content");
        assert_eq!(contents(&|_| true), [alone.clone(), None, alone]);
        assert_eq!(
            contents(&|_| false),
            [None, None, None],
            "content is read only by whom the resource's readers admit"
        );
    }

    #[test]
    fn a_page_of_some_fields_holds_those_of_each_resource_the_whole_page_holds() {
        use collab_types::store::Query;
        use collab_types::store::wire::{Command, Reply};
        use tilo_resource_store::wire::read;
        let (here, _) = edited_on_two_devices();
        let page = |command: &Command| match read(&here, command, &|_| true) {
            Some(Reply::Page(page)) => page,
            other => panic!("a page is read: {other:?}"),
        };
        let query = Query::of(ISSUE, 10);
        let whole = page(&Command::Query(query.clone()));
        let name = whole
            .resources
            .first()
            .and_then(|(_, resource)| resource.fields.keys().next().cloned())
            .expect("an issue holds an indexed field");
        let some = page(&Command::Fields {
            query,
            fields: vec![name.clone(), "no field by this name".to_owned()],
        });
        assert_eq!(
            some.ids().collect::<Vec<_>>(),
            whole.ids().collect::<Vec<_>>()
        );
        for ((_, part), (_, all)) in some.resources.iter().zip(&whole.resources) {
            assert_eq!(part.fields.keys().collect::<Vec<_>>(), [&name]);
            assert_eq!(part.fields.get(&name), all.fields.get(&name));
            assert_eq!(part.parent, all.parent);
        }
    }

    #[test]
    fn reloading_content_lists_each_change_once_in_either_merge_order() {
        let (left, right) = edited_on_two_devices();
        for source in [&left, &right] {
            let expected = source.versions(ISSUE, "a");
            // The same creation stamp describes two distinct changes. Both survive.
            assert_eq!(expected.len(), 4);
            assert_eq!(
                expected
                    .iter()
                    .filter(|v| v.stamp.as_ref().is_some_and(|s| s.invocation == "i1"))
                    .count(),
                2
            );
            let docs: Vec<_> = source.index().documents().collect();
            assert_eq!(docs.len(), 2);
            for order in [docs.clone(), docs.iter().copied().rev().collect()] {
                let mut cold = issues();
                let replica = tilo_resource_store::LocalPort::in_memory();
                for first in [true, false] {
                    for doc in &order {
                        let bytes = source.document(doc).unwrap().save();
                        assert_eq!(replica.merge(doc, &bytes).unwrap(), first);
                        cold.load(doc, &bytes).unwrap();
                        assert!(
                            replica
                                .heads(doc)
                                .eq(&cold.document(doc).unwrap().get_heads())
                        );
                    }
                    let heads = || {
                        docs.iter()
                            .map(|doc| cold.document(doc).unwrap().get_heads())
                            .collect::<Vec<_>>()
                    };
                    let before = heads();
                    let actual = cold.versions(ISSUE, "a");
                    assert!(actual.iter().all(|v| expected.contains(v)));
                    assert_eq!(actual.len(), expected.len());
                    assert!(
                        expected
                            .iter()
                            .all(|v| actual.iter().filter(|other| *other == v).count() == 1)
                    );
                    assert!(cold.versions(ISSUE, "a").eq(&actual));
                    assert!(content_of(&cold).eq(&content_of(source)));
                    assert!(heads().eq(&before));
                }
            }
        }
    }

    #[test]
    fn reopening_moved_content_keeps_each_earlier_and_live_change_once() {
        use automerge::transaction::Transactable as _;
        let mut source = issues();
        let mut writes = put(&mut source, "a", resource("board", "a0", "Draft", "open"));
        let edit = |store: &mut Store, step: &str| {
            store
                .edit_content(ISSUE, "a", &stamp("edit", step), |tx, root| {
                    tx.put(root, "body", step)?;
                    Ok(())
                })
                .unwrap()
                .1
                .unwrap()
        };
        writes.push(edit(&mut source, "first"));
        writes.extend(put(
            &mut source,
            "a",
            read_by("ada-only", "board", "a0", "Draft", "open"),
        ));
        writes.push(edit(&mut source, "second"));
        let content: Vec<_> = writes
            .iter()
            .filter(|w| content_resource(&w.doc).is_some())
            .collect();
        assert_eq!(content.len(), 4);
        let docs: BTreeSet<_> = writes.iter().map(|w| &w.doc).collect();
        for reverse in [false, true] {
            let mut cold = issues();
            let mut order: Vec<_> = docs.iter().copied().collect();
            if reverse {
                order.reverse();
            }
            for doc in order {
                cold.load(doc, &source.document(doc).unwrap().save())
                    .unwrap();
            }
            let versions = cold.versions(ISSUE, "a");
            for write in &content {
                assert_eq!(
                    versions
                        .iter()
                        .filter(|v| v.content && v.change == write.change.hash().to_string())
                        .count(),
                    1
                );
            }
            assert!(content_of(&cold).eq(&content_of(&source)));
        }
    }
    #[test]
    fn an_apps_commands_write_content_as_one_and_read_back_its_versions() {
        use collab_types::history::{Version, VersionKind};
        use collab_types::store::wire::{Command, Reply};
        use serde_json::json;
        use tilo_resource_store::wire::read;

        let all = |_: &str| true;
        let (here, there) = edited_on_two_devices();
        let content = content_of;
        assert_eq!(
            content(&here),
            Some(json!({"body": "Oh, Hello world", "votes": 3, "meta": {"tags": ["a", "b"]}}))
        );
        assert_eq!(content(&here), content(&there));
        assert!(
            matches!(
                read(
                    &here,
                    &Command::Content {
                        kind: ISSUE.to_owned(),
                        id: "a".to_owned()
                    },
                    &|_| false
                ),
                Some(Reply::Content(None))
            ),
            "content is read only by whom the resource's readers admit"
        );

        let versions = match read(
            &here,
            &Command::Versions {
                kind: ISSUE.to_owned(),
                id: "a".to_owned(),
            },
            &all,
        ) {
            Some(Reply::Versions(versions)) => versions,
            other => panic!("versions are read: {other:?}"),
        };
        let invocations: Vec<(&str, VersionKind)> = versions
            .iter()
            .map(|version: &Version| {
                (
                    version
                        .stamp
                        .as_ref()
                        .map_or("", |stamp| stamp.invocation.as_str()),
                    version.kind,
                )
            })
            .collect();
        assert_eq!(invocations.first(), Some(&("i1", VersionKind::Made)));
        assert!(
            invocations
                .iter()
                .any(|(invocation, _)| *invocation == "i2")
        );
        assert!(
            invocations
                .iter()
                .any(|(invocation, _)| *invocation == "i3")
        );
    }

    /// A step of a resource's history reads as it stood just before the step and just after:
    /// another device's edit made at the same time is in neither.
    #[test]
    fn a_resource_reads_as_it_stood_before_and_after_a_change() {
        use collab_types::store::wire::{Command, Reply};
        use serde_json::json;
        use tilo_resource_store::wire::read;

        let all = |_: &str| true;
        let (here, _) = edited_on_two_devices();
        let Some(Reply::Versions(versions)) = read(
            &here,
            &Command::Versions {
                kind: ISSUE.to_owned(),
                id: "a".to_owned(),
            },
            &all,
        ) else {
            panic!("versions are read");
        };
        let theirs = versions
            .iter()
            .find(|version| {
                version.content
                    && version
                        .stamp
                        .as_ref()
                        .is_some_and(|stamp| stamp.invocation == "i3")
            })
            .expect("the other device's edit is a version");
        let at = |after: bool, may_read: &dyn Fn(&str) -> bool| match read(
            &here,
            &Command::At {
                kind: ISSUE.to_owned(),
                id: "a".to_owned(),
                change: theirs.change.clone(),
                after,
            },
            may_read,
        ) {
            Some(Reply::At(at)) => at,
            other => panic!("the resource is read at the change: {other:?}"),
        };
        let body = |after: bool| {
            at(after, &all)
                .and_then(|(_, content)| content)
                .and_then(|content| content.get("body").cloned())
        };
        assert_eq!(body(false), Some(json!("Hello")));
        assert_eq!(body(true), Some(json!("Hello world")));
        assert!(
            at(true, &|_| false).is_none(),
            "only whom the resource's readers admit reads it at a change"
        );
    }

    #[test]
    fn an_apps_undo_takes_back_only_its_own_characters_and_redo_puts_them_back() {
        use collab_types::store::wire::Command;
        use serde_json::json;
        use tilo_resource_store::wire::write;

        let (mut here, _) = edited_on_two_devices();
        let content = content_of;
        // Redo is the undo of an undo.
        let undo = Stamp {
            undoes: Some("i2".to_owned()),
            ..stamp("edit", "i4")
        };
        write(
            &mut here,
            Command::Undo {
                invocation: "i2".to_owned(),
                stamp: undo,
            },
        )
        .unwrap();
        assert_eq!(content(&here).unwrap()["body"], json!("Hello world"));
        write(
            &mut here,
            Command::Undo {
                invocation: "i4".to_owned(),
                stamp: stamp("edit", "i5"),
            },
        )
        .unwrap();
        assert_eq!(content(&here).unwrap()["body"], json!("Oh, Hello world"));
        assert!(
            write(
                &mut here,
                Command::Count {
                    kind: ISSUE.to_owned(),
                    filters: Vec::new()
                }
            )
            .is_err(),
            "a read is no write"
        );
    }

    /// `write` is stamped as `undo`, and says which changes of its document it took back: each
    /// one of the invocation `invocation`.
    /// Asserts `write` is stamped as `undo`, which history reads as an undo of the one invocation
    /// `invocation` and its verb `verb`.
    fn takes_back(write: &Written, undo: &Stamp, invocation: &str, verb: &str) {
        let stamp = Stamp::of(&write.change).expect("the undo is stamped");
        assert_eq!(&stamp, undo);
        let Some(tilo_actions::Did::History(step)) = stamp.action_context().what else {
            panic!("the undo is a step through history: {stamp:?}");
        };
        assert_eq!(step.op, tilo_actions::HistoryOp::Undo);
        assert_eq!(step.undoes.as_deref(), Some(invocation));
        assert_eq!(step.verb, verb);
    }

    #[test]
    fn undo_takes_back_one_invocation_in_every_document_and_nothing_after_it() {
        use automerge::ReadDoc as _;
        use automerge::transaction::Transactable as _;

        let person = "09".repeat(32);
        let stamp = |verb: &str, id: &str| Stamp {
            invoker: person.clone(),
            ..stamp(verb, id)
        };
        let all = |_: &str| true;
        let mut store = issues();
        store
            .put(
                ISSUE,
                "a",
                resource("board", "a0", "Draft", "open"),
                &stamp("make", "i1"),
            )
            .unwrap();
        let ((), _) = store
            .edit_content(ISSUE, "a", &stamp("make", "i1"), |tx, root| {
                tx.put(root, "note", "first")
            })
            .unwrap();
        // One invocation: a field of `a`, a new resource `b`, and `a`'s content.
        let renamed = stamp("rename", "i2");
        store
            .put(
                ISSUE,
                "a",
                resource("board", "a0", "Final", "open"),
                &renamed,
            )
            .unwrap();
        store
            .put(
                ISSUE,
                "b",
                resource("board", "a1", "Split off", "open"),
                &renamed,
            )
            .unwrap();
        let ((), _) = store
            .edit_content(ISSUE, "a", &renamed, |tx, root| {
                tx.put(root, "note", "second")
            })
            .unwrap();
        // A later invocation changes another field of `a`.
        store
            .put(
                ISSUE,
                "a",
                resource("board", "a0", "Final", "done"),
                &stamp("close", "i3"),
            )
            .unwrap();

        // A second view keeps the same document while the window checks Undo.
        let before = store.content_shared(ISSUE, "a").unwrap().unwrap();
        let (steps, _) = store.steps(3, &person, &[ISSUE.to_owned()]);
        assert!(steps.iter().any(|id| id == "i2"));
        assert!(std::sync::Arc::ptr_eq(
            &before,
            &store.content_shared(ISSUE, "a").unwrap().unwrap()
        ));

        let undo = Stamp {
            undoes: Some("i2".to_owned()),
            ..stamp("rename", "i4")
        };
        let written = store.undo("i2", &undo).unwrap();
        // One change in each document the invocation changed: the board's and `a`'s content.
        let mut documents: Vec<&str> = written.iter().map(|write| write.doc.as_str()).collect();
        documents.sort_unstable();
        documents.dedup();
        assert_eq!(documents.len(), 2, "{documents:?}");
        let a = store.get(ISSUE, "a", &all).unwrap();
        assert_eq!(a.fields["title"], Cell::One("Draft".into()));
        assert_eq!(
            a.fields["state"],
            Cell::One("done".into()),
            "the later change stays"
        );
        assert!(store.get(ISSUE, "b", &all).is_none());
        let (doc, root) = store.content(ISSUE, "a").unwrap().unwrap();
        let note = doc.get(&root, "note").unwrap().unwrap().0.to_string();
        assert_eq!(
            before.get(&root, "note").unwrap().unwrap().0.to_string(),
            "\"second\""
        );
        assert_eq!(note, "\"first\"");
        // Each is stamped as the undo, one invocation per change.
        for write in &written {
            takes_back(write, &undo, "i2", "rename");
        }

        // Undoing the undo takes the rename back again.
        store.undo("i4", &stamp("rename", "i5")).unwrap();
        assert_eq!(
            store.get(ISSUE, "a", &all).unwrap().fields["title"],
            Cell::One("Final".into())
        );
        assert!(store.get(ISSUE, "b", &all).is_some());
    }

    /// A step through history is judged by whose step it takes back: the store tells the check
    /// who made the invocation an undo moves, as the document holds it, wherever the undo was
    /// written.
    #[test]
    fn an_undo_is_judged_by_who_made_the_step_it_takes_back() {
        let mut here = issues();
        let mut there = issues();
        let made = here
            .put(
                ISSUE,
                "a",
                resource("board", "a0", "Draft", "open"),
                &stamp("make", "i1"),
            )
            .unwrap();
        assert!(deliver(&made, &mut there, &|_: &Proposal<'_>| true).is_empty());
        let undo = Stamp {
            invoker: "bo".to_owned(),
            undoes: Some("i1".to_owned()),
            ..stamp("make", "i2")
        };
        let undone = here.undo("i1", &undo).unwrap();
        let asked = std::cell::RefCell::new(Vec::new());
        let refused = deliver(&undone, &mut there, &|proposal: &Proposal<'_>| {
            asked.borrow_mut().push(proposal.taken_back.clone());
            false
        });
        assert_eq!(
            refused.len(),
            undone.len(),
            "the check that refuses it decides it"
        );
        assert_eq!(
            asked.into_inner(),
            vec![
                tilo_resource_store::TakenBack::Step(Some(tilo_actions::Acting::person("ada")));
                undone.len()
            ],
            "each change of the undo names Ada's step"
        );
    }

    #[test]
    fn checking_and_abandoning_a_batch_leaves_live_versions_in_place() {
        use collab_types::store::wire::Command;
        use tilo_resource_store::{CREATED, UPDATED, wire};

        let edit = |title: &str, at: &str| Command::Put {
            kind: ISSUE.into(),
            id: "a".into(),
            resource: resource("board", "a0", title, "open"),
            stamp: Stamp {
                at: at.into(),
                ..stamp("write", title)
            },
        };
        let mut live = issues();
        let mut peer = issues();
        let created = "2026-01-01T10:00:00Z";
        let initial = wire::draft(&mut live, edit("Original", created)).unwrap();
        send(&initial, &mut live);
        send(&initial, &mut peer);
        let before = live.versions(ISSUE, "a");
        let abandoned = wire::draft(
            &mut live,
            Command::Batch(vec![
                edit("Discard", "2026-01-01T11:00:00Z"),
                edit("Discard too", "2026-01-01T12:00:00Z"),
            ]),
        )
        .unwrap();
        live.check_batch(&abandoned, [0; 32]).unwrap();
        let (after, samples) = tilo_actions::profiling::observe(|| live.versions(ISSUE, "a"));
        assert_eq!(before, after);
        assert!(
            samples
                .iter()
                .all(|sample| sample.phase != "history.change.read")
        );
        assert_eq!(
            live.index().get(ISSUE, "a").unwrap().scalar("title"),
            Value::from("Original")
        );

        let updated = "2026-01-01T14:00:00Z";
        let kept = wire::draft(
            &mut live,
            Command::Batch(vec![
                edit("Second", "2026-01-01T13:00:00Z"),
                edit("Final", updated),
            ]),
        )
        .unwrap();
        live.check_batch(&kept, [0; 32]).unwrap();
        send(&kept, &mut live);
        send(&kept, &mut peer);
        assert_eq!(live.versions(ISSUE, "a"), peer.versions(ISSUE, "a"));
        let row = live.index().get(ISSUE, "a").unwrap();
        assert_eq!(row.fields, peer.index().get(ISSUE, "a").unwrap().fields);
        assert_eq!(row.scalar("title"), Value::from("Final"));
        assert_eq!(row.scalar(CREATED), Value::from(created));
        assert_eq!(row.scalar(UPDATED), Value::from(updated));
    }

    /// A stamp of `verb` in `invocation`, written at `moment`.
    fn stamp_at(verb: &str, invocation: &str, moment: u64) -> Stamp {
        Stamp {
            moment,
            ..stamp(verb, invocation)
        }
    }

    /// An issue drafted, checkpointed as "Drafted", then retitled, given a nested part and new
    /// content: the store, and the checkpoint's version.
    fn drafted_then_changed() -> (Store, String) {
        use automerge::transaction::Transactable as _;

        let at = stamp_at;
        let mut store = issues();
        store
            .put(
                ISSUE,
                "a",
                resource("board", "a0", "Draft", "open"),
                &at("make", "i1", 1),
            )
            .unwrap();
        let ((), _) = store
            .edit_content(ISSUE, "a", &at("make", "i1", 1), |tx, root| {
                tx.put(root, "note", "first")
            })
            .unwrap();
        let checkpoint = store
            .checkpoint(ISSUE, "a", "Drafted", &at("checkpoint", "i2", 2))
            .unwrap();
        let named = store
            .versions(ISSUE, "a")
            .into_iter()
            .find(|version| version.change == checkpoint.change.hash().to_string())
            .expect("the checkpoint is a version of what it names");
        let named = named.stamp.unwrap();
        assert_eq!(named.verb, Stamp::CHECKPOINT_VERB);
        assert_eq!(named.args.first(), Some(&"Drafted".into()));

        // After it: a new title, a new resource nested in it, and new content.
        store
            .put(
                ISSUE,
                "a",
                resource("board", "a0", "Final", "open"),
                &at("edit", "i3", 3),
            )
            .unwrap();
        store
            .put(
                ISSUE,
                "b",
                resource("a", "b0", "Part", "open"),
                &at("edit", "i3", 3),
            )
            .unwrap();
        let ((), _) = store
            .edit_content(ISSUE, "a", &at("edit", "i3", 3), |tx, root| {
                tx.put(root, "note", "second")
            })
            .unwrap();
        (store, checkpoint.change.hash().to_string())
    }

    /// A checkpoint is a version of the resource it names; a restore to it brings the resource,
    /// what is nested in it and its content back as they stood then, after a review that a later
    /// change makes stale, as one step an undo takes back.
    #[test]
    fn a_restore_to_a_checkpoint_brings_back_what_stood_then_and_is_undone_as_one_step() {
        use automerge::ReadDoc as _;

        let all = |_: &str| true;
        let at = stamp_at;
        let note = |store: &mut Store| {
            let (doc, root) = store.content(ISSUE, "a").unwrap().unwrap();
            doc.get(&root, "note").unwrap().unwrap().0.to_string()
        };
        let title = |store: &Store| store.get(ISSUE, "a", &all).unwrap().fields["title"].clone();
        let (mut store, version) = drafted_then_changed();
        let resources = [(ISSUE.to_owned(), "a".to_owned())];
        let review = store
            .review_restore(&resources, &version, &|_| true)
            .unwrap();
        assert_eq!(review.differing, ["a", "b"]);
        // A change after the review makes it stale: the restore is refused.
        store
            .put(
                ISSUE,
                "a",
                resource("board", "a0", "Final", "done"),
                &at("close", "i4", 4),
            )
            .unwrap();
        let refused = store
            .restore_version(
                &resources,
                &version,
                None,
                Some(&heads(&review)),
                &at("restore", "i5", 5),
            )
            .unwrap_err();
        assert!(matches!(refused, StoreError::History(_)), "{refused}");
        assert_eq!(
            store.get(ISSUE, "a", &all).unwrap().fields["state"],
            Cell::One("done".into())
        );

        let review = store
            .review_restore(&resources, &version, &|_| true)
            .unwrap();
        let restore = at("restore", "i5", 5);
        let written = store
            .restore_version(&resources, &version, None, Some(&heads(&review)), &restore)
            .unwrap();
        assert_eq!(title(&store), Cell::One("Draft".into()));
        assert_eq!(
            store.get(ISSUE, "a", &all).unwrap().fields["state"],
            Cell::One("open".into())
        );
        assert!(
            store.get(ISSUE, "b", &all).is_none(),
            "what was made after it is gone"
        );
        assert_eq!(note(&mut store), "\"first\"");
        for write in &written {
            let stamp = Stamp::of(&write.change).unwrap();
            assert_eq!(stamp.invocation, "i5");
            let Some(tilo_actions::Did::History(step)) = stamp.context.unwrap().what else {
                panic!("a restore is a step through history");
            };
            assert_eq!(step.op, tilo_actions::HistoryOp::Restore);
        }
        // Everything stands as it did then: a second restore has nothing to write.
        assert!(matches!(
            store.restore_version(&resources, &version, None, None, &at("restore", "i6", 6)),
            Err(StoreError::History(_))
        ));

        // Undoing the restore brings back what it replaced.
        store
            .undo(
                "i5",
                &Stamp {
                    undoes: Some("i5".to_owned()),
                    ..at("restore", "i7", 7)
                },
            )
            .unwrap();
        assert_eq!(title(&store), Cell::One("Final".into()));
        assert!(store.get(ISSUE, "b", &all).is_some());
        assert_eq!(note(&mut store), "\"second\"");

        // A restore of only some of them leaves the rest.
        let only = ["b".to_owned()];
        store
            .restore_version(
                &resources,
                "Drafted",
                Some(&only),
                None,
                &at("restore", "i8", 8),
            )
            .unwrap();
        assert!(store.get(ISSUE, "b", &all).is_none());
        assert_eq!(title(&store), Cell::One("Final".into()));
        // A change of none of them is no version of theirs.
        assert!(matches!(
            store.review_restore(&resources, &"0".repeat(64), &|_| true),
            Err(StoreError::History(_))
        ));
    }

    /// An app's restore of a named version says the version it brings the record back to, and a
    /// holder that keeps the record takes it: the record reads there as it stood then. A change
    /// that says the same version and writes something else, or says a version the record's
    /// document never held, is refused.
    #[test]
    fn a_restore_of_a_named_version_says_it_and_a_holder_reads_it_back() {
        let (all, anyone) = (|_: &str| true, |_: &Proposal<'_>| true);
        let at = |invocation: &str, moment: u64| Stamp {
            verb: Stamp::RESTORE_VERSION_VERB.to_owned(),
            ..stamp_at("restore", invocation, moment)
        };
        // `aside` keeps what `there` does and writes beside `here`.
        let (mut here, mut there, mut aside) = (issues(), issues(), issues());
        let draft = resource("board", "a0", "Draft", "open");
        let made = here
            .put(ISSUE, "a", draft, &stamp_at("make", "i1", 1))
            .unwrap();
        assert_eq!(deliver(&made, &mut there, &anyone), []);
        assert_eq!(deliver(&made, &mut aside, &anyone), []);
        let named = here
            .checkpoint(ISSUE, "a", "Drafted", &stamp_at("checkpoint", "i2", 2))
            .unwrap();
        for holder in [&mut there, &mut aside] {
            assert_eq!(deliver(std::slice::from_ref(&named), holder, &anyone), []);
        }
        let closed = resource("board", "a0", "Final", "done");
        let changed = here
            .put(ISSUE, "a", closed, &stamp_at("close", "i3", 3))
            .unwrap();
        assert_eq!(deliver(&changed, &mut there, &anyone), []);
        assert_eq!(deliver(&changed, &mut aside, &anyone), []);

        let resources = [(ISSUE.to_owned(), "a".to_owned())];
        let restored = here
            .restore_version(&resources, "Drafted", None, None, &at("i4", 4))
            .unwrap();
        let version = vec![named.change.hash().to_string()];
        for write in &restored {
            assert_eq!(
                Stamp::of(&write.change).unwrap().restores,
                Some(version.clone()),
                "the restore says the version it brings back"
            );
        }
        assert_eq!(deliver(&restored, &mut there, &anyone), []);
        assert_eq!(deliver(&restored, &mut aside, &anyone), []);
        assert_eq!(
            there.get(ISSUE, "a", &all).unwrap().fields["title"],
            Cell::One("Draft".into()),
            "the holder reads the record as it stood then"
        );

        let wiped = resource("board", "a0", "Wiped", "done");
        let forged = here
            .put(
                ISSUE,
                "a",
                wiped.clone(),
                &Stamp {
                    restores: Some(version),
                    ..at("i5", 5)
                },
            )
            .unwrap();
        assert!(
            matches!(
                deliver(&forged, &mut there, &anyone).as_slice(),
                [Refusal::NotPermitted(why)] if why.contains("more than the version")
            ),
            "a change that writes what the version never held is refused"
        );
        let elsewhere = aside
            .put(
                ISSUE,
                "a",
                wiped,
                &Stamp {
                    restores: Some(vec!["0".repeat(64)]),
                    ..at("i6", 6)
                },
            )
            .unwrap();
        assert!(
            matches!(
                deliver(&elsewhere, &mut there, &anyone).as_slice(),
                [Refusal::NotPermitted(why)] if why.contains("restores no version")
            ),
            "a change that says a version its document never held is refused"
        );
        assert_eq!(
            there.get(ISSUE, "a", &all).unwrap().fields["title"],
            Cell::One("Draft".into())
        );
    }

    /// A restore names a version its writer held: a change that names one written after its own
    /// past is refused by a holder that has that version too, as by one that has not, though the
    /// record reads after it as it read then.
    #[test]
    fn a_restore_names_no_version_from_outside_its_past() {
        let anyone = |_: &Proposal<'_>| true;
        let (mut here, mut there, mut behind) = (issues(), issues(), issues());
        let made = here
            .put(
                ISSUE,
                "a",
                resource("board", "a0", "Draft", "open"),
                &stamp_at("make", "i1", 1),
            )
            .unwrap();
        for holder in [&mut there, &mut behind] {
            assert_eq!(deliver(&made, holder, &anyone), []);
        }
        let closed = resource("board", "a0", "Final", "done");
        let changed = here
            .put(ISSUE, "a", closed.clone(), &stamp_at("close", "i2", 2))
            .unwrap();
        assert_eq!(deliver(&changed, &mut there, &anyone), []);
        let later: Vec<String> = changed
            .iter()
            .map(|write| write.change.hash().to_string())
            .collect();
        let named = behind
            .put(
                ISSUE,
                "a",
                closed,
                &Stamp {
                    verb: Stamp::RESTORE_VERSION_VERB.to_owned(),
                    restores: Some(later),
                    ..stamp_at("restore", "i3", 3)
                },
            )
            .unwrap();
        assert!(
            matches!(
                deliver(&named, &mut there, &anyone).as_slice(),
                [Refusal::NotPermitted(why)] if why.contains("restores no version")
            ),
            "a version outside the change's past is refused"
        );
    }

    /// A restore of a named version brings a record's content back as it stood then, and a holder
    /// takes it. A change in that content that says the same version and writes what the version
    /// never held is refused, though no record key of the store holds content.
    #[test]
    fn a_restore_of_a_version_writes_no_content_it_never_held() {
        use automerge::transaction::Transactable as _;
        use automerge::{ObjType, ReadDoc as _};
        let anyone = |_: &Proposal<'_>| true;
        let (mut here, mut there) = (issues(), issues());
        let made = here
            .put(
                ISSUE,
                "a",
                resource("board", "a0", "Draft", "open"),
                &stamp_at("make", "i1", 1),
            )
            .unwrap();
        assert_eq!(deliver(&made, &mut there, &anyone), []);
        let write = |store: &mut Store, stamp: &Stamp, text: &'static str| {
            let ((), written) = store
                .edit_content(ISSUE, "a", stamp, move |tx, root| {
                    let body = match tx.get(root, "body")? {
                        Some((_, body)) => body,
                        None => tx.put_object(root, "body", ObjType::Text)?,
                    };
                    let len = tx.text(&body)?.chars().count();
                    tx.splice_text(&body, 0, isize::try_from(len).unwrap(), text)?;
                    Ok(())
                })
                .unwrap();
            written.expect("a content change")
        };
        let body = |store: &mut Store| {
            let (doc, root) = store.content(ISSUE, "a").unwrap().unwrap();
            let (_, text) = doc.get(&root, "body").unwrap().unwrap();
            doc.text(&text).unwrap()
        };
        let hello = write(&mut here, &stamp_at("write", "i2", 2), "Hello");
        assert_eq!(
            deliver(std::slice::from_ref(&hello), &mut there, &anyone),
            []
        );
        let named = here
            .checkpoint(ISSUE, "a", "Greeted", &stamp_at("checkpoint", "i3", 3))
            .unwrap();
        assert_eq!(
            deliver(std::slice::from_ref(&named), &mut there, &anyone),
            []
        );
        let later = write(&mut here, &stamp_at("write", "i4", 4), "Goodbye");
        assert_eq!(
            deliver(std::slice::from_ref(&later), &mut there, &anyone),
            []
        );

        let restore = |invocation: &str, moment: u64| Stamp {
            verb: Stamp::RESTORE_VERSION_VERB.to_owned(),
            ..stamp_at("restore", invocation, moment)
        };
        let resources = [(ISSUE.to_owned(), "a".to_owned())];
        let restored = here
            .restore_version(&resources, "Greeted", None, None, &restore("i5", 5))
            .unwrap();
        assert_eq!(deliver(&restored, &mut there, &anyone), []);
        assert_eq!(
            body(&mut there),
            "Hello",
            "the holder reads the content as it stood then"
        );

        let content = restored.iter().find(|write| write.doc == hello.doc);
        let version = Stamp::of(&content.expect("the content is restored").change)
            .unwrap()
            .restores;
        let forged = write(
            &mut here,
            &Stamp {
                restores: version,
                ..restore("i6", 6)
            },
            "Forged",
        );
        assert!(
            matches!(
                deliver(std::slice::from_ref(&forged), &mut there, &anyone).as_slice(),
                [Refusal::NotPermitted(why)] if why.contains("more than the version")
            ),
            "a change that writes content the version never held is refused"
        );
        assert_eq!(body(&mut there), "Hello");
    }

    /// A restore that brings a removed resource back is a step through history, not the
    /// resource's making: restoring the version it stood at before the removal re-creates its
    /// object, and that must read as the restore it is rather than as a second making.
    #[test]
    fn a_restore_that_brings_a_resource_back_is_a_restore_not_its_making() {
        let at = stamp_at;
        let mut store = issues();
        store
            .put(
                ISSUE,
                "b",
                resource("board", "b0", "Draft", "open"),
                &at("make", "i1", 1),
            )
            .unwrap();
        store
            .checkpoint(ISSUE, "b", "Drafted", &at("checkpoint", "i2", 2))
            .unwrap();
        store.remove(ISSUE, "b", &at("remove", "i3", 3)).unwrap();
        store
            .restore_version(
                &[(ISSUE.to_owned(), "b".to_owned())],
                "Drafted",
                None,
                None,
                &at("restore", "i4", 4),
            )
            .unwrap();

        let versions = store.versions(ISSUE, "b");
        let restore = versions
            .iter()
            .find(|version| {
                version
                    .stamp
                    .as_ref()
                    .is_some_and(|stamp| stamp.verb == "restore")
            })
            .unwrap_or_else(|| panic!("the restore is a version of the resource: {versions:#?}"));
        assert_eq!(
            restore.kind,
            collab_types::history::VersionKind::Changed,
            "a restore is a change, never the record's making: {restore:#?}"
        );
        assert_eq!(
            versions.last().map(|version| &version.change),
            Some(&restore.change),
            "the restore is the newest version, not moved among the makings: {versions:#?}"
        );
    }

    /// A restore that brings a removed child back changed its holder the way a making does: the
    /// holder's step in the work's group lists the child it made again.
    #[test]
    fn a_restores_child_is_listed_in_its_holders_group() {
        use tilo_actions::stamp::Group;
        let at = stamp_at;
        let in_group = |verb: &str, invocation: &str, moment: u64| Stamp {
            group: Some(Group {
                id: "work".to_owned(),
                ..Group::default()
            }),
            ..at(verb, invocation, moment)
        };
        let mut store = issues();
        store
            .put(
                ISSUE,
                "a",
                resource("board", "a0", "Board", "open"),
                &in_group("make", "i1", 1),
            )
            .unwrap();
        store
            .put(
                ISSUE,
                "b",
                resource("a", "b0", "Part", "open"),
                &in_group("make", "i2", 2),
            )
            .unwrap();
        store
            .checkpoint(ISSUE, "b", "Part", &at("checkpoint", "i3", 3))
            .unwrap();
        store
            .remove(ISSUE, "b", &in_group("remove", "i4", 4))
            .unwrap();
        store
            .restore_version(
                &[(ISSUE.to_owned(), "b".to_owned())],
                "Part",
                None,
                None,
                &in_group("restore", "i5", 5),
            )
            .unwrap();

        // The change that put the child back is the newest of the group, and the holder's step it
        // wrote lists the child it made again.
        let versions = store.grouped("work");
        let holder = versions
            .iter()
            .filter(|(kind, id, _)| kind == ISSUE && id == "a")
            .max_by_key(|(_, _, version)| version.order())
            .expect("the holder has a step in the group");
        assert!(
            holder
                .2
                .nested
                .iter()
                .any(|nested| nested.id == "b" && nested.made),
            "the restore's child is listed in its holder's step: {holder:#?}"
        );
    }

    /// A restore that brings a removed resource back keeps the time it was made: a query orders
    /// by it whether the record was removed and restored since, or never removed at all.
    #[test]
    fn a_restored_resource_keeps_the_time_it_was_made() {
        let stamped = |verb: &str, invocation: &str, at: &str| Stamp {
            verb: verb.to_owned(),
            invoker: "ada".to_owned(),
            invocation: invocation.to_owned(),
            membership: vec!["m1".to_owned()],
            at: at.to_owned(),
            ..Stamp::default()
        };
        let mut store = issues();
        store
            .put(
                ISSUE,
                "b",
                resource("board", "b0", "Draft", "open"),
                &stamped("make", "i1", "2026-06-30T09:00:00Z"),
            )
            .unwrap();
        store
            .checkpoint(
                ISSUE,
                "b",
                "Drafted",
                &stamped("checkpoint", "i2", "2026-06-30T10:00:00Z"),
            )
            .unwrap();
        store
            .remove(ISSUE, "b", &stamped("remove", "i3", "2026-06-30T11:00:00Z"))
            .unwrap();
        store
            .restore_version(
                &[(ISSUE.to_owned(), "b".to_owned())],
                "Drafted",
                None,
                None,
                &stamped("$restore", "i4", "2026-06-30T12:00:00Z"),
            )
            .unwrap();
        // A write of the record again has the index read its history, which is where the times
        // a query orders by stand.
        store
            .put(
                ISSUE,
                "b",
                resource("board", "b0", "Final", "open"),
                &stamped("edit", "i5", "2026-06-30T13:00:00Z"),
            )
            .unwrap();
        let row = store.index().get(ISSUE, "b").expect("the index holds it");
        assert_eq!(
            row.scalar(tilo_resource_store::CREATED),
            Value::from("2026-06-30T09:00:00Z"),
            "the record was made when it was made, not when it came back"
        );
    }

    /// A checkpoint of `a`, then a resource nested in it: the document of what was named stands
    /// as it did, and what was made after it is in the document its nesting placed it in.
    fn checkpointed_then_nested() -> (Store, String) {
        let at = stamp_at;
        let mut store = issues();
        store
            .put(
                ISSUE,
                "a",
                resource("board", "a0", "Draft", "open"),
                &at("make", "i1", 1),
            )
            .unwrap();
        let checkpoint = store
            .checkpoint(ISSUE, "a", "Drafted", &at("checkpoint", "i2", 2))
            .unwrap();
        store
            .put(
                ISSUE,
                "b",
                resource("a", "b0", "Part", "open"),
                &at("make", "i3", 3),
            )
            .unwrap();
        (store, checkpoint.change.hash().to_string())
    }

    /// A restore is drafted on a private copy of the store before it is written: the copy sees
    /// the documents the live store sees, so what is nested in what it restores goes back too,
    /// and a review of the live store is not stale when the write is drafted.
    #[test]
    fn a_drafted_restore_sees_the_resources_nested_in_what_it_restores() {
        use collab_types::store::wire::Command;

        let all = |_: &str| true;
        let (mut store, version) = checkpointed_then_nested();
        let resources = [(ISSUE.to_owned(), "a".to_owned())];
        let review = store
            .review_restore(&resources, &version, &|_| true)
            .unwrap();
        assert_eq!(review.differing, ["b"]);

        // By its name: the resource made after the checkpoint is in a document of its own, and
        // the draft that judges the write takes it back with the one it names.
        let by_name = Command::Restore {
            resources: resources.to_vec(),
            change: "Drafted".to_owned(),
            only: None,
            live: None,
            stamp: stamp_at("restore", "i4", 4),
        };
        let drafted = tilo_resource_store::wire::draft(&mut store, by_name)
            .expect("the restore by name is drafted");
        assert!(
            !drafted.is_empty(),
            "the drafted restore takes the nested resource back"
        );

        // Reviewed: the live store's review is not stale when the write is drafted.
        let by_review = Command::Restore {
            resources: resources.to_vec(),
            change: version,
            only: None,
            live: Some(heads(&review)),
            stamp: stamp_at("restore", "i5", 5),
        };
        tilo_resource_store::wire::draft(&mut store, by_review)
            .expect("the reviewed restore is drafted");
        assert!(
            store.get(ISSUE, "b", &all).is_some(),
            "a drafted write leaves the live store as it was"
        );
    }

    /// A drafted restore still refuses a review the store moved after, and still answers that
    /// what it was asked to restore already stands: seeing the nested documents widens what a
    /// restore can take back, never what it accepts.
    #[test]
    fn a_drafted_restore_refuses_a_stale_review_and_answers_one_that_already_stands() {
        use collab_types::store::wire::Command;

        let (mut store, version) = checkpointed_then_nested();
        let resources = [(ISSUE.to_owned(), "a".to_owned())];
        let review = store
            .review_restore(&resources, &version, &|_| true)
            .unwrap();
        // A change after the review makes it stale, though the change before the nesting is
        // what the restore would take back.
        store
            .put(
                ISSUE,
                "b",
                resource("a", "b0", "Part", "done"),
                &stamp_at("edit", "i4", 4),
            )
            .unwrap();
        let stale = Command::Restore {
            resources: resources.to_vec(),
            change: version,
            only: None,
            live: Some(heads(&review)),
            stamp: stamp_at("restore", "i5", 5),
        };
        let refused = tilo_resource_store::wire::draft(&mut store, stale).unwrap_err();
        assert!(
            refused.error.to_string().contains("review it again"),
            "{refused}"
        );
        // Only `a` is asked for, and it stands where the checkpoint named it: nothing to write.
        let stands = Command::Restore {
            resources: resources.to_vec(),
            change: "Drafted".to_owned(),
            only: Some(vec!["a".to_owned()]),
            live: None,
            stamp: stamp_at("restore", "i6", 6),
        };
        let refused = tilo_resource_store::wire::draft(&mut store, stands).unwrap_err();
        assert!(
            refused.error.to_string().contains("already stands"),
            "{refused}"
        );
    }

    /// A review of a restore, as a reader reads it, names nothing of a document kept from them,
    /// though it is nested in what they read: neither its record nor its heads. A restore of
    /// what they reviewed still goes through, and leaves what is kept from them.
    #[test]
    fn a_review_names_nothing_of_a_nested_document_kept_from_its_reader() {
        use collab_types::store::wire::{Command, Reply};

        let all = |_: &str| true;
        let (mut store, version) = checkpointed_then_nested();
        let kept = store
            .put(
                ISSUE,
                "c",
                read_by("ada", "a", "c0", "Kept", "open"),
                &stamp_at("make", "i4", 4),
            )
            .unwrap();
        let resources = [(ISSUE.to_owned(), "a".to_owned())];
        let review = Command::ReviewRestore {
            resources: resources.to_vec(),
            change: version.clone(),
        };
        let bo = |readers: &str| readers != "ada";
        let Some(Reply::Review(Ok(review))) = tilo_resource_store::wire::read(&store, &review, &bo)
        else {
            panic!("the store answers a review");
        };
        assert_eq!(review.differing, ["b"]);
        for write in kept.iter().filter(|write| write.readers == "ada") {
            let head = write.change.hash().to_string();
            assert!(
                !review.live.contains_key(&head),
                "{head} is kept from the reader"
            );
        }
        store
            .restore_version(
                &resources,
                &version,
                Some(&review.differing),
                Some(&heads(&review)),
                &stamp_at("restore", "i5", 5),
            )
            .expect("a restore of what the reader reviewed goes through");
        assert!(store.get(ISSUE, "b", &all).is_none());
        assert!(
            store.get(ISSUE, "c", &all).is_some(),
            "what is kept from them stays"
        );
    }

    #[test]
    fn a_refused_change_has_no_effect_and_neither_has_one_built_on_it() {
        use tilo_resource_store::Refusal;
        let mut here = issues();
        let mut there = issues();
        // The author may add and edit, never close.
        let admit = |proposal: &Proposal<'_>| {
            assert_eq!(proposal.author, &[7; 32]);
            proposal
                .stamp
                .is_some_and(|stamp| stamp.verb != "close" && stamp.membership == ["m1"])
        };
        let made = here
            .put(
                ISSUE,
                "a",
                resource("board", "a0", "First", "open"),
                &stamp("add", "i1"),
            )
            .unwrap();
        assert!(deliver(&made, &mut there, &admit).is_empty());
        let closed = here
            .put(
                ISSUE,
                "a",
                resource("board", "a0", "First", "done"),
                &stamp("close", "i2"),
            )
            .unwrap();
        assert_eq!(
            deliver(&closed, &mut there, &admit),
            [Refusal::NotPermitted(
                "its author may not make it".to_owned()
            )]
        );
        let renamed = here
            .put(
                ISSUE,
                "a",
                resource("board", "a0", "Second", "done"),
                &stamp("edit", "i3"),
            )
            .unwrap();
        assert_eq!(deliver(&renamed, &mut there, &admit), [Refusal::OnRefused]);
        let held = there.index().get(ISSUE, "a").unwrap();
        assert_eq!(held.scalar("state"), Value::from("open"));
        assert_eq!(held.scalar("title"), Value::from("First"));
        assert_eq!(there.refused(&made[0].doc).count(), 2);
        // A refused change sent again stays refused, and changes nothing.
        assert!(deliver(&closed, &mut there, &admit).is_empty());
        assert_eq!(
            there.index().get(ISSUE, "a").unwrap().scalar("state"),
            Value::from("open")
        );
    }

    /// A list's verbs write the records its type nests, and those records' fields are the ones
    /// their own app declares: a tilolang package publishes a surface per type, so an item and a
    /// comment of it are kinds another surface declares. Made, moved, commented and removed, the
    /// change reaches the store.
    #[test]
    fn an_item_verb_writes_the_items_another_surface_declares() {
        let mut there = issues();
        for surface in [
            super::tilolang_list_surface(),
            super::tilolang_todo_surface(),
            super::tilolang_comment_surface(),
        ] {
            there
                .declare(Schema::of_app("so.tilo.test", &surface))
                .unwrap();
        }
        let anyone = |_: &Proposal<'_>| true;
        let item = |order: &str| Resource {
            readers: MEMBERS.to_owned(),
            parent: Some("l".to_owned()),
            order: Some(order.to_owned()),
            fields: BTreeMap::from([
                ("title".to_owned(), Cell::One("milk".into())),
                ("done".to_owned(), Cell::One(true.into())),
                ("$in".to_owned(), Cell::One("items".into())),
            ]),
            read: None,
        };
        let made = issues()
            .put("tl.so.tilo.todo.Todo", "t1", item("a"), &stamp("add", "i1"))
            .unwrap();
        assert_eq!(deliver(&made, &mut there, &anyone), []);
        let moved = issues()
            .put(
                "tl.so.tilo.todo.Todo",
                "t1",
                item("b"),
                &stamp("move", "i2"),
            )
            .unwrap();
        assert_eq!(deliver(&moved, &mut there, &anyone), []);
        // A comment of the todo: a kind the list's type nests two records down.
        let comment = Resource {
            readers: MEMBERS.to_owned(),
            parent: Some("t1".to_owned()),
            order: Some("a".to_owned()),
            fields: BTreeMap::from([("text".to_owned(), Cell::One("soon".into()))]),
            read: None,
        };
        let noted = issues()
            .put(
                "tl.so.tilo.todo.Comment",
                "c1",
                comment,
                &stamp("mention", "i3"),
            )
            .unwrap();
        assert_eq!(deliver(&noted, &mut there, &anyone), []);
        // The list's own verb takes the item off it.
        there
            .remove("tl.so.tilo.todo.Todo", "t1", &stamp("remove", "i4"))
            .unwrap();
        let all = |_: &str| true;
        assert!(there.get("tl.so.tilo.todo.Todo", "t1", &all).is_none());
    }

    /// A tilolang action writes the records of its own package that it reaches by reference (a
    /// todo's toggle renames the list it stands in), never another package's.
    #[test]
    fn a_tilolang_verb_writes_its_own_packages_records_and_no_others() {
        use tilo_resource_store::Refusal;
        let mut there = issues();
        for surface in [
            super::tilolang_list_surface(),
            super::tilolang_todo_surface(),
            super::tilolang_item_surface(),
        ] {
            there
                .declare(Schema::of_app("so.tilo.test", &surface))
                .unwrap();
        }
        let anyone = |_: &Proposal<'_>| true;
        let named = |field: &str| Resource {
            readers: MEMBERS.to_owned(),
            parent: None,
            order: None,
            fields: BTreeMap::from([(field.to_owned(), Cell::One("Errands".into()))]),
            read: None,
        };
        let list = issues()
            .put(
                "tl.so.tilo.todo.TodoList",
                "l",
                named("name"),
                &stamp("toggle", "i1"),
            )
            .unwrap();
        assert_eq!(deliver(&list, &mut there, &anyone), []);
        let item = issues()
            .put(
                "tl.so.tilo.lang.gallery.Item",
                "g1",
                named("title"),
                &stamp("toggle", "i2"),
            )
            .unwrap();
        assert!(matches!(
            deliver(&item, &mut there, &anyone).as_slice(),
            [Refusal::Undeclared(why)] if why.contains("gallery.Item")
        ));
    }

    /// What an item stands in is the platform's field on the item, which no declared type has:
    /// the store admits it beside the fields the type does declare.
    #[test]
    fn a_change_writes_the_platform_field_no_type_declares() {
        let mut there = issues();
        there
            .declare(Schema::of_app("so.tilo.test", &super::tilolang_surface()))
            .unwrap();
        there
            .declare(Schema::of_app(
                "so.tilo.test",
                &super::tilolang_item_surface(),
            ))
            .unwrap();
        let anyone = |_: &Proposal<'_>| true;
        let item = Resource {
            readers: MEMBERS.to_owned(),
            parent: Some("g".to_owned()),
            order: Some("a".to_owned()),
            fields: BTreeMap::from([
                ("$in".to_owned(), Cell::One("backlog_items".into())),
                ("title".to_owned(), Cell::One("Dawn".into())),
            ]),
            read: None,
        };
        let made = issues()
            .put(
                "tl.so.tilo.lang.gallery.Item",
                "i",
                item,
                &stamp("$create", "i2"),
            )
            .unwrap();
        assert_eq!(deliver(&made, &mut there, &anyone), []);
        let all = |_: &str| true;
        assert!(
            there
                .get("tl.so.tilo.lang.gallery.Item", "i", &all)
                .is_some()
        );
    }

    /// The verbs the platform writes under name no app. A store that declares any verb refused
    /// their changes as undeclared, so a device could not keep the call it carried out or the
    /// block that settled it, and a step could be taken neither back nor brought back. Every schema declares them, as it declares the move and the creation: each
    /// writes any field of a declared kind and no kind the store does not declare.
    #[test]
    fn the_platforms_verbs_are_declared_in_every_schema_and_write_a_declared_kind() {
        let anyone = |_: &Proposal<'_>| true;
        let made = |verb: &str, kind: &str| {
            let resource = Resource {
                readers: MEMBERS.to_owned(),
                parent: None,
                order: None,
                fields: fields("platform", "open"),
                read: None,
            };
            issues()
                .put(kind, "p", resource, &stamp(verb, "i1"))
                .unwrap()
        };
        for verb in tilo_resource_store::PLATFORM_VERBS {
            // A restore from history says the version it writes back, and this one names none.
            if verb == Stamp::RESTORE_VERSION_VERB {
                assert!(
                    matches!(
                        deliver(&made(verb, ISSUE), &mut verbed(), &anyone).as_slice(),
                        [Refusal::NotPermitted(why)] if why.contains("restores no version")
                    ),
                    "{verb} naming no version is refused"
                );
                continue;
            }
            assert_eq!(
                deliver(&made(verb, ISSUE), &mut verbed(), &anyone),
                [],
                "{verb} writes a declared kind"
            );
            assert!(
                matches!(
                    deliver(&made(verb, "gallery.Item"), &mut verbed(), &anyone).as_slice(),
                    [Refusal::Undeclared(why)] if why.contains("gallery.Item")
                ),
                "{verb} writes no kind the store does not declare"
            );
        }
        assert!(
            matches!(
                deliver(&made("$nope", ISSUE), &mut verbed(), &anyone).as_slice(),
                [Refusal::Undeclared(why)] if why.contains("no verb `$nope`")
            ),
            "a verb no schema declares is still refused"
        );
    }

    /// A change that made several actions of a record at once names the group its entry says it
    /// was: every action it names is declared, and one of them admits what the change wrote. An
    /// action no schema declares is refused, and so is a group none of whose actions writes what
    /// the change wrote.
    #[test]
    fn a_change_of_a_group_of_actions_is_admitted_by_the_verbs_it_names() {
        use tilo_actions::{ActionKey, Did};
        let anyone = |_: &Proposal<'_>| true;
        let writing = |fields: &[&str]| {
            BTreeMap::from([(
                ISSUE.to_owned(),
                tilo_resource_store::Writes {
                    fields: fields.iter().map(|field| (*field).to_owned()).collect(),
                    sets_only: false,
                },
            )])
        };
        let verb = |name: &str, fields: &[&str]| tilo_resource_store::Verb {
            name: name.to_owned(),
            writes: writing(fields),
            ..tilo_resource_store::Verb::default()
        };
        let declaring = |verbs: Vec<tilo_resource_store::Verb>| {
            let mut store = issues();
            store
                .declare(Schema {
                    verbs,
                    ..Schema::default()
                })
                .unwrap();
            store
        };
        let grouped = |names: &[&str]| Stamp {
            context: Some(Box::new(tilo_actions::ActionContext {
                what: Some(Did::group(names.iter().map(|name| {
                    Did::verb(ActionKey::new("so.tilo.tasks", ISSUE, *name), [])
                }))),
                ..tilo_actions::ActionContext::default()
            })),
            ..Stamp::default()
        };
        let write = |stamp: &Stamp| {
            issues()
                .put(
                    ISSUE,
                    "g",
                    resource("board", "g0", "Grouped", "open"),
                    stamp,
                )
                .unwrap()
        };
        assert_eq!(
            deliver(
                &write(&grouped(&["first", "second"])),
                &mut declaring(vec![
                    verb("first", &["title", "state", "labels"]),
                    verb("second", &["title", "state", "labels"]),
                ]),
                &anyone
            ),
            [],
            "the record it wrote is admitted by the actions it names"
        );
        assert!(
            matches!(
                deliver(
                    &write(&grouped(&["first", "nope"])),
                    &mut declaring(vec![
                        verb("first", &["title", "state", "labels"]),
                        verb("second", &["title", "state", "labels"]),
                    ]),
                    &anyone
                )
                .as_slice(),
                [Refusal::Undeclared(why)] if why.contains("no verb `nope`")
            ),
            "a group may not name an action the store's schema knows nothing of"
        );
        assert!(
            matches!(
                deliver(
                    &write(&grouped(&["titles", "headings"])),
                    &mut declaring(vec![verb("titles", &["title"]), verb("headings", &["title"])]),
                    &anyone
                )
                .as_slice(),
                [Refusal::Undeclared(why)] if why.contains("labels")
            ),
            "a group none of whose actions writes what it wrote is refused"
        );
    }

    /// A step through history is the platform's own write, under the verb its step is
    /// ([`Stamp::UNDO_VERB`] or its restore): a store stamp names it, and a change's entry says
    /// which step it takes.
    #[test]
    fn a_step_through_history_is_admitted_as_the_platforms_verb() {
        use tilo_actions::{Described, Did, HistoryOp};
        let anyone = |_: &Proposal<'_>| true;
        for (op, id) in [
            (HistoryOp::Undo, "u"),
            (HistoryOp::Redo, "r"),
            (HistoryOp::Restore, "s"),
        ] {
            let stamp = Stamp {
                context: Some(Box::new(
                    tilo_actions::ActionContext::for_resource(id, ISSUE, "Issue")
                        .with_described(Described::new(Did::history(op.clone(), 1, None))),
                )),
                ..Stamp::default()
            };
            let made = issues()
                .put(ISSUE, id, resource("board", id, "History", "open"), &stamp)
                .unwrap();
            let delivered = deliver(&made, &mut verbed(), &anyone);
            // A restore is a write of the version it names, and this one names none.
            if op == HistoryOp::Restore {
                assert!(
                    matches!(delivered.as_slice(), [Refusal::NotPermitted(why)] if why.contains("restores no version")),
                    "a restore naming no version is refused"
                );
            } else {
                assert_eq!(
                    delivered,
                    [],
                    "{op:?} is the platform's write, whichever form names it"
                );
            }
        }
    }

    /// An app's own verb named `undo` keeps exactly the write set its surface declares: the
    /// platform's wider admission is the reserved `$undo`, which the app may not declare, so a
    /// name collision never borrows it.
    #[test]
    fn an_apps_undo_action_keeps_its_surfaces_write_set() {
        let anyone = |_: &Proposal<'_>| true;
        let only_title = || Resource {
            readers: MEMBERS.to_owned(),
            parent: None,
            order: None,
            fields: BTreeMap::from([("title".to_owned(), Cell::One("undo".into()))]),
            read: None,
        };
        let inside = issues()
            .put(ISSUE, "i", only_title(), &stamp("undo", "i1"))
            .unwrap();
        assert_eq!(
            deliver(&inside, &mut app_undo(), &anyone),
            [],
            "the field its surface lists is the app's to write under undo"
        );
        let outside = issues()
            .put(
                ISSUE,
                "i",
                Resource {
                    readers: MEMBERS.to_owned(),
                    parent: None,
                    order: None,
                    fields: BTreeMap::from([("state".to_owned(), Cell::One("open".into()))]),
                    read: None,
                },
                &stamp("undo", "i1"),
            )
            .unwrap();
        assert!(
            matches!(
                deliver(&outside, &mut app_undo(), &anyone).as_slice(),
                [Refusal::Undeclared(why)] if why.contains("`undo` writes no `Issue.state`")
            ),
            "a field its surface lists not is refused: the platform's admission is not borrowed"
        );
    }

    /// A verb the workspace grants its author still writes only the kinds its surface declares:
    /// a change of an issue's field under a verb that writes comments is refused, though the
    /// same author is allowed that verb at the issue. The store checks the write set whatever
    /// the grant says.
    #[test]
    fn a_granted_verb_writes_no_kind_its_surface_does_not() {
        use tilo_resource_store::{Verb, Writes};
        let anyone = |_: &Proposal<'_>| true;
        let mut holder = Store::new(crate::WORKSPACE);
        holder
            .declare(Schema {
                kind: String::new(),
                types: vec![record_type(ISSUE), record_type("Comment")],
                verbs: vec![Verb {
                    name: "reply".to_owned(),
                    writes: BTreeMap::from([("Comment".to_owned(), Writes::default())]),
                    ..Verb::default()
                }],
                readers: BTreeMap::new(),
                queues: BTreeMap::new(),
                units: BTreeMap::new(),
                owners: BTreeMap::new(),
                ..Schema::default()
            })
            .unwrap();
        let change = issues()
            .put(
                ISSUE,
                "a",
                resource("board", "a0", "Draft", "open"),
                &stamp("reply", "i1"),
            )
            .unwrap();
        assert!(
            matches!(
                deliver(&change, &mut holder, &anyone).as_slice(),
                [Refusal::Undeclared(why)] if why.contains("`reply` writes no `Issue`")
            ),
            "a granted verb still writes no kind its surface does not"
        );
    }

    /// A package's root is made by the host as a change of its own, against the package's
    /// surface: the store admits it, since the surface declares the record and that `$create`
    /// writes it. A surface read without its own record refused every app's first change.
    #[test]
    fn a_package_creates_its_root_under_its_surface() {
        let mut there = issues();
        there
            .declare(Schema::of_app("so.tilo.test", &super::tilolang_surface()))
            .unwrap();
        let anyone = |_: &Proposal<'_>| true;
        let mut fields = BTreeMap::new();
        fields.insert("name".to_owned(), Cell::One("Gallery".into()));
        let root = Resource {
            readers: MEMBERS.to_owned(),
            parent: None,
            order: None,
            fields,
            read: None,
        };
        let made = issues()
            .put(
                "tl.so.tilo.lang.gallery.Gallery",
                "g",
                root,
                &stamp("$create", "i1"),
            )
            .unwrap();
        assert_eq!(deliver(&made, &mut there, &anyone), []);
        let all = |_: &str| true;
        let held = there
            .get("tl.so.tilo.lang.gallery.Gallery", "g", &all)
            .expect("the root stands");
        assert_eq!(held.scalar("name"), Value::from("Gallery"));
    }

    /// A store that declares no type admits no change it receives: a writer whose surface was
    /// never named there is refused, not taken on trust.
    #[test]
    fn a_store_that_declares_no_type_admits_no_change() {
        use tilo_resource_store::Refusal;
        let mut there = Store::new(crate::WORKSPACE);
        let anyone = |_: &Proposal<'_>| true;
        let made = Store::new(crate::WORKSPACE)
            .put(
                "tl.so.tilo.lang.gallery.Gallery",
                "g",
                Resource {
                    readers: MEMBERS.to_owned(),
                    parent: None,
                    order: None,
                    fields: BTreeMap::from([("name".to_owned(), Cell::One("Gallery".into()))]),
                    read: None,
                },
                &stamp("$create", "i1"),
            )
            .unwrap();
        let refused = deliver(&made, &mut there, &anyone);
        assert!(
            matches!(refused.as_slice(), [Refusal::Undeclared(_)]),
            "{refused:?}"
        );
        let all = |_: &str| true;
        let gallery = "tl.so.tilo.lang.gallery.Gallery";
        assert!(there.get(gallery, "g", &all).is_none());
        let surface = Schema::of_app("so.tilo.test", &super::tilolang_surface());
        there.declare(surface).unwrap();
        assert_eq!(deliver(&made, &mut there, &anyone), []);
        assert!(there.get(gallery, "g", &all).is_some());
    }

    /// A record a field holds is nested in the record holding it, as a collection's items are:
    /// the store admits it under its holder, and the holder's type says it nests that kind.
    #[test]
    fn a_record_a_field_holds_is_admitted_under_its_holder() {
        let holding = Schema::of_app("so.tilo.test", &super::tilolang_holding_surface());
        assert_eq!(
            holding.get("tl.so.tilo.clocks.Clocks").unwrap().nested,
            [(
                "stopwatch".to_owned(),
                "tl.so.tilo.clocks.Stopwatch".to_owned()
            )],
            "the holder's type nests the held kind"
        );
        let mut there = issues();
        there.declare(holding).unwrap();
        there
            .declare(Schema::of_app(
                "so.tilo.test",
                &super::tilolang_held_surface(),
            ))
            .unwrap();
        let anyone = |_: &Proposal<'_>| true;
        let record = |parent: Option<&str>, field: &str, text: &str| Resource {
            readers: MEMBERS.to_owned(),
            parent: parent.map(str::to_owned),
            order: None,
            fields: BTreeMap::from([(field.to_owned(), Cell::One(text.into()))]),
            read: None,
        };
        let mut made = issues();
        let mut changes = made
            .put(
                "tl.so.tilo.clocks.Clocks",
                "c",
                record(None, "name", "Clocks"),
                &stamp("$create", "i1"),
            )
            .unwrap();
        changes.extend(
            made.put(
                "tl.so.tilo.clocks.Stopwatch",
                "s",
                record(Some("c"), "label", "Tea"),
                &stamp("$create", "i2"),
            )
            .unwrap(),
        );
        assert_eq!(deliver(&changes, &mut there, &anyone), []);
        let all = |_: &str| true;
        let held = there
            .get("tl.so.tilo.clocks.Stopwatch", "s", &all)
            .expect("the held record stands");
        assert_eq!(held.scalar("label"), Value::from("Tea"));
    }

    #[test]
    fn a_change_writes_only_what_the_verb_it_names_declares() {
        use tilo_resource_store::Refusal;
        let mut there = issues();
        there
            .declare(Schema::of_app("so.tilo.test", &super::tracker_surface()))
            .unwrap();
        let anyone = |_: &Proposal<'_>| true;
        let comment = |stamp: Stamp, id: &str| {
            let mut fields = BTreeMap::new();
            fields.insert("text".to_owned(), Cell::One("Looks right".into()));
            let resource = Resource {
                readers: MEMBERS.to_owned(),
                parent: None,
                order: None,
                fields,
                read: None,
            };
            // Each from a device of its own, so none is built on another's refusal.
            issues().put("Comment", id, resource, &stamp).unwrap()
        };
        assert_eq!(
            deliver(&comment(stamp("comment", "c1"), "c1"), &mut there, &anyone),
            []
        );
        assert!(matches!(
            deliver(&comment(stamp("rename", "c2"), "c2"), &mut there, &anyone).as_slice(),
            [Refusal::Undeclared(why)] if why.contains("Comment")
        ));
        assert!(matches!(
            deliver(&comment(stamp(tilo_resource_store::FIELD_EDIT, "c3"), "c3"), &mut there, &anyone)
                .as_slice(),
            [Refusal::Undeclared(why)] if why.contains("only sets")
        ));
        assert!(matches!(
            deliver(&comment(Stamp::default(), "c4"), &mut there, &anyone).as_slice(),
            [Refusal::Undeclared(why)] if why.contains("verb")
        ));
        let all = |_: &str| true;
        assert!(there.get("Comment", "c1", &all).is_some());
        assert!(there.get("Comment", "c2", &all).is_none());
    }

    /// An app's record opened empty is founded as created, a verb every schema has and no app
    /// declares: it makes the record and writes nothing in it. A creation that writes is refused,
    /// and a founding that names no verb stays refused.
    #[test]
    fn an_empty_record_is_founded_as_created_and_a_founding_naming_no_verb_is_refused() {
        use tilo_resource_store::{CREATE_VERB, Refusal};
        let mut there = issues();
        there
            .declare(Schema::of_app("so.tilo.test", &super::tracker_surface()))
            .unwrap();
        let anyone = |_: &Proposal<'_>| true;
        let founding = |stamp: Stamp, id: &str, text: Option<&str>| {
            let mut fields = BTreeMap::new();
            if let Some(text) = text {
                fields.insert("text".to_owned(), Cell::One(text.into()));
            }
            let resource = Resource {
                readers: MEMBERS.to_owned(),
                parent: None,
                order: None,
                fields,
                read: None,
            };
            // Each from a device of its own, so none is built on another's refusal.
            issues().put("Comment", id, resource, &stamp).unwrap()
        };
        assert_eq!(
            deliver(
                &founding(stamp(CREATE_VERB, "c1"), "c1", None),
                &mut there,
                &anyone
            ),
            []
        );
        assert!(matches!(
            deliver(&founding(stamp(CREATE_VERB, "c2"), "c2", Some("Smuggled")), &mut there, &anyone)
                .as_slice(),
            [Refusal::Undeclared(why)] if why.contains("only founds")
        ));
        assert!(matches!(
            deliver(&founding(Stamp::default(), "c3", None), &mut there, &anyone).as_slice(),
            [Refusal::Undeclared(why)] if why.contains("verb")
        ));
        let all = |_: &str| true;
        assert!(there.get("Comment", "c1", &all).is_some());
        assert!(there.get("Comment", "c2", &all).is_none());
        assert!(there.get("Comment", "c3", &all).is_none());
    }

    /// A branch keeps the history it copies and adds one step naming the store's branch verb: it
    /// founds the record it carried across, or writes that record's content, and nothing else. A
    /// write merely naming the verb, one that writes a field of the store's own, one touching
    /// another record, or one naming no verb is refused.
    #[test]
    fn a_branch_steps_the_copied_history_and_writes_nothing_else() {
        use automerge::transaction::Transactable as _;
        use tilo_resource_store::{BRANCH_VERB, MOVE_VERB, Refusal};
        let mut there = issues();
        there
            .declare(Schema::of_app("so.tilo.test", &super::tracker_surface()))
            .unwrap();
        let anyone = |_: &Proposal<'_>| true;
        // The step the fork's writer commits, read back as the store reads a change.
        let step = collab_types::document::identity::branch_step("c1", "Comment", "Comment");
        let message = step
            .entry_in(&automerge::AutoCommit::new())
            .expect("an entry");
        let entered = Stamp::of_message(&message).expect("the branch's step");
        assert_eq!(entered.verb, BRANCH_VERB);
        let empty = || Resource {
            readers: MEMBERS.to_owned(),
            parent: None,
            order: None,
            fields: BTreeMap::new(),
            read: None,
        };
        // The record it carried across is founded in the branch's store.
        let founding = issues().put("Comment", "c1", empty(), &entered).unwrap();
        assert_eq!(deliver(&founding, &mut there, &anyone), []);
        // Its content step writes the record's content on that history.
        let mut here = issues();
        let placed = here
            .put("Comment", "c2", empty(), &stamp(MOVE_VERB, "i1"))
            .unwrap();
        send(&placed, &mut there);
        let ((), carried) = here
            .edit_content("Comment", "c2", &entered, |tx, root| {
                tx.put(root, "text", "Ada").map(drop)
            })
            .unwrap();
        assert_eq!(
            deliver(&[carried.expect("a change")], &mut there, &anyone),
            []
        );
        // A field of the store's own is no step of a branch's.
        let field = here
            .put(
                "Comment",
                "c2",
                Resource {
                    readers: MEMBERS.to_owned(),
                    parent: None,
                    order: None,
                    fields: BTreeMap::from([("text".to_owned(), Cell::One("Smuggled".into()))]),
                    read: None,
                },
                &entered,
            )
            .unwrap();
        assert!(matches!(
            deliver(&field, &mut there, &anyone).as_slice(),
            [Refusal::Undeclared(why)] if why.contains("carries")
        ));
        // One step names one record, never two.
        {
            use automerge::{ObjType, ROOT};
            let mut two = automerge::AutoCommit::new();
            for id in ["c3", "c4"] {
                let held = two
                    .put_object(ROOT, format!("r:{id}"), ObjType::Map)
                    .unwrap();
                two.put(&held, "k", "Comment").unwrap();
            }
            two.commit_with(automerge::transaction::CommitOptions::default().with_message(message));
            let pair = Written {
                doc: "*/Comment#7".to_owned(),
                readers: MEMBERS.to_owned(),
                change: two.get_last_local_change().unwrap(),
            };
            assert!(matches!(
                deliver(&[pair], &mut there, &anyone).as_slice(),
                [Refusal::Undeclared(why)] if why.contains("one record")
            ));
        }
        // A write that merely names the verb is no branch step.
        let bare = here
            .edit_content("Comment", "c2", &stamp(BRANCH_VERB, "i2"), |tx, root| {
                tx.put(root, "text", "Grace").map(drop)
            })
            .unwrap()
            .1
            .expect("a change");
        assert!(matches!(
            deliver(&[bare], &mut there, &anyone).as_slice(),
            [Refusal::Undeclared(why)] if why.contains("only admits the step")
        ));
        // A write naming no verb stays refused.
        let unnamed = issues()
            .put("Comment", "c5", empty(), &Stamp::default())
            .unwrap();
        assert!(matches!(
            deliver(&unnamed, &mut there, &anyone).as_slice(),
            [Refusal::Undeclared(why)] if why.contains("verb")
        ));
    }

    /// The store's origin write names no app: what an outside service said lands as a change of
    /// the platform's, writing any field or content of a kind an origin declares, as the move
    /// places one of any kind. It is declared once, in every schema, and a surface that names it
    /// adds nothing to it: a change whose entry names an action is an app action's, and is
    /// refused, so no app gets the platform's write by declaring the verb its own.
    #[test]
    fn the_origins_write_lands_in_an_origin_kind_and_no_app_action_makes_it() {
        use tilo_resource_store::{ORIGIN_VERB, Refusal};
        let anyone = |_: &Proposal<'_>| true;
        // A store judging verbs, whose surface names the origin's verb its own: what an app
        // declaring it would publish. The kind an origin keeps is declared as its own.
        let mut origin_kind = record_type(ISSUE);
        origin_kind.origin = Some("imap.issue".to_owned());
        let mut there = Store::new(crate::WORKSPACE);
        there
            .declare(Schema {
                types: vec![origin_kind, record_type("gallery.Item")],
                verbs: vec![tilo_resource_store::Verb {
                    name: ORIGIN_VERB.to_owned(),
                    writes: BTreeMap::from([(
                        ISSUE.to_owned(),
                        tilo_resource_store::Writes::default(),
                    )]),
                    ..tilo_resource_store::Verb::default()
                }],
                ..Schema::default()
            })
            .unwrap();
        // What the origin says lands: a declared kind, its declared fields.
        let landed = issues()
            .put(
                ISSUE,
                "o1",
                resource("board", "o0", "Imported", "open"),
                &stamp(ORIGIN_VERB, "i1"),
            )
            .unwrap();
        assert_eq!(deliver(&landed, &mut there, &anyone), []);
        assert!(
            there.get(ISSUE, "o1", &|_: &str| true).is_some(),
            "the import is a record of the store"
        );
        // An ordinary app action names the action it is, in its entry: a change that does is no
        // origin's, whichever name it stamps, and the surface declaring the verb adds nothing.
        let mut app_action = stamp(ORIGIN_VERB, "i2");
        app_action.context = Some(Box::new(tilo_actions::ActionContext {
            what: Some(tilo_actions::Did::verb(
                tilo_actions::ActionKey::new("so.tilo.tasks", "tl.so.tilo.tasks.Task", ORIGIN_VERB),
                [],
            )),
            ..tilo_actions::ActionContext::default()
        }));
        let smuggled = issues()
            .put(
                ISSUE,
                "o2",
                resource("board", "o1", "Smuggled", "open"),
                &app_action,
            )
            .unwrap();
        assert!(matches!(
            deliver(&smuggled, &mut there, &anyone).as_slice(),
            [Refusal::Undeclared(why)] if why.contains("no action makes it")
        ));
        // A kind the store declares, that no origin keeps, is no origin's to write either.
        let not_origin = issues()
            .put(
                "gallery.Item",
                "o3",
                resource("board", "o2", "Typed", "open"),
                &stamp(ORIGIN_VERB, "i3"),
            )
            .unwrap();
        assert!(matches!(
            deliver(&not_origin, &mut there, &anyone).as_slice(),
            [Refusal::Undeclared(why)] if why.contains("no origin's kind")
        ));
        // A kind the store does not declare is no origin's to write.
        let unknown = issues()
            .put(
                "gallery.Unknown",
                "o4",
                resource("board", "o3", "Elsewhere", "open"),
                &stamp(ORIGIN_VERB, "i4"),
            )
            .unwrap();
        assert!(matches!(
            deliver(&unknown, &mut there, &anyone).as_slice(),
            [Refusal::Undeclared(why)] if why.contains("gallery.Unknown")
        ));
    }

    /// A record's founding is derived within the store's workspace: the same record's founding
    /// in another workspace, made alike by every holder there, is no founding of this one's, so
    /// two workspaces never hold one change.
    #[test]
    fn a_founding_derived_in_another_workspace_is_refused() {
        use collab_types::document::founding::{Scope, structure};
        use tilo_resource_store::{MOVE_VERB, Refusal, content_id};
        let schema = Schema::of_app("so.tilo.test", &super::tracker_surface());
        let containers = schema.get("Comment").unwrap().founding.clone();
        let mut there = issues();
        there.declare(schema).unwrap();
        let anyone = |_: &Proposal<'_>| true;
        let empty = Resource {
            readers: MEMBERS.to_owned(),
            parent: None,
            order: None,
            fields: BTreeMap::new(),
            read: None,
        };
        let placed = issues()
            .put("Comment", "c1", empty, &stamp(MOVE_VERB, "i1"))
            .unwrap();
        send(&placed, &mut there);
        let founded_in = |workspace| {
            let scope = Scope {
                workspace,
                kind: "Comment",
                id: "c1",
            };
            vec![Written {
                doc: content_id(MEMBERS, "Comment", "c1"),
                readers: MEMBERS.to_owned(),
                change: structure(scope, &containers).unwrap(),
            }]
        };
        assert!(matches!(
            deliver(&founded_in("another-workspace"), &mut there, &anyone).as_slice(),
            [Refusal::Underived(why)] if why.contains("not the one its kind derives")
        ));
        assert_eq!(
            deliver(&founded_in(crate::WORKSPACE), &mut there, &anyone),
            []
        );
    }

    /// A record's step to a storage version names the store's migration verb, which no app
    /// declares: any member's copy of it is admitted only when it is the step its kind and id
    /// derive for that version, up to the version its type stands at. The app's rewrite of its
    /// content for a version names the same verb and is decided as any write of the record's, by
    /// who may write it. A write naming no verb stays refused.
    #[test]
    fn a_migration_is_the_derived_step_or_a_rewrite_by_who_may_write() {
        use automerge::transaction::Transactable as _;
        use tilo_resource_store::{MOVE_VERB, Refusal, content_id};
        let schema = Schema::of_app("so.tilo.test", &super::tracker_surface());
        let containers = schema.get("Comment").unwrap().founding.clone();
        let comment = collab_types::document::founding::Scope {
            workspace: crate::WORKSPACE,
            kind: "Comment",
            id: "c1",
        };
        let mut there = issues();
        there.declare(schema).unwrap();
        let anyone = |_: &Proposal<'_>| true;
        let nobody = |_: &Proposal<'_>| false;
        let empty = Resource {
            readers: MEMBERS.to_owned(),
            parent: None,
            order: None,
            fields: BTreeMap::new(),
            read: None,
        };
        let placed = issues()
            .put("Comment", "c1", empty, &stamp(MOVE_VERB, "i1"))
            .unwrap();
        send(&placed, &mut there);
        let made = |doc: &mut automerge::AutoCommit, options| {
            let hash = doc.commit_with(options).unwrap();
            doc.get_change_by_hash(&hash).unwrap()
        };
        let content = |change: automerge::Change| Written {
            doc: content_id(MEMBERS, "Comment", "c1"),
            readers: MEMBERS.to_owned(),
            change,
        };
        let chain = collab_types::document::founding::chain(comment, 1, &containers).unwrap();
        let [founding, step] = <[automerge::Change; 2]>::try_from(chain.clone()).unwrap();
        assert_eq!(
            step.hash(),
            collab_types::document::founding::migrate(comment, 1, &containers)
                .unwrap()
                .hash()
        );
        assert_eq!(deliver(&[content(founding)], &mut there, &anyone), []);
        // The derived step is admitted, whoever sends it.
        assert_eq!(deliver(&[content(step.clone())], &mut there, &nobody), []);
        let chained: Vec<u8> = chain
            .iter()
            .flat_map(|change| change.raw_bytes().to_vec())
            .collect();
        let mut held = automerge::AutoCommit::load(&chained).unwrap();
        // A step of another making, though it names the verb and the version, is refused.
        let mut forged = held.fork();
        forged.put(automerge::ROOT, "text", "Forged").unwrap();
        let forged = made(
            &mut forged,
            automerge::transaction::CommitOptions::default()
                .with_message(step.message().unwrap().to_owned())
                .with_time(0),
        );
        assert!(matches!(
            deliver(&[content(forged)], &mut there, &anyone).as_slice(),
            [Refusal::Underived(why)] if why.contains("not the one its kind derives")
        ));
        // A step to a version the type does not stand at is refused.
        let beyond = collab_types::document::founding::migrate(comment, 2, &containers).unwrap();
        assert!(matches!(
            deliver(&[content(beyond)], &mut there, &anyone).as_slice(),
            [Refusal::Undeclared(why)] if why.contains("no storage version")
        ));
        // The app's rewrite for the version is decided by who may write the record.
        let rewrite = tilo_actions::ActionContext {
            change: tilo_actions::ChangeKind::Housekeeping,
            ..tilo_actions::ActionContext::for_resource("c1", "Comment", "Comment").with_described(
                tilo_actions::Described::new(tilo_actions::Did::history(
                    tilo_actions::HistoryOp::Migrate {
                        to: 1,
                        rewrite: true,
                    },
                    0,
                    None,
                )),
            )
        };
        let mut rewritten = held.fork();
        rewritten.put(automerge::ROOT, "text", "Ada").unwrap();
        let options = automerge::transaction::CommitOptions::default().with_time(0);
        let options = options.with_message(rewrite.entry_in(&rewritten).unwrap());
        let rewrite_change = made(&mut rewritten, options);
        assert_eq!(
            deliver(&[content(rewrite_change.clone())], &mut there, &nobody),
            [Refusal::NotPermitted(
                "its author may not make it".to_owned()
            )]
        );
        assert_eq!(deliver(&[content(rewrite_change)], &mut there, &anyone), []);
        // A write of the record's content naming no verb stays refused.
        let mut unnamed = held.fork();
        unnamed.put(automerge::ROOT, "text", "Grace").unwrap();
        let unnamed = made(
            &mut unnamed,
            automerge::transaction::CommitOptions::default(),
        );
        assert!(matches!(
            deliver(&[content(unnamed)], &mut there, &anyone).as_slice(),
            [Refusal::Undeclared(why)] if why.contains("verb")
        ));
    }

    /// A change that rewrites the record's unit index in the step that takes its notices is
    /// refused by the store that receives it: the index is read before the change, so the step
    /// counts as writing every unit the record kept, the notices among them, which a direct edit
    /// may not write. A direct edit of the record alone is still admitted.
    #[test]
    fn a_change_that_rewrites_the_unit_index_is_refused_by_the_receiving_store() {
        use automerge::transaction::Transactable as _;
        use automerge::{AutoCommit, ObjType, ROOT, ReadDoc as _};
        use tilo_resource_store::{Refusal, content_id};

        let doc_id = content_id(MEMBERS, "test.notice-board", "b");
        let mut body = AutoCommit::new();
        let index = body
            .put_object(ROOT, collab_types::units::UNIT_INDEX, ObjType::List)
            .unwrap();
        body.insert(&index, 0, "notices/*").unwrap();
        let notices = body.put_object(ROOT, "notices", ObjType::Map).unwrap();
        let notice = body.put_object(&notices, "n1", ObjType::Map).unwrap();
        body.put(&notice, "title", "a notice").unwrap();
        body.put(ROOT, "value", "seed").unwrap();
        body.commit_with(
            automerge::transaction::CommitOptions::default()
                .with_message(tilo_actions::FrameworkChange::Genesis.change_message()),
        );
        let bytes = body.save();
        let holder = || {
            let mut store = issues();
            store
                .declare(Schema::of_app(
                    "so.tilo.test",
                    &super::notice_board_surface(),
                ))
                .unwrap();
            store.load(&doc_id, &bytes).unwrap();
            store
        };
        let anyone = |_: &Proposal<'_>| true;
        let written = |body: &mut AutoCommit, stamped: Stamp, write: &dyn Fn(&mut AutoCommit)| {
            write(body);
            let hash = body
                .commit_with(
                    automerge::transaction::CommitOptions::default()
                        .with_message(stamped.message()),
                )
                .unwrap();
            Written {
                doc: doc_id.clone(),
                readers: MEMBERS.to_owned(),
                change: body.get_change_by_hash(&hash).unwrap(),
            }
        };

        // A direct edit that writes the record alone is admitted.
        let mut there = holder();
        let plain = written(&mut body.fork(), stamp("type", "i1"), &|body| {
            body.put(ROOT, "value", "another").unwrap();
        });
        assert_eq!(deliver(&[plain], &mut there, &anyone), []);

        // One that retargets the index at a unit the record has not, then takes the notices,
        // writes every unit the record kept.
        let mut there = holder();
        let forged = written(&mut body.fork(), stamp("type", "i2"), &|body| {
            let Some((automerge::Value::Object(ObjType::List), index)) =
                body.get(ROOT, collab_types::units::UNIT_INDEX).unwrap()
            else {
                panic!("the record keeps its units")
            };
            body.put(&index, 0usize, "elsewhere/*").unwrap();
            body.delete(ROOT, "notices").unwrap();
        });
        let refused = deliver(&[forged], &mut there, &anyone);
        assert!(
            matches!(refused.as_slice(), [Refusal::Undeclared(why)] if why.contains("notices")),
            "the write of the notices is refused, not {refused:?}"
        );
        let held = there.document(&doc_id).expect("the record stands");
        let (automerge::Value::Object(ObjType::Map), notices) = held
            .get(ROOT, "notices")
            .unwrap()
            .expect("the notices stand")
        else {
            panic!("the notices are a map")
        };
        assert_eq!(held.length(&notices), 1, "the notice is still there");
    }

    /// A record that kept no unit index is judged by the units its kind declares, not by the
    /// index a change brings: a change that brings a forged index and writes the notices is
    /// refused, as one that brings the honest index and writes them is, and the record keeps
    /// its notices.
    #[test]
    fn a_forged_index_on_a_record_that_kept_none_is_refused_by_the_store() {
        use automerge::transaction::Transactable as _;
        use automerge::{AutoCommit, ObjType, ROOT, ReadDoc as _};
        use tilo_resource_store::{Refusal, content_id};

        let doc_id = content_id(MEMBERS, "test.notice-board", "b");
        let mut body = AutoCommit::new();
        let notices = body.put_object(ROOT, "notices", ObjType::Map).unwrap();
        let notice = body.put_object(&notices, "n1", ObjType::Map).unwrap();
        body.put(&notice, "title", "a notice").unwrap();
        body.put(ROOT, "value", "seed").unwrap();
        body.commit_with(
            automerge::transaction::CommitOptions::default()
                .with_message(tilo_actions::FrameworkChange::Genesis.change_message()),
        );
        let bytes = body.save();
        let holder = || {
            let mut store = issues();
            store
                .declare(Schema::of_app(
                    "so.tilo.test",
                    &super::notice_board_surface(),
                ))
                .unwrap();
            store.load(&doc_id, &bytes).unwrap();
            store
        };
        let anyone = |_: &Proposal<'_>| true;
        let written = |body: &mut AutoCommit, write: &dyn Fn(&mut AutoCommit)| {
            write(body);
            let hash = body
                .commit_with(
                    automerge::transaction::CommitOptions::default()
                        .with_message(stamp("type", "i1").message()),
                )
                .unwrap();
            Written {
                doc: doc_id.clone(),
                readers: MEMBERS.to_owned(),
                change: body.get_change_by_hash(&hash).unwrap(),
            }
        };
        for index in ["elsewhere/*", "notices/*"] {
            let mut there = holder();
            let forged = written(&mut body.fork(), &|body| {
                let list = body
                    .put_object(ROOT, collab_types::units::UNIT_INDEX, ObjType::List)
                    .unwrap();
                body.insert(&list, 0, index).unwrap();
                let Some((automerge::Value::Object(ObjType::Map), notices)) =
                    body.get(ROOT, "notices").unwrap()
                else {
                    panic!("the notices are a map")
                };
                let notice = body.put_object(&notices, "n2", ObjType::Map).unwrap();
                body.put(&notice, "title", "a notice no verb wrote")
                    .unwrap();
            });
            let refused = deliver(&[forged], &mut there, &anyone);
            assert!(
                matches!(refused.as_slice(), [Refusal::Undeclared(why)] if why.contains("notices")),
                "the write of the notices is refused with the {index} index, not {refused:?}"
            );
            let held = there.document(&doc_id).expect("the record stands");
            let (automerge::Value::Object(ObjType::Map), notices) = held
                .get(ROOT, "notices")
                .unwrap()
                .expect("the notices stand")
            else {
                panic!("the notices are a map")
            };
            assert_eq!(held.length(&notices), 1, "no notice was written");
            assert!(
                held.get(ROOT, collab_types::units::UNIT_INDEX)
                    .unwrap()
                    .is_none(),
                "the forged index is never written"
            );
        }
    }

    /// A verb declaring no unit of a kind it writes (a nested kind another surface declares)
    /// may write that kind's record unit and its outboxes, and no unit beside them: the store
    /// refuses a write of the nested kind's unit, as a peer refuses a unit outside the claim's
    /// footprint.
    #[test]
    fn a_verb_declaring_no_units_of_a_kind_writes_only_its_record() {
        use automerge::transaction::Transactable as _;
        use automerge::{AutoCommit, ObjType, ROOT};
        use tilo_resource_store::{Refusal, content_id};

        let doc_id = content_id(MEMBERS, "test.inner", "b");
        let mut body = AutoCommit::new();
        // The record keeps its extra's items as units, as its kind declares them.
        let units = body
            .put_object(ROOT, collab_types::units::UNIT_INDEX, ObjType::List)
            .unwrap();
        body.insert(&units, 0, "extra/*").unwrap();
        let extra = body.put_object(ROOT, "extra", ObjType::Map).unwrap();
        let entry = body.put_object(&extra, "e1", ObjType::Map).unwrap();
        body.put(&entry, "text", "one").unwrap();
        body.put(ROOT, "value", "seed").unwrap();
        body.commit_with(
            automerge::transaction::CommitOptions::default()
                .with_message(tilo_actions::FrameworkChange::Genesis.change_message()),
        );
        let bytes = body.save();

        let holder = || {
            let mut store = issues();
            store
                .declare(Schema::of_app("so.tilo.test", &super::outer_surface()))
                .unwrap();
            store
                .declare(Schema::of_app("so.tilo.test", &super::inner_surface()))
                .unwrap();
            store.load(&doc_id, &bytes).unwrap();
            store
        };
        let anyone = |_: &Proposal<'_>| true;
        let mut there = holder();
        let mut forked = body.fork();
        forked.put(&entry, "text", "two").unwrap();
        let hash = forked
            .commit_with(
                automerge::transaction::CommitOptions::default()
                    .with_message(stamp("act", "i1").message()),
            )
            .unwrap();
        let written = Written {
            doc: doc_id.clone(),
            readers: MEMBERS.to_owned(),
            change: forked.get_change_by_hash(&hash).unwrap(),
        };
        let refused = deliver(&[written], &mut there, &anyone);
        assert!(
            matches!(refused.as_slice(), [Refusal::Undeclared(why)] if why.contains("extra")),
            "the nested kind's unit is refused, not {refused:?}"
        );

        // The record unit alone is the verb's to write.
        let mut there = holder();
        let mut forked = body.fork();
        forked.put(ROOT, "value", "another").unwrap();
        let hash = forked
            .commit_with(
                automerge::transaction::CommitOptions::default()
                    .with_message(stamp("act", "i2").message()),
            )
            .unwrap();
        let written = Written {
            doc: doc_id,
            readers: MEMBERS.to_owned(),
            change: forked.get_change_by_hash(&hash).unwrap(),
        };
        assert_eq!(deliver(&[written], &mut there, &anyone), []);
    }

    /// Two devices whose workspace knows a type at versions 1 and 2, the newer only adding a
    /// field: each writes the fields of its own version and keeps the other's, the newer
    /// device's step reaches the older's store as the one it derives itself, and both stores
    /// come out at the same heads.
    #[test]
    fn two_devices_on_different_type_versions_keep_one_records_fields_and_its_step() {
        use tilo_resource_store::{Expected, Field, content_id};
        // The type the helpers declare, at version 2: `due` alone is added.
        let mut two = record_type(ISSUE);
        for field in &mut two.fields {
            field.value = Expected::Any;
        }
        two.version = 2;
        two.fields.push(Field {
            name: "due".to_owned(),
            kind: FieldKind::Scalar,
            value: Expected::Any,
            optional: true,
            merges: false,
        });
        let declares_two = |store: &mut Store| {
            store
                .declare(Schema {
                    types: vec![two.clone()],
                    ..Schema::default()
                })
                .expect("version 2 only adds `due`");
        };
        let mut older = issues();
        declares_two(&mut older);
        let mut newer = issues();
        declares_two(&mut newer);
        let anyone = |_: &Proposal<'_>| true;

        // The record both devices read.
        let seeded = put(&mut older, "a", resource("board", "a0", "Draft", "open"));
        send(&seeded, &mut newer);

        // Its content's chain: the founding and a step to each version, derived alike.
        let chain = older
            .founding(ISSUE, "a")
            .expect("the type is declared")
            .expect("a type with a chain");
        assert_eq!(chain.len(), 3, "the founding and a step to each version");
        let content = content_id(MEMBERS, ISSUE, "a");
        let carried = |change: automerge::Change| Written {
            doc: content.clone(),
            readers: MEMBERS.to_owned(),
            change,
        };
        for store in [&mut older, &mut newer] {
            for change in &chain {
                assert_eq!(deliver(&[carried(change.clone())], store, &anyone), []);
            }
        }
        let heads = |store: &Store| {
            store
                .document(&content)
                .map(automerge::Automerge::get_heads)
        };
        assert_eq!(heads(&older), heads(&newer), "the chain converges");

        // Each device writes the fields of its own version: both are kept.
        let from_older = put(&mut older, "a", resource("board", "a0", "Draft", "done"));
        let with_due = Resource {
            readers: MEMBERS.to_owned(),
            parent: Some("board".to_owned()),
            order: Some("a0".to_owned()),
            fields: BTreeMap::from([("due".to_owned(), Cell::One("2026-12-01".into()))]),
            read: None,
        };
        let from_newer = put(&mut newer, "a", with_due);
        send(&from_older, &mut newer);
        send(&from_newer, &mut older);
        let everyone = |_: &str| true;
        let found = |store: &Store, field: &str, value: &str| {
            listed(
                store,
                &Query::of(ISSUE, 10).filter(Filter::Is(field.to_owned(), value.into())),
                &everyone,
            )
        };
        for store in [&older, &newer] {
            assert_eq!(found(store, "state", "done"), ["a"]);
            assert_eq!(found(store, "due", "2026-12-01"), ["a"]);
        }
        let written = from_older[0].doc.clone();
        let heads = |store: &Store| {
            store
                .document(&written)
                .map(automerge::Automerge::get_heads)
        };
        assert_eq!(heads(&older), heads(&newer), "both stores converge");
    }

    /// A checkpoint, a description and a link are verbs every schema has: a change that writes
    /// nothing, by someone who may write the document, saying little. One that writes, says too
    /// much, comes from someone who may not write, or names a verb nobody declared is refused.
    #[test]
    fn a_history_verb_writes_nothing_and_says_little() {
        use tilo_resource_store::{MAX_MARK_ARGS, Refusal};
        let tracker = || {
            let mut store = issues();
            store
                .declare(Schema::of_app("so.tilo.test", &super::tracker_surface()))
                .unwrap();
            store
        };
        let mut here = tracker();
        let mut there = tracker();
        let anyone = |_: &Proposal<'_>| true;
        let mut fields = BTreeMap::new();
        fields.insert("text".to_owned(), Cell::One("Looks right".into()));
        let comment = Resource {
            readers: MEMBERS.to_owned(),
            parent: None,
            order: None,
            fields,
            read: None,
        };
        let made = here
            .put("Comment", "c1", comment.clone(), &stamp("comment", "c1"))
            .unwrap();
        assert_eq!(deliver(&made, &mut there, &anyone), []);
        let marked = |verb: &str, args: Vec<serde_json::Value>| Stamp {
            args,
            ..stamp(verb, &format!("{verb}-mark"))
        };

        // A checkpoint names the version it stands at, and every holder takes it.
        let checkpoint = here
            .mark(
                "Comment",
                "c1",
                &marked("checkpoint", vec!["Reviewed".into()]),
            )
            .unwrap();
        assert_eq!(checkpoint.change.len(), 0, "a checkpoint writes nothing");
        assert_eq!(
            deliver(std::slice::from_ref(&checkpoint), &mut there, &anyone),
            []
        );
        for verb in ["describe", "link"] {
            let mark = here
                .mark("Comment", "c1", &marked(verb, vec!["said".into()]))
                .unwrap();
            assert_eq!(
                deliver(&[mark], &mut there, &anyone),
                [],
                "{verb} is declared"
            );
        }

        // Someone who may only read the document is refused, as for any write of it.
        let reader_only = |_: &Proposal<'_>| false;
        let mut guarded = tracker();
        assert_eq!(deliver(&made, &mut guarded, &anyone), []);
        assert!(matches!(
            deliver(&[checkpoint], &mut guarded, &reader_only).as_slice(),
            [Refusal::NotPermitted(_)]
        ));

        // A history verb that writes is refused, whatever it writes.
        let writes = tracker()
            .put(
                "Comment",
                "c2",
                comment,
                &marked("checkpoint", vec!["x".into()]),
            )
            .unwrap();
        assert!(matches!(
            deliver(&writes, &mut there, &anyone).as_slice(),
            [Refusal::Undeclared(why)] if why.contains("writes nothing")
        ));

        // One that says more than a history verb may is refused.
        let long = "x".repeat(MAX_MARK_ARGS);
        // Each from a device of its own that holds the comment, so none is built on another's
        // refusal.
        let holding = || {
            let mut store = tracker();
            assert_eq!(deliver(&made, &mut store, &anyone), []);
            store
        };
        let oversized = holding()
            .mark("Comment", "c1", &marked("describe", vec![long.into()]))
            .unwrap();
        assert!(matches!(
            deliver(&[oversized], &mut there, &anyone).as_slice(),
            [Refusal::Undeclared(why)] if why.contains("at most")
        ));

        // A verb nobody declared stays refused, even writing nothing.
        let nobodys = holding()
            .mark("Comment", "c1", &marked("bless", Vec::new()))
            .unwrap();
        assert!(matches!(
            deliver(&[nobodys], &mut there, &anyone).as_slice(),
            [Refusal::Undeclared(why)] if why.contains("no verb `bless`")
        ));
    }

    #[test]
    fn a_change_the_declared_types_do_not_allow_is_refused() {
        use tilo_resource_store::{Expected, Field, FieldKind, Refusal, Schema, Type};
        let field = |name: &str, kind, value, optional| Field {
            name: name.to_owned(),
            kind,
            value,
            optional,
            merges: false,
        };
        let schema = Schema {
            types: vec![Type {
                name: ISSUE.to_owned(),
                fields: vec![
                    field("title", FieldKind::Scalar, Expected::Text, false),
                    field(
                        "state",
                        FieldKind::Scalar,
                        Expected::OneOf(vec!["open".into(), "done".into()]),
                        false,
                    ),
                    field("labels", FieldKind::Set, Expected::Text, true),
                ],
                nested: Vec::new(),
                live: None,
                founding: Vec::new(),
                origin: None,
                version: 1,
            }],
            ..Schema::default()
        };
        let mut here = issues();
        let mut there = issues();
        there.declare(schema).unwrap();
        let anyone = |_: &Proposal<'_>| true;
        let made = put(&mut here, "a", resource("board", "a0", "First", "open"));
        assert!(deliver(&made, &mut there, &anyone).is_empty());
        // Each written by another device, each into a document of its own, so neither is built
        // on the other's refusal.
        let lost = put(
            &mut issues(),
            "b",
            resource("sprint", "a1", "Second", "lost"),
        );
        assert!(matches!(
            deliver(&lost, &mut there, &anyone).as_slice(),
            [Refusal::Undeclared(why)] if why.contains("state")
        ));
        let mut secret = resource("column", "a2", "Third", "open");
        secret
            .fields
            .insert("secret".to_owned(), Cell::One(1.into()));
        let secret = put(&mut issues(), "c", secret);
        assert!(matches!(
            deliver(&secret, &mut there, &anyone).as_slice(),
            [Refusal::Undeclared(why)] if why.contains("secret")
        ));
        assert_eq!(there.count(ISSUE, &[], &|_| true), 1);
    }

    /// A sealed write is decided, by members without its key, by the kinds of the records it
    /// claims to write. Every holder that opens it reads those kinds itself, at the change's own
    /// earlier changes, so all of them read the same: two holders refuse the same lying edit
    /// alike and keep the record exactly as it was, and a third takes it claimed truly. The kind
    /// of an edit after the record's first write comes from the record, never from the change.
    #[test]
    fn a_change_claiming_other_kinds_than_it_writes_is_refused_alike_by_every_holder() {
        use tilo_resource_store::Refusal;
        let ty = |name: &str| record_type(name);
        let schema = Schema {
            types: vec![ty(ISSUE), ty("Comment")],
            ..Schema::default()
        };
        let mut here = Store::new(crate::WORKSPACE);
        let mut holders = [
            Store::new(crate::WORKSPACE),
            Store::new(crate::WORKSPACE),
            Store::new(crate::WORKSPACE),
        ];
        let made = put(&mut here, "a", resource("board", "a0", "Draft", "open"));
        for holder in &mut holders {
            holder.declare(schema.clone()).unwrap();
            send(&made, holder);
        }
        let edited = put(&mut here, "a", resource("board", "a0", "Final", "done"));
        let [edit] = edited.as_slice() else {
            panic!("one change of one document: {edited:?}");
        };
        let truly = here.written_kinds(edit);
        assert_eq!(truly, BTreeSet::from([ISSUE.to_owned()]));
        let claiming = |kinds: &BTreeSet<String>| {
            vec![Received {
                change: edit.change.clone(),
                author: [7; 32],
                claimed: Some(kinds.clone()),
            }]
        };
        let lie = BTreeSet::from(["Comment".to_owned()]);
        let all = |_: &str| true;
        let [first, second, third] = &mut holders;
        for holder in [first, second] {
            let before = (
                holder.document(&edit.doc).expect("held").save(),
                holder.get(ISSUE, "a", &all).cloned(),
            );
            let refused = holder
                .receive(
                    &edit.doc,
                    &edit.readers,
                    claiming(&lie),
                    &|_: &Proposal<'_>| true,
                )
                .unwrap();
            assert!(
                matches!(refused.as_slice(), [(_, Refusal::Misclaimed(why))] if why.contains(ISSUE) && why.contains("Comment")),
                "{refused:?}"
            );
            let after = (
                holder.document(&edit.doc).expect("held").save(),
                holder.get(ISSUE, "a", &all).cloned(),
            );
            assert_eq!(
                after, before,
                "a refused change leaves the record as it was"
            );
        }
        let refused = third
            .receive(
                &edit.doc,
                &edit.readers,
                claiming(&truly),
                &|_: &Proposal<'_>| true,
            )
            .unwrap();
        assert_eq!(refused, []);
        assert_eq!(
            third
                .get(ISSUE, "a", &all)
                .map(|held| held.fields.get("title").cloned()),
            Some(Some(Cell::One("Final".into())))
        );
    }

    /// A change of a record's kind takes it out of its old kind and into the new one: it claims
    /// both, and the verb it names must write both. One that writes only the new kind is refused,
    /// and so is a claim of only the new kind; one that writes both is taken.
    #[test]
    fn a_change_of_a_records_kind_is_refused_where_its_old_kind_does_not_allow_it() {
        use tilo_resource_store::{Verb, Writes};
        let ty = |name: &str| record_type(name);
        let verb = |name: &str, kinds: &[&str]| Verb {
            name: name.to_owned(),
            writes: kinds
                .iter()
                .map(|kind| ((*kind).to_owned(), Writes::default()))
                .collect(),
            nested: BTreeSet::new(),
            ..Verb::default()
        };
        let schema = Schema {
            kind: String::new(),
            types: vec![ty(ISSUE), ty("Comment")],
            verbs: vec![
                verb("reply", &["Comment"]),
                verb("convert", &[ISSUE, "Comment"]),
            ],
            readers: BTreeMap::new(),
            queues: BTreeMap::new(),
            units: BTreeMap::new(),
            owners: BTreeMap::new(),
            ..Schema::default()
        };
        let mut here = Store::new(crate::WORKSPACE);
        let mut holders = [
            Store::new(crate::WORKSPACE),
            Store::new(crate::WORKSPACE),
            Store::new(crate::WORKSPACE),
        ];
        let made = put(&mut here, "a", resource("board", "a0", "Draft", "open"));
        for holder in &mut holders {
            // The record's first write names no verb: it is taken by the types alone, and the
            // verbs judge what comes after it.
            holder
                .declare(Schema {
                    types: schema.types.clone(),
                    ..Schema::default()
                })
                .unwrap();
            send(&made, holder);
            holder.declare(schema.clone()).unwrap();
        }
        let retyped = |verb: &str| {
            let mut doc = here.document(&made[0].doc).expect("held").clone();
            doc.set_actor(automerge::ActorId::from([9_u8; 16].as_slice()));
            let mut tx = doc.transaction();
            let (_, record) = automerge::ReadDoc::get(&tx, automerge::ROOT, "r:a")
                .unwrap()
                .expect("the record");
            automerge::transaction::Transactable::put(&mut tx, &record, "k", "Comment").unwrap();
            tx.commit_with(
                automerge::transaction::CommitOptions::default()
                    .with_message(stamp(verb, verb).message()),
            );
            Written {
                doc: made[0].doc.clone(),
                readers: made[0].readers.clone(),
                change: doc.get_last_local_change().expect("the change"),
            }
        };
        let deliver_claiming = |holder: &mut Store, write: &Written, kinds: &BTreeSet<String>| {
            holder
                .receive(
                    &write.doc,
                    &write.readers,
                    vec![Received {
                        change: write.change.clone(),
                        author: [7; 32],
                        claimed: Some(kinds.clone()),
                    }],
                    &|_: &Proposal<'_>| true,
                )
                .unwrap()
        };
        let both = BTreeSet::from(["Comment".to_owned(), ISSUE.to_owned()]);
        let (reply, convert) = (retyped("reply"), retyped("convert"));
        assert_eq!(here.written_kinds(&reply), both);
        let [first, second, third] = &mut holders;
        let only_new = BTreeSet::from(["Comment".to_owned()]);
        let refused = deliver_claiming(first, &convert, &only_new);
        assert!(
            matches!(refused.as_slice(), [(_, Refusal::Misclaimed(_))]),
            "{refused:?}"
        );
        let refused = deliver_claiming(second, &reply, &both);
        assert!(
            matches!(refused.as_slice(), [(_, Refusal::Undeclared(why))] if why.contains("writes no `Issue`")),
            "{refused:?}"
        );
        let all = |_: &str| true;
        for holder in [&*first, &*second] {
            assert!(holder.get(ISSUE, "a", &all).is_some(), "still an issue");
        }
        assert_eq!(deliver_claiming(third, &convert, &both), []);
        assert!(third.get("Comment", "a", &all).is_some(), "now a comment");
    }

    #[test]
    fn two_devices_starting_one_document_at_once_both_keep_what_they_wrote() {
        let mut here = issues();
        let mut there = issues();
        let mine = put(&mut here, "a", resource("board", "a0", "Mine", "open"));
        let theirs = put(&mut there, "b", resource("board", "a1", "Theirs", "open"));
        assert_eq!(mine[0].doc, theirs[0].doc, "one document, started twice");
        send(&theirs, &mut here);
        send(&mine, &mut there);
        for store in [&here, &there] {
            assert_eq!(listed(store, &Query::of(ISSUE, 10), &anyone), ["a", "b"]);
        }
    }

    #[test]
    fn a_change_that_arrives_before_the_one_it_is_built_on_waits_for_it() {
        let mut here = issues();
        let mut there = issues();
        let anyone = |_: &Proposal<'_>| true;
        let first = put(&mut here, "a", resource("board", "a0", "First", "open"));
        let second = put(&mut here, "a", resource("board", "a0", "First", "done"));
        assert!(deliver(&second, &mut there, &anyone).is_empty());
        assert_eq!(there.count(ISSUE, &[], &|_| true), 0, "it waits");
        assert!(deliver(&first, &mut there, &anyone).is_empty());
        assert_eq!(
            there.index().get(ISSUE, "a").unwrap().scalar("state"),
            Value::from("done")
        );
    }

    #[test]
    fn a_content_edit_is_judged_as_one_of_its_resource() {
        use automerge::transaction::Transactable as _;
        let mut here = issues();
        let mut there = issues();
        let made = put(&mut here, "a", resource("board", "a0", "Draft", "open"));
        let anyone = |_: &Proposal<'_>| true;
        assert!(deliver(&made, &mut there, &anyone).is_empty());
        let ((), body) = here
            .edit_content(ISSUE, "a", &stamp("write", "i9"), |tx, root| {
                tx.put(root, "note", "hello")?;
                Ok(())
            })
            .unwrap();
        let seen = std::cell::RefCell::new(None);
        let watch = |proposal: &Proposal<'_>| {
            *seen.borrow_mut() = Some(proposal.touched.clone());
            proposal.stamp.is_some_and(|stamp| stamp.invocation == "i9")
        };
        assert!(deliver(&[body.unwrap()], &mut there, &watch).is_empty());
        let touched = seen.into_inner().unwrap();
        let touch = touched.resources.get("a").unwrap();
        assert!(touch.content && touch.fields.is_empty());
        assert_eq!(touch.kind.as_deref(), Some(ISSUE));
    }

    /// A member's device keeps a tree chunk's nodes as the protocol writes them, and every
    /// device that takes a change of the chunk reads each value as its type: a node's name kept
    /// as text, which the protocol writes as bytes and which whoever lists the tree reads as a
    /// content address, is refused like any other change the types do not allow.
    #[test]
    fn a_tree_chunk_naming_a_file_as_text_is_refused() {
        use automerge::transaction::Transactable as _;
        use automerge::{ObjType, ReadDoc as _, ScalarValue};
        use tilo_resource_store::{Schema, Type};
        const TREE: &str = "files.tree";
        let tree = || {
            let mut store = Store::new(WORKSPACE);
            store
                .declare(Schema {
                    types: vec![Type {
                        name: TREE.to_owned(),
                        fields: Vec::new(),
                        nested: Vec::new(),
                        live: None,
                        founding: Vec::new(),
                        origin: None,
                        version: 1,
                    }],
                    ..Schema::default()
                })
                .unwrap();
            store
        };
        let mut here = tree();
        let mut there = tree();
        let anyone = |_: &Proposal<'_>| true;
        let made = here
            .put(
                TREE,
                "chunk.1",
                Resource {
                    readers: MEMBERS.to_owned(),
                    parent: Some("files".to_owned()),
                    order: None,
                    fields: BTreeMap::new(),
                    read: None,
                },
                &Stamp::default(),
            )
            .unwrap();
        assert!(deliver(&made, &mut there, &anyone).is_empty());
        // The chunk as the protocol writes it: the node's name kept as bytes.
        let ((), held) = here
            .edit_content(TREE, "chunk.1", &stamp("write", "i1"), |tx, root| {
                let nodes = tx.put_object(root, "nodes", ObjType::Map)?;
                let node = tx.put_object(&nodes, "node-1", ObjType::Map)?;
                tx.put(&node, "name", ScalarValue::Bytes(b"file.txt".to_vec()))?;
                tx.put(&node, "parent", "ROOT")?;
                Ok(())
            })
            .unwrap();
        assert!(
            deliver(&[held.unwrap()], &mut there, &anyone).is_empty(),
            "a name kept as bytes is what the protocol writes"
        );
        // A member's device writes the same node with its name kept as text.
        let ((), named_as_text) = here
            .edit_content(TREE, "chunk.1", &stamp("write", "i3"), |tx, root| {
                let (_, nodes) = tx.get(root, "nodes")?.unwrap();
                let (_, node) = tx.get(&nodes, "node-1")?.unwrap();
                tx.put(&node, "name", "file.txt")?;
                Ok(())
            })
            .unwrap();
        assert!(
            matches!(
                deliver(&[named_as_text.unwrap()], &mut there, &anyone).as_slice(),
                [Refusal::Undeclared(why)] if why.contains("name")
            ),
            "a name kept as text is refused"
        );
    }

    /// Every kind of value the files protocol writes is one a tree chunk holds: the tree's own
    /// record naming its chunks, and a node whose name and placement name are kept as bytes, its
    /// parent, kind, hash, author and document id as text, its size and time as numbers.
    #[test]
    fn a_tree_chunk_as_the_files_protocol_writes_it_is_taken() {
        use automerge::transaction::Transactable as _;
        use automerge::{ObjType, ScalarValue};
        use tilo_resource_store::{Schema, Type};
        const TREE: &str = "files.tree";
        let tree = || {
            let mut store = Store::new(WORKSPACE);
            store
                .declare(Schema {
                    types: vec![Type {
                        name: TREE.to_owned(),
                        fields: Vec::new(),
                        nested: Vec::new(),
                        live: None,
                        founding: Vec::new(),
                        origin: None,
                        version: 1,
                    }],
                    ..Schema::default()
                })
                .unwrap();
            store
        };
        let mut here = tree();
        let mut there = tree();
        let anyone = |_: &Proposal<'_>| true;
        let made = here
            .put(
                TREE,
                "chunk.1",
                Resource {
                    readers: MEMBERS.to_owned(),
                    parent: Some("files".to_owned()),
                    order: None,
                    fields: BTreeMap::new(),
                    read: None,
                },
                &Stamp::default(),
            )
            .unwrap();
        assert!(deliver(&made, &mut there, &anyone).is_empty());
        let ((), held) = here
            .edit_content(TREE, "chunk.1", &stamp("write", "i1"), |tx, root| {
                tx.put(
                    root,
                    "root_document_id",
                    "8f14e45f-ceea-467a-9ad0-8b2e4c6a1d33",
                )?;
                let chunks = tx.put_object(root, "chunks", ObjType::Map)?;
                tx.put(&chunks, "1", true)?;
                let nodes = tx.put_object(root, "nodes", ObjType::Map)?;
                let node = tx.put_object(&nodes, "node-1", ObjType::Map)?;
                tx.put(&node, "name", ScalarValue::Bytes(b"file.txt".to_vec()))?;
                tx.put(
                    &node,
                    "placement_name",
                    ScalarValue::Bytes(b"file.txt".to_vec()),
                )?;
                tx.put(&node, "parent", "ROOT")?;
                tx.put(&node, "prev_parent", "ROOT")?;
                tx.put(&node, "kind", "file")?;
                tx.put(
                    &node,
                    "hash",
                    ScalarValue::Str(format!("{:064x}", 7).into()),
                )?;
                tx.put(
                    &node,
                    "deleted_hash",
                    ScalarValue::Str(format!("{:064x}", 8).into()),
                )?;
                tx.put(&node, "size", 12_u64)?;
                tx.put(&node, "mtime", 1_u64)?;
                tx.put(&node, "author", "ada")?;
                tx.put(&node, "thumb", ScalarValue::Str("cafe".into()))?;
                tx.put(&node, "document_id", "5d2e7c1a-9b3f-4e8d-a6c4-1f0b2e3d4c5a")?;
                Ok(())
            })
            .unwrap();
        assert!(
            deliver(&[held.unwrap()], &mut there, &anyone).is_empty(),
            "every kind of value the files protocol writes is one a tree chunk holds"
        );
    }

    /// A change `here` makes by hand to the store document that holds `chunk.1`'s record, stamped
    /// `stamp`, as a member's device could send it: one that re-makes the record or gives it
    /// another kind, which no action of the store's makes.
    fn remaking(
        here: &Store,
        stamp: &Stamp,
        edit: impl FnOnce(
            &mut automerge::transaction::Transaction<'_>,
            &automerge::ObjId,
        ) -> Result<(), automerge::AutomergeError>,
    ) -> Written {
        const TREE: &str = "files.tree";
        let held = here
            .index()
            .get(TREE, "chunk.1")
            .expect("the chunk is indexed");
        let doc = held.doc.clone();
        let readers = here.index().readers(&doc).unwrap_or_default().to_owned();
        let bytes = here
            .document(&doc)
            .expect("the document is in memory")
            .save();
        let mut copy = automerge::Automerge::load(&bytes).unwrap();
        {
            let mut tx = copy.transaction();
            edit(&mut tx, &automerge::ROOT).unwrap();
            tx.commit_with(
                automerge::transaction::CommitOptions::default().with_message(stamp.message()),
            );
        }
        let change = copy.get_last_local_change().expect("the change");
        Written {
            doc,
            readers,
            change,
        }
    }

    /// A tree's record is made by its founding and by a redo or a restore that brings it back,
    /// and by nothing else: a change that re-makes it to put a member in its containers names
    /// that member to the tree's readers, and is refused.
    #[test]
    fn a_tree_record_made_again_to_name_content_is_refused() {
        use automerge::ObjType;
        use automerge::transaction::Transactable as _;
        let address = format!("tilo.content:{}", "e".repeat(64));
        let (device, mut peer) = tree_and_peer();
        let written = remaking(&device, &stamp("$undo", "i3"), |tx, root| {
            let record = tx.put_object(root, "r:chunk.1", ObjType::Map)?;
            tx.put(&record, "k", "files.tree")?;
            let fields = tx.put_object(&record, "f", ObjType::Map)?;
            let nodes = tx.put_object(&fields, "nodes", ObjType::Map)?;
            tx.put(&nodes, address.as_str(), true)?;
            Ok(())
        });
        assert!(
            matches!(
                deliver(&[written], &mut peer, &|_: &Proposal<'_>| true).as_slice(),
                [Refusal::Undeclared(_)]
            ),
            "a record made again to name content is refused"
        );
        assert!(
            peer.naming_content(&address, &|_| true).is_empty(),
            "a refused record names nothing to the peer"
        );
    }

    /// A tree's record is kept as the tree: a change that gives it another kind hides what its
    /// fields name from every check that reads the kind, so it is refused.
    #[test]
    fn a_tree_record_given_another_kind_is_refused() {
        use automerge::ReadDoc as _;
        use automerge::transaction::Transactable as _;
        let address = format!("tilo.content:{}", "f".repeat(64));
        let (device, mut peer) = tree_and_peer();
        let written = remaking(&device, &stamp("$undo", "i3"), |tx, root| {
            let (_, record) = tx.get(root, "r:chunk.1")?.unwrap();
            tx.put(&record, "k", "test.other")?;
            let fields = tx.put_object(&record, "f", automerge::ObjType::Map)?;
            let nodes = tx.put_object(&fields, "nodes", automerge::ObjType::Map)?;
            tx.put(&nodes, address.as_str(), true)?;
            Ok(())
        });
        assert!(
            matches!(
                deliver(&[written], &mut peer, &|_: &Proposal<'_>| true).as_slice(),
                [Refusal::Undeclared(_)]
            ),
            "a record given another kind is refused"
        );
        assert!(
            peer.naming_content(&address, &|_| true).is_empty(),
            "a refused record names nothing to the peer"
        );
    }

    /// A record a deletion took away and an undo brings back is made again as its founding made
    /// it, and every holder takes it.
    #[test]
    fn a_tree_record_an_undo_makes_again_is_taken() {
        const TREE: &str = "files.tree";
        let (mut device, mut peer) = tree_and_peer();
        let anyone = |_: &Proposal<'_>| true;
        let removed = device
            .remove(TREE, "chunk.1", &stamp("write", "i3"))
            .unwrap();
        assert!(deliver(&[removed], &mut peer, &anyone).is_empty());
        let put_back = device.undo("i3", &stamp("$undo", "i4")).unwrap();
        assert!(!put_back.is_empty(), "the undo puts the record back");
        assert!(
            deliver(&put_back, &mut peer, &anyone).is_empty(),
            "a record an undo makes again is taken"
        );
    }

    /// A device and a peer that has taken its chunk, both declaring the tree: one chunk holding
    /// one node, its name kept as the mount keeps it.
    fn tree_and_peer() -> (Store, Store) {
        use automerge::transaction::Transactable as _;
        use automerge::{ObjType, ScalarValue};
        use tilo_resource_store::{Schema, Type};
        const TREE: &str = "files.tree";
        let tree = || {
            let mut store = Store::new(WORKSPACE);
            store
                .declare(Schema {
                    types: vec![
                        Type {
                            name: TREE.to_owned(),
                            fields: Vec::new(),
                            nested: Vec::new(),
                            live: None,
                            founding: Vec::new(),
                            origin: None,
                            version: 1,
                        },
                        // A kind a record could be given instead of the tree's.
                        Type {
                            name: "test.other".to_owned(),
                            fields: Vec::new(),
                            nested: Vec::new(),
                            live: None,
                            founding: Vec::new(),
                            origin: None,
                            version: 1,
                        },
                    ],
                    ..Schema::default()
                })
                .unwrap();
            store
        };
        let mut device = tree();
        let mut peer = tree();
        let anyone = |_: &Proposal<'_>| true;
        let made = device
            .put(
                TREE,
                "chunk.1",
                Resource {
                    readers: MEMBERS.to_owned(),
                    parent: Some("files".to_owned()),
                    order: None,
                    fields: BTreeMap::new(),
                    read: None,
                },
                &stamp("write", "i1"),
            )
            .unwrap();
        assert!(deliver(&made, &mut peer, &anyone).is_empty());
        let ((), held) = device
            .edit_content(TREE, "chunk.1", &stamp("write", "i3"), |tx, root| {
                let nodes = tx.put_object(root, "nodes", ObjType::Map)?;
                let node = tx.put_object(&nodes, "node-1", ObjType::Map)?;
                tx.put(&node, "name", ScalarValue::Bytes(b"file.txt".to_vec()))?;
                tx.put(&node, "parent", "ROOT")?;
                Ok(())
            })
            .unwrap();
        assert!(deliver(&[held.unwrap()], &mut peer, &anyone).is_empty());
        (device, peer)
    }

    /// Whether a change writing what `edit` writes to a tree chunk is refused by a peer, and
    /// whether that peer then names nothing at `address`: a device and a peer holding the same
    /// chunk, the peer taking the change as a member's.
    fn refuses_tree(
        address: &str,
        edit: impl FnOnce(
            &mut automerge::transaction::Transaction<'_>,
        ) -> Result<(), automerge::AutomergeError>,
    ) -> (bool, bool) {
        const TREE: &str = "files.tree";
        let (mut device, mut peer) = tree_and_peer();
        let ((), written) = device
            .edit_content(TREE, "chunk.1", &stamp("write", "i3"), |tx, _| edit(tx))
            .unwrap();
        let refused = matches!(
            deliver(&[written.unwrap()], &mut peer, &|_: &Proposal<'_>| true).as_slice(),
            [Refusal::Undeclared(_)]
        );
        (refused, peer.naming_content(address, &|_| true).is_empty())
    }

    /// A tree chunk names no content: its readers take no list, no text and no text that reads
    /// as a content address, wherever a member puts one, because a file's bytes are named by its
    /// hash and no address a chunk holds is one the protocol writes.
    #[test]
    fn a_tree_chunk_that_names_content_is_refused() {
        use automerge::transaction::Transactable as _;
        use automerge::{ObjType, ROOT, ReadDoc as _, ScalarValue};
        let address = format!("tilo.content:{}", "a".repeat(64));
        // A field the protocol holds as text, kept as one that reads as an address.
        let (refused, unnamed) = refuses_tree(&address, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            let (_, node) = tx.get(&nodes, "node-1")?.unwrap();
            tx.put(&node, "author", ScalarValue::Str(address.clone().into()))?;
            Ok(())
        });
        assert!(refused, "a field naming content is refused");
        assert!(unnamed, "a refused field names nothing to the peer");
        // A node keyed by an address.
        let (refused, unnamed) = refuses_tree(&address, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            tx.put_object(&nodes, address.as_str(), ObjType::Map)?;
            Ok(())
        });
        assert!(refused, "a node keyed by an address is refused");
        assert!(unnamed, "a refused key names nothing to the peer");
        // A list, which a tree holds none of.
        let (refused, _) = refuses_tree(&address, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            let (_, node) = tx.get(&nodes, "node-1")?.unwrap();
            tx.put_object(&node, "notes", ObjType::List)?;
            Ok(())
        });
        assert!(refused, "a list in a tree chunk is refused");
        // A table, which a tree holds no more than a list.
        let (refused, _) = refuses_tree(&address, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            let (_, node) = tx.get(&nodes, "node-1")?.unwrap();
            tx.put_object(&node, "rows", ObjType::Table)?;
            Ok(())
        });
        assert!(refused, "a table in a tree chunk is refused");
        // A text, with an address spliced into it.
        let (refused, unnamed) = refuses_tree(&address, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            let (_, node) = tx.get(&nodes, "node-1")?.unwrap();
            let prose = tx.put_object(&node, "note", ObjType::Text)?;
            tx.splice_text(&prose, 0, 0, &address)?;
            Ok(())
        });
        assert!(refused, "a text naming content is refused");
        assert!(unnamed, "a refused text names nothing to the peer");
        // A text marked: a mark's value is a value the tree's readers read too.
        let (refused, _) = refuses_tree(&address, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            let (_, node) = tx.get(&nodes, "node-1")?.unwrap();
            let prose = tx.put_object(&node, "note", ObjType::Text)?;
            tx.splice_text(&prose, 0, 0, "a note")?;
            tx.mark(
                &prose,
                automerge::marks::Mark::new(
                    "link".to_owned(),
                    ScalarValue::Str(address.clone().into()),
                    0,
                    6,
                ),
                automerge::marks::ExpandMark::None,
            )?;
            Ok(())
        });
        assert!(refused, "a mark naming content is refused");
        // A key two maps deep, and a link in its own scheme.
        for form in [
            format!("tilo-blob://{}", "b".repeat(64)),
            format!("blake3:{}:12", "c".repeat(64)),
        ] {
            let (refused, unnamed) = refuses_tree(&form, |tx| {
                let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
                let (_, node) = tx.get(&nodes, "node-1")?.unwrap();
                let inner = tx.put_object(&node, "inner", ObjType::Map)?;
                tx.put(&inner, form.as_str(), "a value")?;
                Ok(())
            });
            assert!(
                refused,
                "a key two maps deep naming content as {form:?} is refused"
            );
            assert!(
                unnamed,
                "a refused key names nothing to the peer as {form:?}"
            );
        }
    }

    /// A tree's record keeps the values its protocol writes and no fields after its founding: a
    /// field's members are indexed as what the record names, so a member that reads as an
    /// address would grant the tree's readers the content at it.
    #[test]
    fn a_tree_records_fields_are_refused() {
        use collab_types::store::{Cell, Value};
        const TREE: &str = "files.tree";
        let address = format!("tilo.content:{}", "d".repeat(64));
        let (mut device, mut peer) = tree_and_peer();
        let anyone = |_: &Proposal<'_>| true;
        let mut fields = BTreeMap::new();
        fields.insert(
            "nodes".to_owned(),
            Cell::Set(BTreeSet::from([Value::Text(address.clone())])),
        );
        let written = device
            .put(
                TREE,
                "chunk.1",
                Resource {
                    readers: MEMBERS.to_owned(),
                    parent: Some("files".to_owned()),
                    order: None,
                    fields,
                    read: None,
                },
                &stamp("$undo", "i3"),
            )
            .unwrap();
        assert!(
            matches!(
                deliver(&written, &mut peer, &anyone).as_slice(),
                [Refusal::Undeclared(_)]
            ),
            "a field written on a tree's record is refused"
        );
        assert!(
            peer.naming_content(&address, &|_| true).is_empty(),
            "a refused field names nothing to the peer"
        );
    }

    #[test]
    fn a_full_document_starts_the_next_and_a_query_reads_across_them() {
        let mut store = issues();
        let mut docs = BTreeSet::new();
        for n in 0..=DOCUMENT_LIMIT {
            for written in put(
                &mut store,
                &format!("i{n:05}"),
                resource("board", &format!("{n:05}"), "x", "open"),
            ) {
                docs.insert(written.doc);
            }
        }
        assert_eq!(
            docs.into_iter().collect::<Vec<_>>(),
            ["*/board#0", "*/board#1"]
        );
        assert_eq!(
            store.count(ISSUE, &[Filter::Is(PARENT.into(), "board".into())], &anyone),
            DOCUMENT_LIMIT + 1
        );
        let last = store.query(
            &Query::of(ISSUE, 1).order(Order::default().descending()),
            &anyone,
        );
        assert_eq!(
            last.ids().collect::<Vec<_>>(),
            [format!("i{DOCUMENT_LIMIT:05}")]
        );
        let held = store.document("*/board#0").unwrap();
        assert!(held.save().len() < 1 << 20, "a document stays small");
    }

    /// A store holding three issues in one document, and that document saved.
    fn kept() -> (Store, String, Vec<u8>) {
        let mut store = issues();
        let mut doc = String::new();
        for (id, state) in [("a", "open"), ("b", "done"), ("c", "open")] {
            doc = put(&mut store, id, resource("board", id, id, state))
                .pop()
                .unwrap()
                .doc;
        }
        let bytes = store.document(&doc).unwrap().save();
        (store, doc, bytes)
    }

    #[test]
    fn a_kept_document_is_loaded_with_its_resources() {
        let (kept, doc, bytes) = kept();
        let mut started = issues();
        started.load(&doc, &bytes).unwrap();
        let all = Query::of(ISSUE, 10);
        assert_eq!(
            started.query(&all, &anyone).resources,
            kept.query(&all, &anyone).resources
        );
        // A new resource goes on into the same document.
        let next = put(&mut started, "d", resource("board", "d", "d", "open"));
        assert_eq!(next[0].doc, doc);
    }

    #[test]
    fn a_format_three_snapshot_recovers_creation_links_from_the_document() {
        use collab_types::store::wire::{Command, Reply};
        use tilo_resource_store::{Origin, wire::read_sourced};
        let mut store = issues();
        let stamp = Stamp {
            from: Some(Origin {
                kind: ISSUE.into(),
                id: "pier".into(),
            }),
            ..Stamp::default()
        };
        let doc = store
            .put(ISSUE, "a", resource("board", "a", "Brief", "open"), &stamp)
            .unwrap()
            .pop()
            .unwrap()
            .doc;
        let heads = store.index().heads(&doc).unwrap().to_vec();
        let bytes = store.document(&doc).unwrap().save();
        // Format 3 ended after names. Format 4 appends the source vector.
        let mut old = store.snapshot(&doc).unwrap();
        let suffix = postcard::to_allocvec(&vec!["pier"]).unwrap();
        assert!(old.ends_with(&suffix));
        old.truncate(old.len() - suffix.len());
        assert_eq!(old[0], 4);
        old[0] = 3;
        let mut cold = issues();
        assert!(!cold.restore(&doc, &old, &heads));
        assert_eq!(cold.count(ISSUE, &[], &anyone), 0);
        cold.load(&doc, &bytes).unwrap();
        let ask = Command::MadeFrom {
            ids: vec!["pier".into()],
        };
        let Some(Reply::MadeFrom(rows)) = read_sourced(&mut cold, &ask, &anyone).unwrap() else {
            panic!()
        };
        assert_eq!(rows, vec![vec![(ISSUE.to_owned(), "a".to_owned())]]);
    }

    #[test]
    fn snapshot_creation_links_read_the_saved_history() {
        use collab_types::store::wire::{Command, Reply};
        use tilo_resource_store::{Origin, wire::read_sourced};
        let mut store = issues();
        let mut doc = String::new();
        for (id, source) in [("a", "pier"), ("b", "bay")] {
            let stamp = Stamp {
                from: Some(Origin {
                    kind: ISSUE.into(),
                    id: source.into(),
                }),
                ..Stamp::default()
            };
            doc = store
                .put(ISSUE, id, resource("board", id, "Brief", "open"), &stamp)
                .unwrap()
                .pop()
                .unwrap()
                .doc;
        }
        let ask = Command::MadeFrom {
            ids: vec!["bay".into(), "absent".into(), "pier".into()],
        };
        let check = |store: &mut Store| {
            let Some(Reply::MadeFrom(rows)) = read_sourced(store, &ask, &anyone).unwrap() else {
                panic!()
            };
            assert_eq!(
                rows,
                vec![
                    vec![(ISSUE.to_owned(), "b".to_owned())],
                    vec![],
                    vec![(ISSUE.to_owned(), "a".to_owned())]
                ]
            );
        };
        check(&mut store);
        let heads = store.index().heads(&doc).unwrap().to_vec();
        let saved = store.snapshot(&doc).unwrap();
        let bytes = store.document(&doc).unwrap().save();
        let mut cold = Store::with_source(crate::WORKSPACE, Box::new(move |_| Some(bytes.clone())));
        assert!(cold.restore(&doc, &saved, &heads));
        assert_eq!(cold.in_memory(), 0);
        check(&mut cold);
        assert_eq!(cold.in_memory(), 0);
        let resaved = cold.snapshot(&doc).unwrap();
        assert!(cold.restore(&doc, &resaved, &heads));
        check(&mut cold);
        store.remove(ISSUE, "a", &Stamp::default()).unwrap();
        let Some(Reply::MadeFrom(rows)) = read_sourced(&mut store, &ask, &anyone).unwrap() else {
            panic!()
        };
        assert!(rows[2].is_empty());
        store.take_back(&doc, &heads).unwrap();
        check(&mut store);
        let changed = store
            .put(
                ISSUE,
                "c",
                resource("board", "c", "Brief", "open"),
                &Stamp::default(),
            )
            .unwrap();
        assert_eq!(changed[0].doc, doc);
        let later = store.document(&doc).unwrap().save();
        let mut mismatch =
            Store::with_source(crate::WORKSPACE, Box::new(move |_| Some(later.clone())));
        assert!(mismatch.restore(&doc, &saved, &heads));
        assert!(read_sourced(&mut mismatch, &ask, &anyone).is_err());
        assert_eq!(mismatch.in_memory(), 0);
        let mut missing = Store::with_source(crate::WORKSPACE, Box::new(|_| None));
        assert!(missing.restore(&doc, &saved, &heads));
        assert!(matches!(read_sourced(&mut missing, &ask, &|_| false),
            Ok(Some(Reply::MadeFrom(rows))) if rows.iter().all(Vec::is_empty)));
        assert!(read_sourced(&mut missing, &ask, &anyone).is_err());
        missing.forget_document(&doc);
        assert!(
            matches!(read_sourced(&mut missing,&ask,&anyone), Ok(Some(Reply::MadeFrom(rows))) if rows.iter().all(Vec::is_empty))
        );
    }

    #[test]
    fn a_snapshot_at_the_documents_heads_starts_without_reading_it() {
        let (kept, doc, bytes) = kept();
        let snapshot = kept.snapshot(&doc).unwrap();
        let heads = kept.index().heads(&doc).unwrap().to_vec();

        let saved = bytes.clone();
        let mut started =
            Store::with_source(crate::WORKSPACE, Box::new(move |_| Some(saved.clone())));
        assert!(started.restore(&doc, &snapshot, &heads));
        assert_eq!(started.in_memory(), 0, "the document is not read to start");
        let open = Query::of(ISSUE, 10).filter(Filter::Is("state".into(), "open".into()));
        assert_eq!(listed(&started, &open, &anyone), ["a", "c"]);

        // A write reads the document from the source and goes on from it.
        put(&mut started, "b", resource("board", "b", "b", "open"));
        assert_eq!(started.in_memory(), 1);
        assert_eq!(listed(&started, &open, &anyone), ["a", "b", "c"]);
        assert_eq!(started.document(&doc).unwrap().get_heads().len(), 1);

        // A snapshot of other heads is not taken: the document is loaded instead.
        let mut stale = issues();
        assert!(!stale.restore(&doc, &snapshot, &[]));
        assert_eq!(stale.count(ISSUE, &[], &anyone), 0);
        stale.load(&doc, &bytes).unwrap();
        assert_eq!(stale.count(ISSUE, &[], &anyone), 3);
    }

    #[test]
    fn an_evicted_document_stays_indexed_and_is_read_again_for_a_write() {
        let (mut store, doc, _) = kept();
        let saved = store.evict(&doc).unwrap();
        assert_eq!(store.in_memory(), 0);
        assert_eq!(store.count(ISSUE, &[], &anyone), 3);

        let mut sourced =
            Store::with_source(crate::WORKSPACE, Box::new(move |_| Some(saved.clone())));
        let (_, doc, bytes) = kept();
        sourced.load(&doc, &bytes).unwrap();
        sourced.evict(&doc);
        put(&mut sourced, "a", resource("board", "a", "a", "done"));
        let done = Query::of(ISSUE, 10).filter(Filter::Is("state".into(), "done".into()));
        assert_eq!(listed(&sourced, &done, &anyone), ["a", "b"]);
    }

    #[test]
    fn forgetting_a_document_hides_its_rows_until_loaded_again() {
        let (mut store, doc, bytes) = kept();
        let issues = store.watch(ISSUE);
        let _notes = store.watch("Note");

        store.forget_document(&doc);
        assert!(store.document(&doc).is_none());
        assert_eq!(store.count(ISSUE, &[], &anyone), 0);
        assert_eq!(store.changed(), BTreeSet::from([issues]));

        store.load(&doc, &bytes).unwrap();
        assert_eq!(store.count(ISSUE, &[], &anyone), 3);
        assert_eq!(store.changed(), BTreeSet::from([issues]));
    }

    #[test]
    fn a_watch_names_the_commits_of_its_kind() {
        let mut store = issues();
        let issues = store.watch(ISSUE);
        let notes = store.watch("Note");
        put(&mut store, "a", resource("board", "a", "a", "open"));
        assert_eq!(store.changed(), BTreeSet::from([issues]));
        assert!(store.changed().is_empty(), "each change is named once");
        store.unwatch(issues);
        put(&mut store, "b", resource("board", "b", "b", "open"));
        assert!(store.changed().is_empty());
        let _ = notes;
    }

    /// A record whose type names its readers is placed by its own rule wherever it is nested: a
    /// report filed in a channel every member reads goes to the document of its reporter and the
    /// workspace's moderators, named by the role and never by who holds it, and a record nested
    /// in the report without a rule of its own goes where the report went.
    #[test]
    fn a_nested_record_is_placed_by_its_own_rule_and_a_role_is_named_not_its_holders() {
        use tilo_actions::policy::Role;
        use tilo_actions::surface::ReaderRule;

        const CHANNEL: &str = "Channel";
        const REPORT: &str = "Report";
        const NOTE: &str = "Note";
        let mut store = Store::new(crate::WORKSPACE);
        store
            .declare(Schema {
                readers: BTreeMap::from([(
                    REPORT.to_owned(),
                    ReaderRule::AuthorAnd {
                        role: Role::Moderator,
                    },
                )]),
                ..Schema::default()
            })
            .unwrap();
        let ben = Stamp {
            invoker: "ben".to_owned(),
            ..Stamp::default()
        };
        let put = |store: &mut Store, kind: &str, id: &str, resource: Resource| {
            tilo_resource_store::wire::write(
                store,
                collab_types::store::wire::Command::Put {
                    kind: kind.to_owned(),
                    id: id.to_owned(),
                    resource,
                    stamp: ben.clone(),
                },
            )
        };
        let placed = |written: &[Written]| -> BTreeSet<String> {
            written.iter().map(|write| write.readers.clone()).collect()
        };
        let resource =
            |readers: &str, parent: Option<&str>, order: Option<&str>, title: &str| Resource {
                readers: readers.to_owned(),
                parent: parent.map(str::to_owned),
                order: order.map(str::to_owned),
                fields: fields(title, "open"),
                read: None,
            };
        let channel = put(
            &mut store,
            CHANNEL,
            "c1",
            resource(MEMBERS, None, None, "design"),
        )
        .unwrap();
        assert_eq!(placed(&channel), BTreeSet::from([MEMBERS.to_owned()]));

        let report = put(
            &mut store,
            REPORT,
            "r1",
            resource("", Some("c1"), Some("a"), "spam"),
        )
        .unwrap();
        assert_eq!(
            placed(&report),
            BTreeSet::from(["@role:moderator,ben".to_owned()]),
            "the report is sealed to its reporter and the moderators, not to the channel's readers"
        );

        let note = put(
            &mut store,
            NOTE,
            "n1",
            resource("", Some("r1"), Some("a"), "seen it"),
        )
        .unwrap();
        assert_eq!(
            placed(&note),
            BTreeSet::from(["@role:moderator,ben".to_owned()]),
            "what a report holds is read by whoever reads the report"
        );

        let named = put(
            &mut store,
            REPORT,
            "r2",
            resource(MEMBERS, Some("c1"), Some("b"), "named"),
        );
        assert!(
            named.is_err(),
            "a write names no readers for a kind whose rule names them"
        );
    }

    #[test]
    fn an_updated_reader_rule_applies_to_existing_pages_and_their_new_children() {
        use collab_types::store::wire::Command;
        use tilo_actions::surface::ReaderRule;
        use tilo_resource_store::wire::{reads_as, write};

        let mut store = Store::new(crate::WORKSPACE);
        let rules = |until| Schema {
            readers: BTreeMap::from([(
                "Page".to_owned(),
                ReaderRule::Author { until, here: true },
            )]),
            ..Schema::default()
        };
        store.declare(rules(Some("shared".to_owned()))).unwrap();
        let mut page = read_by("", "browser", "a", "First", "open");
        page.fields
            .insert("shared".to_owned(), Cell::One(Value::Bool(true)));
        write(
            &mut store,
            Command::Put {
                kind: "Page".to_owned(),
                id: "p".to_owned(),
                resource: page,
                stamp: stamp("open", "first"),
            },
        )
        .unwrap();
        assert!(store.get("Page", "p", &reads_as("bo")).is_some());
        store.declare(rules(None)).unwrap();
        assert!(store.get("Page", "p", &reads_as("bo")).is_none());
        assert!(store.get("Page", "p", &reads_as("ada")).is_some());

        // A new note inherits the updated rule even before the old page moves.
        let notes = write(
            &mut store,
            Command::Put {
                kind: "Note".to_owned(),
                id: "n".to_owned(),
                resource: read_by("", "p", "a", "Private note", "open"),
                stamp: stamp("add", "second"),
            },
        )
        .unwrap();
        assert!(notes.iter().all(|w| collab_types::stays_on_device(&w.doc)));
        assert!(store.get("Note", "n", &reads_as("bo")).is_none());
        assert!(store.get("Note", "n", &reads_as("ada")).is_some());
    }

    #[test]
    fn a_closed_device_only_record_is_forgotten_while_another_stays_open() {
        use collab_types::store::wire::Command;
        use tilo_actions::surface::ReaderRule;
        use tilo_resource_store::wire::draft;

        let mut store = Store::new(crate::WORKSPACE);
        let mut page = record_type("Page");
        page.nested.push(("notes".to_owned(), "Note".to_owned()));
        store
            .declare(Schema {
                types: vec![page, record_type("Note")],
                readers: BTreeMap::from([(
                    "Page".to_owned(),
                    ReaderRule::Author {
                        until: None,
                        here: true,
                    },
                )]),
                ..Schema::default()
            })
            .unwrap();
        let keep = |store: &mut Store, commands| {
            let writes = draft(store, Command::Batch(commands)).unwrap();
            assert!(!writes.is_empty());
            assert!(writes.iter().all(|w| collab_types::stays_on_device(&w.doc)));
            store.check_batch(&writes, [1; 32]).unwrap();
            store.keep_here(&writes, [1; 32]).unwrap();
        };
        let add = |kind: &str, id: &str, parent: &str, title: &str| Command::Put {
            kind: kind.to_owned(),
            id: id.to_owned(),
            resource: read_by("", parent, id, title, "open"),
            stamp: stamp("open", id),
        };
        keep(
            &mut store,
            vec![
                add("Page", "a", "browser", "First"),
                add("Note", "one", "a", "Private note"),
                add("Note", "two", "a", "Another note"),
            ],
        );
        keep(&mut store, vec![add("Page", "b", "browser", "Second")]);
        let remove = |kind: &str, id: &str| Command::Remove {
            kind: kind.to_owned(),
            id: id.to_owned(),
            stamp: stamp("close", id),
        };
        // Read history first so the check covers cached versions as well as fresh reads.
        for (kind, id) in [
            ("Page", "a"),
            ("Note", "one"),
            ("Note", "two"),
            ("Page", "b"),
        ] {
            assert!(!store.versions(kind, id).is_empty());
        }
        keep(&mut store, vec![remove("Note", "one")]);
        assert!(store.versions("Note", "one").is_empty());
        assert!(!store.versions("Note", "two").is_empty());
        keep(&mut store, vec![remove("Note", "two"), remove("Page", "a")]);
        for (kind, id) in [("Page", "a"), ("Note", "one"), ("Note", "two")] {
            assert!(store.get(kind, id, &anyone).is_none());
            assert!(store.versions(kind, id).is_empty());
            assert!(store.version_end(kind, id, true).is_none());
            assert!(store.removed(kind, None, &anyone).is_empty());
        }
        assert!(store.get("Page", "b", &anyone).is_some());
        assert!(!store.versions("Page", "b").is_empty());
        keep(&mut store, vec![remove("Page", "b")]);
        assert!(store.index().documents().next().is_none());
    }

    /// A store that declares a mailbox every member reads and a draft its author alone reads
    /// until it is sent, the draft nested in the mailbox: what a workspace's store declares of a
    /// mail app's surfaces.
    fn mailboxes() -> Store {
        let mut store = mailboxes_unruled();
        store.declare(draft_rule()).unwrap();
        store
    }

    /// The draft's rule alone: a draft is read by its author until it is sent.
    fn draft_rule() -> Schema {
        use tilo_actions::surface::ReaderRule;
        Schema {
            readers: BTreeMap::from([(
                DRAFT.to_owned(),
                ReaderRule::Author {
                    until: Some("sent".to_owned()),
                    here: false,
                },
            )]),
            ..Schema::default()
        }
    }

    /// [`mailboxes`] before the draft's type named its readers.
    fn mailboxes_unruled() -> Store {
        let field = |name: &str, kind: FieldKind| tilo_resource_store::Field {
            name: name.to_owned(),
            kind,
            value: tilo_resource_store::Expected::Any,
            optional: true,
            merges: false,
        };
        let ty = |name: &str| tilo_resource_store::Type {
            name: name.to_owned(),
            fields: vec![
                field("subject", FieldKind::Scalar),
                field("sent", FieldKind::Scalar),
            ],
            nested: Vec::new(),
            live: None,
            founding: Vec::new(),
            origin: None,
            version: 1,
        };
        let mut store = Store::new(crate::WORKSPACE);
        store
            .declare(Schema {
                types: vec![ty(MAILBOX), ty(DRAFT)],
                ..Schema::default()
            })
            .unwrap();
        store
    }

    const MAILBOX: &str = "Mailbox";
    const DRAFT: &str = "Draft";

    fn draft(subject: &str, sent: bool) -> Resource {
        Resource {
            readers: String::new(),
            parent: Some("box".to_owned()),
            order: Some("a".to_owned()),
            fields: BTreeMap::from([
                ("subject".to_owned(), Cell::One(subject.into())),
                ("sent".to_owned(), Cell::One(Value::Bool(sent))),
            ]),
            read: None,
        }
    }

    /// What `reader` is answered of `command`, through the one read rule every host answers by.
    fn read_as(
        store: &Store,
        reader: &str,
        command: &collab_types::store::wire::Command,
    ) -> collab_types::store::wire::Reply {
        tilo_resource_store::wire::read(
            store,
            command,
            &tilo_resource_store::wire::reads_as(reader),
        )
        .expect("a read is answered")
    }

    /// Every way a member reads the store, of the draft `id` with `subject`: whether any of them
    /// tells `reader` the draft is there. A get, its content, a listing, a search of its subject,
    /// a count, the subject's values, its history, the newest changes, and its kind by its id.
    fn sees_draft(store: &Store, reader: &str, id: &str, subject: &str) -> Vec<&'static str> {
        use collab_types::store::wire::{Command, Reply};
        let mut seen = Vec::new();
        let get = Command::Get {
            kind: DRAFT.to_owned(),
            id: id.to_owned(),
        };
        if matches!(read_as(store, reader, &get), Reply::Resource(Some(_))) {
            seen.push("get");
        }
        let listing = Command::Query(Query::of(DRAFT, 100));
        if let Reply::Page(page) = read_as(store, reader, &listing)
            && page.resources.iter().any(|(held, _)| held == id)
        {
            seen.push("listing");
        }
        let mut search = Query::of(DRAFT, 100);
        search
            .filters
            .push(Filter::Contains("subject".to_owned(), subject.to_owned()));
        if let Reply::Page(page) = read_as(store, reader, &Command::Query(search))
            && !page.resources.is_empty()
        {
            seen.push("search");
        }
        let count = Command::Count {
            kind: DRAFT.to_owned(),
            filters: vec![Filter::Contains("subject".to_owned(), subject.to_owned())],
        };
        if !matches!(read_as(store, reader, &count), Reply::Count(0)) {
            seen.push("count");
        }
        let values = Command::Values {
            kind: DRAFT.to_owned(),
            filters: Vec::new(),
            field: "subject".to_owned(),
        };
        if let Reply::Values(values) = read_as(store, reader, &values)
            && !values.is_empty()
        {
            seen.push("values");
        }
        let versions = Command::Versions {
            kind: DRAFT.to_owned(),
            id: id.to_owned(),
        };
        if let Reply::Versions(versions) = read_as(store, reader, &versions)
            && !versions.is_empty()
        {
            seen.push("history");
        }
        let newest = Command::Newest {
            within: id.to_owned(),
            limit: 100,
        };
        if let Reply::Newest { versions, .. } = read_as(store, reader, &newest)
            && versions.iter().any(|(_, held, _)| held == id)
        {
            seen.push("newest changes");
        }
        let kind = Command::KindOf { id: id.to_owned() };
        if matches!(read_as(store, reader, &kind), Reply::Kind(Some(held)) if held == DRAFT) {
            seen.push("kind");
        }
        seen
    }

    /// A draft is its author's until it is sent: placed by its own rule though it is nested in a
    /// mailbox every member reads, so another member finds it by no read at all (a get, a
    /// listing, a search, a count, a field's values, its history, the newest changes or its kind
    /// by its id alone), while its author finds it by every one. Once sent, every member reads
    /// it, and it is not taken back. Who reads each change is the store's to say too, whatever
    /// its writer marked: the draft's are Ada's alone, the mailbox's no one's alone.
    #[test]
    fn a_draft_is_read_by_its_author_alone_until_it_is_sent() {
        use collab_types::store::wire::Command;
        use tilo_actions::{MemberId, contract};
        let mut store = mailboxes();
        // Every write claims Bo alone reads it.
        let bo = contract::readers_facet(&[MemberId::person("bo")]);
        let facets = vec![tilo_actions::ActionFacet::new(
            tilo_actions::READERS_FACET,
            bo,
        )];
        let as_ = |who: &str| Stamp {
            invoker: who.to_owned(),
            context: Some(Box::new(tilo_actions::ActionContext {
                facets: facets.clone(),
                ..Default::default()
            })),
            ..Stamp::default()
        };
        let marked = |written: &[Written]| -> Vec<Option<Vec<String>>> {
            let stamp = |write: &Written| Stamp::of(&write.change).expect("stamped");
            let named = |stamp: Stamp| contract::readers_named(&stamp.context?.facets);
            written.iter().map(stamp).map(named).collect()
        };
        let mailbox = tilo_resource_store::wire::write(
            &mut store,
            Command::Put {
                kind: MAILBOX.to_owned(),
                id: "box".to_owned(),
                resource: Resource {
                    readers: MEMBERS.to_owned(),
                    parent: None,
                    order: None,
                    fields: BTreeMap::new(),
                    read: None,
                },
                stamp: as_("ada"),
            },
        )
        .unwrap();
        assert_eq!(
            marked(&mailbox),
            vec![None],
            "the mailbox's change is no one's alone"
        );
        let put = |store: &mut Store, subject: &str, sent: bool| {
            tilo_resource_store::wire::write(
                store,
                Command::Put {
                    kind: DRAFT.to_owned(),
                    id: "d1".to_owned(),
                    resource: draft(subject, sent),
                    stamp: as_("ada"),
                },
            )
        };
        let written = put(&mut store, "Quarterly plan", false).unwrap();
        assert!(
            written.iter().all(|write| write.readers == "ada"),
            "the draft is sealed to its author, not to the mailbox's readers: {:?}",
            written
                .iter()
                .map(|write| &write.readers)
                .collect::<Vec<_>>()
        );
        let ada = Some(vec![contract::reader_name(&MemberId::person("ada"))]);
        assert!(
            marked(&written).iter().all(|readers| *readers == ada),
            "{:?}",
            marked(&written)
        );
        let every = vec![
            "get",
            "listing",
            "search",
            "count",
            "values",
            "history",
            "newest changes",
            "kind",
        ];
        assert_eq!(
            sees_draft(&store, "bo", "d1", "Quarterly"),
            Vec::<&str>::new(),
            "another member reads nothing of an unsent draft"
        );
        assert_eq!(
            sees_draft(&store, "ada", "d1", "Quarterly"),
            every,
            "its author reads it every way"
        );

        put(&mut store, "Quarterly plan", true).unwrap();
        assert_eq!(
            sees_draft(&store, "bo", "d1", "Quarterly"),
            every,
            "every member reads a sent draft"
        );
        assert_eq!(sees_draft(&store, "ada", "d1", "Quarterly"), every);
        assert!(
            put(&mut store, "Quarterly plan", false).is_err(),
            "a sent draft is not taken back from the members who read it"
        );
    }

    /// A draft written where every member reads it, before its type named its readers, is read
    /// as the rule says once the store knows it: by its author alone while it is unsent, by no
    /// read at all for another member, and its history stays its author's once it is removed.
    #[test]
    fn a_draft_held_where_everyone_reads_is_read_by_its_rule() {
        use collab_types::store::wire::{Command, Reply};
        let mut store = mailboxes_unruled();
        let ada = Stamp {
            invoker: "ada".to_owned(),
            ..Stamp::default()
        };
        for (kind, id, resource) in [
            (
                MAILBOX,
                "box",
                Resource {
                    readers: MEMBERS.to_owned(),
                    parent: None,
                    order: None,
                    fields: BTreeMap::new(),
                    read: None,
                },
            ),
            (DRAFT, "d1", draft("Quarterly plan", false)),
        ] {
            tilo_resource_store::wire::write(
                &mut store,
                Command::Put {
                    kind: kind.to_owned(),
                    id: id.to_owned(),
                    resource,
                    stamp: ada.clone(),
                },
            )
            .unwrap();
        }
        assert_eq!(
            store.readers_of(DRAFT, "d1").as_deref(),
            Some(MEMBERS),
            "with no rule, the draft is where its mailbox is"
        );
        store.declare(draft_rule()).unwrap();
        assert!(
            store.misplaced(DRAFT, "d1"),
            "the draft is held where its rule does not place it"
        );
        assert_eq!(
            sees_draft(&store, "bo", "d1", "Quarterly"),
            Vec::<&str>::new(),
            "another member reads nothing of it, though its document is every member's"
        );
        assert_eq!(
            sees_draft(&store, "ada", "d1", "Quarterly"),
            vec![
                "get",
                "listing",
                "search",
                "count",
                "values",
                "history",
                "newest changes",
                "kind"
            ],
            "its author reads it every way"
        );
        tilo_resource_store::wire::write(
            &mut store,
            Command::Remove {
                kind: DRAFT.to_owned(),
                id: "d1".to_owned(),
                stamp: ada,
            },
        )
        .unwrap();
        let removed = Command::Removed {
            kind: DRAFT.to_owned(),
            parent: Some("box".to_owned()),
        };
        assert!(
            matches!(read_as(&store, "bo", &removed), Reply::Ids(ids) if ids.is_empty()),
            "another member is not told it was removed"
        );
        assert_eq!(
            sees_draft(&store, "bo", "d1", "Quarterly"),
            Vec::<&str>::new(),
            "nor reads its history once it is gone"
        );
        let seen = sees_draft(&store, "ada", "d1", "Quarterly");
        assert!(
            seen.contains(&"history"),
            "its author still reads its history"
        );
        assert!(
            seen.contains(&"kind"),
            "and what kind it was, by its id alone"
        );
    }

    /// A removal is a change of the document the item was in, so it is a version of the list the
    /// item left, naming who took it out and what it was; undo read from that version puts the
    /// item back.
    #[test]
    fn a_removal_is_a_version_of_the_list_it_left_and_undoing_it_there_brings_it_back() {
        use collab_types::store::wire::{Command, Reply};
        use tilo_resource_store::wire::{read, write};

        let mut store = issues();
        let at = |verb: &str, invocation: &str, moment: u64| Stamp {
            moment,
            ..stamp(verb, invocation)
        };
        let part = |title: &str| Resource {
            readers: MEMBERS.to_owned(),
            parent: None,
            order: None,
            fields: fields(title, "open"),
            read: None,
        };
        for command in [
            Command::Put {
                kind: ISSUE.to_owned(),
                id: "board".to_owned(),
                resource: part("Board"),
                stamp: at("make", "make", 1),
            },
            Command::Put {
                kind: ISSUE.to_owned(),
                id: "board/a".to_owned(),
                resource: resource("board", "a", "Plan", "open"),
                stamp: at("add", "add", 2),
            },
            Command::Remove {
                kind: ISSUE.to_owned(),
                id: "board/a".to_owned(),
                stamp: at("take out", "take out", 3),
            },
        ] {
            write(&mut store, command).unwrap();
        }
        // What the list took out, read as its own: the removed item, nested in it.
        let removed = Command::Removed {
            kind: ISSUE.to_owned(),
            parent: Some("board".to_owned()),
        };
        assert!(
            matches!(read(&store, &removed, &anyone), Some(Reply::Ids(ids)) if ids == ["board/a"]),
            "the list names what left it"
        );
        // The removal is a version of the list, with the actor and what it took out.
        let versions = match read(
            &store,
            &Command::Versions {
                kind: ISSUE.to_owned(),
                id: "board".to_owned(),
            },
            &anyone,
        ) {
            Some(Reply::Versions(versions)) => versions,
            other => panic!("the list's history is read: {other:?}"),
        };
        let removal = versions
            .iter()
            .find(|version| {
                version
                    .stamp
                    .as_ref()
                    .is_some_and(|stamp| stamp.invocation == "take out")
            })
            .expect("the removal is a version of the list it left");
        assert_eq!(
            removal.stamp.as_ref().map(|stamp| stamp.invoker.as_str()),
            Some("ada"),
            "the version names who took it out"
        );
        assert!(
            removal
                .nested
                .iter()
                .any(|nested| nested.id == "board/a" && !nested.made),
            "naming the item it took out"
        );
        // Undo from that version: it names the invocation, which puts the item back.
        write(
            &mut store,
            Command::Undo {
                invocation: "take out".to_owned(),
                stamp: Stamp {
                    undoes: Some("take out".to_owned()),
                    ..at("undo", "undo", 4)
                },
            },
        )
        .unwrap();
        let back = Command::Get {
            kind: ISSUE.to_owned(),
            id: "board/a".to_owned(),
        };
        assert!(
            matches!(read(&store, &back, &anyone), Some(Reply::Resource(Some(_)))),
            "undoing the list's removal brings the item back"
        );
    }

    /// A picture placed in a document's words, or kept in a map of its content, is named by the
    /// document as each write leaves it: a local edit and a peer's change name it, its readers
    /// alone find it, an edit that takes it out of the words names it no more, the snapshot a
    /// start reads keeps what the content names, and a document gone names nothing.
    #[test]
    fn a_picture_in_a_documents_content_is_named_by_the_document() {
        use collab_types::store::wire::{Command, Edit};
        use serde_json::json;
        use tilo_resource_store::wire::write;

        let (picture, kept) = ("a1".repeat(32), "b2".repeat(32));
        let (before, link) = ("Plan\n", format!("![the hall](tilo-blob://{picture})"));
        let words = format!("{before}{link}\nBook it.");
        let mut here = issues();
        let mut there = issues();
        let made = write(
            &mut here,
            Command::Batch(vec![
                Command::Put {
                    kind: ISSUE.to_owned(),
                    id: "doc".to_owned(),
                    resource: read_by("ada", "board", "a0", "Plan", "open"),
                    stamp: stamp("make", "i1"),
                },
                Command::Edit {
                    kind: ISSUE.to_owned(),
                    id: "doc".to_owned(),
                    edits: vec![
                        Edit::Splice {
                            field: "body".to_owned(),
                            at: 0,
                            delete: 0,
                            insert: words,
                        },
                        Edit::MapPut {
                            field: "images".to_owned(),
                            key: format!("tilo-blob://{kept}"),
                            value: json!("hall.jpg"),
                        },
                    ],
                    stamp: stamp("make", "i1"),
                },
            ]),
        )
        .unwrap();
        send(&made, &mut there);
        let ada = |readers: &str| readers == "ada";
        let bo = |readers: &str| readers == "bo";
        let doc = vec![(ISSUE.to_owned(), "doc".to_owned())];
        for (store, whose) in [(&here, "the writer's"), (&there, "a peer's")] {
            assert_eq!(store.naming_content(&picture, &ada), doc, "{whose} words");
            assert_eq!(store.naming_content(&kept, &ada), doc, "{whose} map");
            assert!(
                store.naming_content(&picture, &bo).is_empty(),
                "{whose}: who does not read the document finds nothing"
            );
        }

        // The picture leaves the words: nothing names it, the map still names its key.
        let edited = write(
            &mut here,
            Command::Edit {
                kind: ISSUE.to_owned(),
                id: "doc".to_owned(),
                edits: vec![Edit::Splice {
                    field: "body".to_owned(),
                    at: before.chars().count(),
                    delete: link.chars().count(),
                    insert: String::new(),
                }],
                stamp: stamp("edit", "i2"),
            },
        )
        .unwrap();
        send(&edited, &mut there);
        for (store, whose) in [(&here, "the writer's"), (&there, "a peer's")] {
            assert!(store.naming_content(&picture, &ada).is_empty(), "{whose}");
            assert_eq!(store.naming_content(&kept, &ada), doc, "{whose}");
        }

        // A start reads the snapshot of the content document, never the document itself.
        let content = here.content_doc(ISSUE, "doc").unwrap();
        let snapshot = here.snapshot(&content).unwrap();
        let mut started = issues();
        for write in &made {
            if write.doc != content {
                send(std::slice::from_ref(write), &mut started);
            }
        }
        let heads = there
            .content_document(ISSUE, "doc")
            .unwrap()
            .unwrap()
            .get_heads();
        assert!(
            started.restore(&content, &snapshot, &heads),
            "the snapshot is taken"
        );
        assert_eq!(
            started.naming_content(&kept, &ada),
            doc,
            "the snapshot keeps it"
        );
        assert!(started.naming_content(&picture, &ada).is_empty());

        // The document is removed: its content names nothing any more.
        here.remove(ISSUE, "doc", &stamp("remove", "i3")).unwrap();
        assert!(
            here.naming_content(&kept, &ada).is_empty(),
            "a removed document"
        );
    }

    /// A files tree chunk keeps each node's name as bytes and each file's content by hash, which
    /// names content by no address: what a chunk says is read through the tree, so no write of one
    /// is noted as naming content, on the writer, a peer, a start from its snapshot or a load, and
    /// what a chunk holds is kept all the same.
    #[test]
    fn a_files_tree_chunk_names_no_content() {
        use automerge::transaction::Transactable as _;
        use automerge::{ObjType, ReadDoc as _, ScalarValue};

        const TREE: &str = collab_types::FILES_TREE_KIND;
        // A file's content hash as the protocol writes it, and an address in a text, which the
        // protocol never writes: if a chunk named content, that text is what would name it.
        let hash = "a".repeat(64);
        let address = "e".repeat(64);
        let named = format!("tilo.content:{address}");
        let mut here = files_tree();
        let mut there = files_tree();
        let made = here
            .put(
                TREE,
                "chunk.0",
                Resource {
                    readers: MEMBERS.to_owned(),
                    parent: Some("files".to_owned()),
                    order: None,
                    fields: BTreeMap::new(),
                    read: None,
                },
                &stamp("make", "i1"),
            )
            .unwrap();
        send(&made, &mut there);
        // A node as the protocol writes it: its name as bytes, its file's hash as text.
        let node = |hash: &str| {
            let hash = hash.to_owned();
            move |tx: &mut automerge::transaction::Transaction<'_>, root: &automerge::ObjId| {
                let nodes = tx.put_object(root, "nodes", ObjType::Map)?;
                let node = tx.put_object(&nodes, "n1", ObjType::Map)?;
                tx.put(&node, "name", ScalarValue::Bytes(b"plan.md".to_vec()))?;
                tx.put(&node, "parent", "ROOT")?;
                tx.put(&node, "kind", "file")?;
                tx.put(&node, "hash", hash.as_str())?;
                tx.put(&node, "size", 12_u64)?;
                tx.put(&node, "mtime", 7_u64)?;
                tx.put(&node, "author", "ada")?;
                Ok(())
            }
        };
        let ((), written) = here
            .edit_content(TREE, "chunk.0", &stamp("write", "i2"), node(&hash))
            .unwrap();
        send(&[written.expect("the write is a change")], &mut there);
        // The hash a node keeps replaces the node's, and the chunk holds what was written.
        let held = |store: &mut Store| {
            let doc = store.content_document(TREE, "chunk.0").unwrap().unwrap();
            let (_, nodes) = doc.get(automerge::ROOT, "nodes").unwrap().unwrap();
            let (_, node) = doc.get(&nodes, "n1").unwrap().unwrap();
            match doc.get(&node, "hash").unwrap().unwrap().0 {
                automerge::Value::Scalar(value) => match value.as_ref() {
                    ScalarValue::Str(text) => text.to_string(),
                    other => panic!("the hash reads as a string: {other:?}"),
                },
                other @ automerge::Value::Object(_) => {
                    panic!("the hash reads as a value: {other:?}")
                }
            }
        };
        for (store, whose) in [(&mut here, "the writer's"), (&mut there, "a peer's")] {
            assert_eq!(held(store), hash, "{whose} chunk keeps what it wrote");
            assert!(
                store.naming_content(&hash, &anyone).is_empty(),
                "{whose}: a chunk's hash names no content"
            );
        }
        // A text naming content, which the tree protocol never writes, is noted by no one.
        let ((), written) = here
            .edit_content(TREE, "chunk.0", &stamp("write", "i3"), node(&named))
            .unwrap();
        assert!(written.is_some(), "the write is a change");
        assert_eq!(held(&mut here), named, "the chunk keeps the text it wrote");
        assert!(
            here.naming_content(&address, &anyone).is_empty(),
            "the writer notes no content"
        );
        // A start from the chunk's snapshot names nothing, and neither does a load of it.
        let content = here.content_doc(TREE, "chunk.0").unwrap();
        let snapshot = here.snapshot(&content).unwrap();
        let heads = here.document(&content).unwrap().get_heads();
        let mut started = files_tree();
        send(&made, &mut started);
        assert!(
            started.restore(&content, &snapshot, &heads),
            "the snapshot is taken"
        );
        assert!(
            started.naming_content(&address, &anyone).is_empty(),
            "a snapshot names nothing"
        );
        let bytes = here.document(&content).unwrap().save();
        let mut loaded = files_tree();
        send(&made, &mut loaded);
        loaded.load(&content, &bytes).unwrap();
        assert_eq!(held(&mut loaded), named, "a load keeps the chunk's text");
        assert!(
            loaded.naming_content(&address, &anyone).is_empty(),
            "a load names nothing"
        );
    }

    /// A record moved between reader sets writes both its content documents, the one it leaves
    /// emptied and the one it copies into: the index keeps each at the heads that write left it,
    /// so a snapshot of each, as a start reads it, is taken where the document stands.
    #[test]
    fn a_record_moved_between_readers_snapshots_both_its_contents_where_they_stand() {
        use automerge::transaction::Transactable as _;

        let mut here = issues();
        let put = |store: &mut Store, readers: &str, invocation: &str| {
            let resource = read_by(readers, "board", "a0", "Plan", "open");
            store
                .put(ISSUE, "doc", resource, &stamp("share", invocation))
                .unwrap()
        };
        put(&mut here, MEMBERS, "made");
        here.edit_content(ISSUE, "doc", &stamp("edit", "words"), |tx, root| {
            tx.put(root, "body", "words")
        })
        .unwrap();
        let moved = put(&mut here, "ada", "moved");
        let contents: Vec<&str> = moved
            .iter()
            .map(|write| write.doc.as_str())
            .filter(|doc| content_resource(doc).is_some())
            .collect();
        assert_eq!(contents.len(), 2, "both contents are written");
        for doc in contents {
            let heads = here.document(doc).unwrap().get_heads();
            let snapshot = here.snapshot(doc).unwrap();
            assert!(here.restore(doc, &snapshot, &heads), "{doc}");
        }
    }

    /// A record's content names a picture, and a peer names a second in it as the record moves
    /// from every member to one or from one to every member, with a key `w`, the key a record's
    /// document keeps its readers under, saying the other set. The peer's write survives the
    /// emptying of the content the move leaves, which takes away only what it saw. Whichever
    /// order the peer takes the move's changes in, on a store started again from disk, and on one
    /// started from the snapshots that one took, each picture is answered to whoever may read
    /// the record and the content that names it, and to nobody else. A key of the content says
    /// nothing of who reads it: a store started again never takes it for the readers it opens
    /// the content's sealed changes with, nor writes it into the content's snapshot.
    #[test]
    fn a_record_moved_between_readers_answers_each_picture_to_whoever_reads_what_names_it() {
        use automerge::transaction::Transactable as _;

        let (first, second) = ("a0".repeat(32), "a1".repeat(32));
        let link = |address: &str| format!("tilo-blob://{address}");
        // Ada reads what every member reads and what she alone does; Bo only the former.
        let ada = |readers: &str| readers == MEMBERS || readers == "ada";
        let bo = |readers: &str| readers == MEMBERS;
        let mut wrong = Vec::new();
        for (from, to) in [(MEMBERS, "ada"), ("ada", MEMBERS)] {
            for reversed in [false, true] {
                let (mut here, mut there) = (issues(), issues());
                let put = |store: &mut Store, readers: &str, invocation: &str| {
                    let resource = read_by(readers, "board", "a0", "Plan", "open");
                    store
                        .put(ISSUE, "doc", resource, &stamp("share", invocation))
                        .unwrap()
                };
                send(&put(&mut here, from, "made"), &mut there);
                let ((), named) = here
                    .edit_content(ISSUE, "doc", &stamp("edit", "named"), |tx, root| {
                        tx.put(root, "file", link(&first))
                    })
                    .unwrap();
                send(&Vec::from_iter(named), &mut there);
                let ((), late) = there
                    .edit_content(ISSUE, "doc", &stamp("edit", "late"), |tx, root| {
                        tx.put(root, "late", link(&second))?;
                        tx.put(root, "w", to)
                    })
                    .unwrap();
                let mut moved = put(&mut here, to, "moved");
                if reversed {
                    moved.reverse();
                }
                send(&moved, &mut there);
                send(&Vec::from_iter(late), &mut here);
                // A store started again from what `there` keeps, from disk.
                let mut restarted = issues();
                for doc in there.index().documents() {
                    restarted
                        .load(doc, &there.document(doc).unwrap().save())
                        .unwrap();
                }
                // And one started from the snapshots that one keeps, as a start after compaction.
                let mut compacted = issues();
                for doc in restarted.index().documents() {
                    let heads = restarted.document(doc).unwrap().get_heads();
                    let snapshot = restarted.snapshot(doc).unwrap();
                    assert!(compacted.restore(doc, &snapshot, &heads));
                }
                // The copy names the first picture where the record is now, read by its readers.
                // The content it left names the second, read only by those who read both the
                // record and that content: Ada alone, whichever way it moved.
                for (store, at) in [
                    (&here, "here"),
                    (&there, "there"),
                    (&restarted, "restarted"),
                    (&compacted, "compacted"),
                ] {
                    let cases = [
                        ("ada", &first, true),
                        ("ada", &second, true),
                        ("bo", &first, to == MEMBERS),
                        ("bo", &second, false),
                    ];
                    for (person, address, may) in cases {
                        let reads: &dyn Fn(&str) -> bool = if person == "ada" { &ada } else { &bo };
                        let answered = !store.naming_content(address, reads).is_empty();
                        if answered != may {
                            wrong.push(format!(
                                "{from} to {to}, reversed {reversed}, {at}: {person} answered {}… \
                                 {answered}, may read it {may}",
                                address.get(..4).unwrap_or_default()
                            ));
                        }
                    }
                    // The readers a sealed change to a content document opens with: its id's
                    // set, or none known, when the change names them itself.
                    for doc in store.index().documents() {
                        let (Some(_), Some((set, _))) =
                            (content_resource(doc), doc.split_once('/'))
                        else {
                            continue;
                        };
                        let readers = store.index().readers(doc).unwrap_or_default();
                        if !readers.is_empty() && collab_types::reader_set_name(readers) != set {
                            wrong.push(format!(
                                "{from} to {to}, reversed {reversed}, {at}: {doc} is read by \
                                 {readers}"
                            ));
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A record whose surface declares one field read-only beside editable ones, and a
    /// read-only field nested inside an editable one: what a direct edit may not write.
    fn tracked_record() -> tilo_actions::surface::Surface {
        super::toml_like(serde_json::json!({
            "kind": "tasks.tracker",
            "label": "Tracker",
            "version": 1,
            "verbs": [
                {"id": "type", "kind": "undoable", "writes": ["record"]},
                {"id": "edit-text", "kind": "undoable", "writes": ["record"]},
                {"id": "relay", "kind": "undoable", "writes": ["record"]},
            ],
            "fields": [
                {"path": "title", "type": "text"},
                {"path": "locked", "type": "text", "readonly": true},
                {"path": "meta", "stored": "record", "type": "text"},
                {"path": "meta.order", "owner": "meta", "type": "text", "readonly": true},
                {"path": "meta.note", "owner": "meta", "type": "text"},
            ],
            "types": [
                {"name": "tasks.tracker", "fields": [
                    {"name": "title", "type": "text"},
                    {"name": "locked", "type": "text"},
                    {"name": "meta", "type": {"named": "Meta"}},
                ]},
                {"name": "Meta", "fields": [
                    {"name": "order", "type": "text"},
                    {"name": "note", "type": "text"},
                ]},
            ],
        }))
    }

    /// A direct edit writes the fields of the record unit that offer edits: a read-only field,
    /// at the top level or nested inside an editable one, is its verbs' alone, and the store
    /// refuses a change that sets one as its peers do, whichever direct edit it names. The verb
    /// that owns the field writes it.
    #[test]
    fn a_type_stamped_change_writes_no_read_only_field_of_the_record_unit() {
        use automerge::transaction::Transactable as _;
        use automerge::{AutoCommit, ObjType, ROOT, ReadDoc as _};
        use tilo_resource_store::content_id;
        let doc_id = content_id(MEMBERS, "tasks.tracker", "t");
        let mut body = AutoCommit::new();
        body.put(ROOT, "title", "seed").unwrap();
        body.put(ROOT, "locked", "no").unwrap();
        let meta = body.put_object(ROOT, "meta", ObjType::Map).unwrap();
        body.put(&meta, "order", "a").unwrap();
        body.put(&meta, "note", "n").unwrap();
        body.commit_with(
            automerge::transaction::CommitOptions::default()
                .with_message(tilo_actions::FrameworkChange::Genesis.change_message()),
        );
        let bytes = body.save();
        let anyone = |_: &Proposal<'_>| true;
        let mut run = |verb: &str, write: &dyn Fn(&mut AutoCommit)| {
            let mut store = Store::new(crate::WORKSPACE);
            store
                .declare(Schema::of_app("so.tilo.test", &tracked_record()))
                .unwrap();
            store.load(&doc_id, &bytes).unwrap();
            let mut fork = body.fork();
            write(&mut fork);
            let hash = fork
                .commit_with(
                    automerge::transaction::CommitOptions::default()
                        .with_message(stamp(verb, "a direct edit").message()),
                )
                .unwrap();
            let written = Written {
                doc: doc_id.clone(),
                readers: MEMBERS.to_owned(),
                change: fork.get_change_by_hash(&hash).unwrap(),
            };
            deliver(&[written], &mut store, &anyone)
        };
        for verb in ["type", "edit-text"] {
            let title = run(verb, &|doc| doc.put(ROOT, "title", "x").unwrap());
            let note = run(verb, &|doc| {
                let meta = doc.get(ROOT, "meta").unwrap().unwrap().1;
                doc.put(&meta, "note", "x").unwrap();
            });
            let locked = run(verb, &|doc| doc.put(ROOT, "locked", "yes").unwrap());
            let order = run(verb, &|doc| {
                let meta = doc.get(ROOT, "meta").unwrap().unwrap().1;
                doc.put(&meta, "order", "z").unwrap();
            });
            let unlisted = run(verb, &|doc| doc.put(ROOT, "zzz", "kept").unwrap());
            assert!(
                title.is_empty() && note.is_empty(),
                "{verb}: honest edits: {title:?} {note:?}"
            );
            assert!(
                unlisted.is_empty(),
                "{verb}: a root key the surface names no field for: {unlisted:?}"
            );
            assert!(
                format!("{locked:?}").contains("read-only field locked"),
                "{verb}: store admitted a read-only top-level field: {locked:?}"
            );
            assert!(
                format!("{order:?}").contains("read-only field meta.order"),
                "{verb}: store admitted a nested read-only field: {order:?}"
            );
        }
        let relayed = run("relay", &|doc| doc.put(ROOT, "locked", "yes").unwrap());
        assert!(
            relayed.is_empty(),
            "the verb that owns the field writes it: {relayed:?}"
        );
    }

    /// Terminal's session as the app publishes it.
    fn terminal_session() -> tilo_actions::surface::Surface {
        let fleet: serde_json::Value =
            serde_json::from_str(include_str!("../../../../apps/tl/terminal/fleet.json")).unwrap();
        let package: serde_json::Value =
            serde_json::from_str(fleet["surface"].as_str().unwrap()).unwrap();
        let session = package["resources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|resource| resource["kind"] == "tl.so.tilo.terminal.Session")
            .expect("Terminal publishes its session");
        super::toml_like(session.clone())
    }

    /// Where a terminal session runs and the shell it shows are its actions' alone: a text edit,
    /// as an agent asks for one, of either is refused, and one of its title still writes.
    #[test]
    fn a_text_edit_of_where_a_terminal_runs_or_its_shell_is_refused() {
        use automerge::transaction::{CommitOptions, Transactable as _};
        use automerge::{AutoCommit, ROOT};
        use tilo_resource_store::content_id;
        let session = terminal_session();
        let path = |title: &str| {
            let field = session.fields.iter().find(|field| field.title == title);
            field.expect("a session field").path.clone()
        };
        let doc_id = content_id(MEMBERS, &session.kind, "t");
        let mut body = AutoCommit::new();
        for title in ["title", "target", "shell"] {
            body.put(ROOT, path(title).as_str(), "seed").unwrap();
        }
        body.commit_with(
            CommitOptions::default()
                .with_message(tilo_actions::FrameworkChange::Genesis.change_message()),
        );
        let bytes = body.save();
        let anyone = |_: &Proposal<'_>| true;
        let mut text_edit = |key: &str| {
            let mut store = Store::new(crate::WORKSPACE);
            store
                .declare(Schema::of_app("so.tilo.terminal", &session))
                .unwrap();
            store.load(&doc_id, &bytes).unwrap();
            let mut fork = body.fork();
            fork.put(ROOT, key, "host").unwrap();
            let hash = fork
                .commit_with(
                    CommitOptions::default()
                        .with_message(stamp("edit-text", "a text edit").message()),
                )
                .unwrap();
            let written = Written {
                doc: doc_id.clone(),
                readers: MEMBERS.to_owned(),
                change: fork.get_change_by_hash(&hash).unwrap(),
            };
            deliver(&[written], &mut store, &anyone)
        };
        for owned in ["target", "shell"] {
            let key = path(owned);
            let refused = text_edit(&key);
            assert!(
                format!("{refused:?}").contains(&format!("read-only field {key}")),
                "the store admitted a text edit of `{owned}`: {refused:?}"
            );
        }
        let typed = text_edit(&path("title"));
        assert!(typed.is_empty(), "the title offers an edit: {typed:?}");
    }

    /// A take-back of a step that wrote a unit writes that unit back: an undo of a notice the
    /// board showed is admitted, and the notice goes. A take-back writes only what the step it
    /// takes back wrote.
    #[test]
    fn an_undo_of_a_notice_step_takes_the_notice_back() {
        use automerge::ReadDoc as _;
        use collab_types::store::wire::{Command, Edit};
        use serde_json::json;
        use tilo_resource_store::wire::write;

        let mut store = issues();
        store
            .declare(Schema::of_app(
                "so.tilo.test",
                &super::notice_board_surface(),
            ))
            .unwrap();
        write(
            &mut store,
            Command::Put {
                kind: "test.notice-board".to_owned(),
                id: "b".to_owned(),
                resource: Resource {
                    readers: MEMBERS.to_owned(),
                    parent: None,
                    order: None,
                    fields: BTreeMap::new(),
                    read: None,
                },
                stamp: stamp("type", "i0"),
            },
        )
        .unwrap();
        // The board shows a notice: the step the person takes back.
        write(
            &mut store,
            Command::Edit {
                kind: "test.notice-board".to_owned(),
                id: "b".to_owned(),
                edits: vec![Edit::MapPut {
                    field: "notices".to_owned(),
                    key: "n1".to_owned(),
                    value: json!({ "title": "a notice" }),
                }],
                stamp: stamp("show-notice", "i1"),
            },
        )
        .expect("a notice verb writes the notices unit");
        write(
            &mut store,
            Command::Undo {
                invocation: "i1".to_owned(),
                stamp: Stamp {
                    undoes: Some("i1".to_owned()),
                    ..stamp("$undo", "i2")
                },
            },
        )
        .expect("the take-back writes the unit its step wrote");
        let gone = match store.content("test.notice-board", "b").unwrap() {
            Some((doc, root)) => match doc.get(&root, "notices").unwrap() {
                Some((automerge::Value::Object(automerge::ObjType::Map), notices)) => {
                    doc.get(&notices, "n1").unwrap().is_none()
                }
                held => held.is_none(),
            },
            None => true,
        };
        assert!(gone, "the notice the step showed is gone");
    }

    /// A step through history a device took back is admitted by another holder, which judges it
    /// by the verb its step names: an undo of a notice the board showed writes the notices unit
    /// its step wrote, and the notice goes.
    #[test]
    fn a_received_undo_of_a_notice_step_writes_the_notices_unit() {
        use automerge::transaction::Transactable as _;
        use automerge::{AutoCommit, ROOT, ReadDoc as _};
        use collab_types::store::wire::{Command, Edit};
        use serde_json::json;
        use tilo_resource_store::content_id;
        use tilo_resource_store::wire::write;

        let anyone = |_: &Proposal<'_>| true;
        let board = || {
            let mut store = issues();
            store
                .declare(Schema::of_app(
                    "so.tilo.test",
                    &super::notice_board_surface(),
                ))
                .unwrap();
            write(
                &mut store,
                Command::Put {
                    kind: "test.notice-board".to_owned(),
                    id: "b".to_owned(),
                    resource: Resource {
                        readers: MEMBERS.to_owned(),
                        parent: None,
                        order: None,
                        fields: BTreeMap::new(),
                        read: None,
                    },
                    stamp: stamp("type", "i0"),
                },
            )
            .unwrap();
            store
        };
        // The device shows a notice, the step it takes back.
        let mut device = board();
        let shown = write(
            &mut device,
            Command::Edit {
                kind: "test.notice-board".to_owned(),
                id: "b".to_owned(),
                edits: vec![Edit::MapPut {
                    field: "notices".to_owned(),
                    key: "n1".to_owned(),
                    value: json!({ "title": "a notice" }),
                }],
                stamp: stamp("show-notice", "i1"),
            },
        )
        .expect("a notice verb writes the notices unit");
        let mut holder = board();
        assert!(deliver(&shown, &mut holder, &anyone).is_empty());
        // The device takes the step back, under the step's own name for it.
        let mut context =
            tilo_actions::ActionContext::for_resource("b", "test.notice-board", "Board");
        context.what = Some(tilo_actions::Did::History(
            tilo_actions::entry::HistoryStep {
                op: tilo_actions::HistoryOp::Undo,
                steps: 1,
                of: None,
                undoes: Some("i1".to_owned()),
                verb: "show-notice".to_owned(),
            },
        ));
        let undo = Stamp {
            context: Some(Box::new(context)),
            ..stamp(Stamp::UNDO_VERB, "i2")
        };
        let doc_id = content_id(MEMBERS, "test.notice-board", "b");
        let (held, _) = device.content("test.notice-board", "b").unwrap().unwrap();
        let mut fork = AutoCommit::from(held.clone());
        let notices = fork.get(ROOT, "notices").unwrap().unwrap().1;
        fork.delete(&notices, "n1").unwrap();
        let hash = fork
            .commit_with(
                automerge::transaction::CommitOptions::default().with_message(undo.message()),
            )
            .unwrap();
        let taken_back = Written {
            doc: doc_id,
            readers: MEMBERS.to_owned(),
            change: fork.get_change_by_hash(&hash).unwrap(),
        };
        assert_eq!(
            deliver(&[taken_back], &mut holder, &anyone),
            [],
            "the take-back writes the unit its step wrote"
        );
        let gone = match holder.content("test.notice-board", "b").unwrap() {
            Some((doc, root)) => match doc.get(&root, "notices").unwrap() {
                Some((automerge::Value::Object(automerge::ObjType::Map), notices)) => {
                    doc.get(&notices, "n1").unwrap().is_none()
                }
                held => held.is_none(),
            },
            None => true,
        };
        assert!(gone, "the notice the step showed is gone");
    }

    /// A selective restore of a record whose version held a unit writes that unit back: the
    /// restore is admitted, and the record comes to read as the version did.
    #[test]
    fn a_selective_restore_of_a_notice_step_is_admitted() {
        use collab_types::store::wire::{Command, Edit};
        use serde_json::json;
        use tilo_resource_store::wire::{draft, write};

        let mut store = issues();
        store
            .declare(Schema::of_app(
                "so.tilo.test",
                &super::notice_board_surface(),
            ))
            .unwrap();
        write(
            &mut store,
            Command::Put {
                kind: "test.notice-board".to_owned(),
                id: "b".to_owned(),
                resource: Resource {
                    readers: MEMBERS.to_owned(),
                    parent: None,
                    order: None,
                    fields: BTreeMap::new(),
                    read: None,
                },
                stamp: stamp("type", "i0"),
            },
        )
        .unwrap();
        write(
            &mut store,
            Command::Edit {
                kind: "test.notice-board".to_owned(),
                id: "b".to_owned(),
                edits: vec![Edit::MapPut {
                    field: "notices".to_owned(),
                    key: "n1".to_owned(),
                    value: json!({ "title": "a notice" }),
                }],
                stamp: stamp("show-notice", "i1"),
            },
        )
        .expect("a notice verb writes the notices unit");
        // The person answers the notice: the step a restore of the earlier version takes back.
        write(
            &mut store,
            Command::Edit {
                kind: "test.notice-board".to_owned(),
                id: "b".to_owned(),
                edits: vec![Edit::MapPut {
                    field: "notices".to_owned(),
                    key: "n1".to_owned(),
                    value: json!({ "title": "a notice", "chosen": "archive" }),
                }],
                stamp: stamp("show-notice", "i2"),
            },
        )
        .expect("the answer writes the notices unit");
        let version = {
            let (doc, _) = store
                .content("test.notice-board", "b")
                .unwrap()
                .expect("the board has content");
            doc.get_changes(&[])
                .into_iter()
                .find(|change| Stamp::of(change).is_some_and(|stamp| stamp.invocation == "i1"))
                .expect("the show-notice step is in the board's history")
                .hash()
                .0
        };
        let mut version_hex = String::with_capacity(64);
        {
            use std::fmt::Write as _;
            for byte in version {
                write!(version_hex, "{byte:02x}").unwrap();
            }
        }
        let restore = draft(
            &mut store,
            Command::Restore {
                resources: vec![("test.notice-board".to_owned(), "b".to_owned())],
                change: version_hex,
                only: None,
                live: None,
                stamp: stamp("$restore", "i3"),
            },
        )
        .expect("the version is the board's");
        assert!(
            !restore.is_empty(),
            "the version held no notice to put back"
        );
        let anyone = |_: &Proposal<'_>| true;
        let refused = deliver(&restore, &mut store, &anyone);
        assert!(
            refused.is_empty(),
            "a restore of what the version held is refused: {refused:?}"
        );
    }
}

/// An app's records, as a window that runs with no workspace keeps and reads them: through the
/// record commands a workspace answers.
mod records {
    use automerge::ReadDoc as _;
    use automerge::transaction::Transactable as _;
    use collab_types::store::wire::{Bytes, Command, RECORD_PAGE_BYTES, Reply};
    use tilo_resource_store::{LocalPort, Port};

    /// The record `id`'s changes past `after`, joined from every page, and its heads.
    fn read(port: &LocalPort, id: &str, after: &[automerge::ChangeHash]) -> (Vec<u8>, Vec<String>) {
        let after: Vec<String> = after.iter().map(ToString::to_string).collect();
        let (mut joined, mut from) = (Vec::new(), 0);
        loop {
            let reply = port
                .command(Command::RecordChanges {
                    record: Some(id.to_owned()),
                    after: after.clone(),
                    from,
                })
                .unwrap();
            let Reply::RecordChanges {
                changes,
                heads,
                next,
                pending: false,
                ..
            } = reply
            else {
                panic!("a page of the record: {reply:?}");
            };
            joined.extend(changes.0);
            match next {
                Some(next) => from = next,
                None => return (joined, heads),
            }
        }
    }

    /// `changes` of the record `id`, in runs.
    fn write(port: &LocalPort, id: &str, changes: &[u8]) {
        let runs: Vec<&[u8]> = changes.chunks(RECORD_PAGE_BYTES).collect();
        for (index, run) in runs.iter().enumerate() {
            let reply = port
                .command(Command::RecordChange {
                    record: Some(id.to_owned()),
                    changes: Bytes(run.to_vec()),
                    more: index < runs.len().saturating_sub(1),
                    commit: None,
                })
                .unwrap();
            assert!(matches!(reply, Reply::Written), "{reply:?}");
        }
    }

    /// A record's first write founds it, larger than a page; it reads back whole in pages, then
    /// only what changed past the heads a reader holds; the app's listing names it; and a record
    /// command naming no record has no route here to fall back on.
    #[test]
    fn a_local_port_keeps_an_app_s_records() {
        let port = LocalPort::in_memory().named("so.tilo.lang.tasks");
        let mut doc = automerge::AutoCommit::new();
        let large: String = (0..RECORD_PAGE_BYTES + 1000)
            .map(|at| char::from(b'a' + u8::try_from(at % 26).unwrap()))
            .collect();
        doc.put(automerge::ROOT, "title", large).unwrap();
        doc.commit();
        write(&port, "doc-1", &doc.save_after(&[]));

        let (whole, heads) = read(&port, "doc-1", &[]);
        let mut copy = automerge::AutoCommit::load(&whole).unwrap();
        assert_eq!(copy.get_heads(), doc.get_heads(), "the record reads whole");
        assert_eq!(heads, vec![doc.get_heads()[0].to_string()]);

        let held = doc.get_heads();
        doc.put(automerge::ROOT, "done", true).unwrap();
        doc.commit();
        write(&port, "doc-1", &doc.save_after(&held));
        let (changes, heads) = read(&port, "doc-1", &held);
        assert_eq!(
            changes,
            doc.save_after(&held),
            "only the change past the reader's heads"
        );
        assert_eq!(heads, vec![doc.get_heads()[0].to_string()]);
        assert_eq!(
            read(&port, "doc-2", &[]),
            (Vec::new(), Vec::new()),
            "a record it holds none of"
        );

        let listed = port.command(Command::Records).unwrap();
        assert!(
            matches!(&listed, Reply::Ids(ids) if ids == &["doc-1"]),
            "{listed:?}"
        );
        assert!(
            port.command(Command::RecordChanges {
                record: None,
                after: Vec::new(),
                from: 0,
            })
            .is_err()
        );
    }

    /// A record written before the store opened again reads back from the directory the port
    /// kept it in, and a store document and a record do not read as one another.
    #[test]
    fn a_local_port_keeps_an_app_s_record_on_disk() {
        let dir = std::env::temp_dir().join(format!(
            "tilo-resource-store-records-kept-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        {
            let port = LocalPort::at(dir.clone()).unwrap().named("so.tilo.notes");
            let mut doc = automerge::AutoCommit::new();
            doc.put(automerge::ROOT, "title", "a note").unwrap();
            doc.commit();
            write(&port, "doc-1", &doc.save_after(&[]));
        }

        let port = LocalPort::at(dir.clone()).unwrap().named("so.tilo.notes");
        let records = port.records();
        assert_eq!(
            records
                .iter()
                .map(|(id, _)| id.as_str())
                .collect::<Vec<_>>(),
            ["doc-1"],
            "the port lists the record it kept"
        );
        let (whole, heads) = read(&port, "doc-1", &[]);
        let mut copy = automerge::AutoCommit::load(&whole).unwrap();
        let read_heads: Vec<automerge::ChangeHash> =
            heads.iter().map(|head| head.parse().unwrap()).collect();
        assert_eq!(
            copy.get_heads(),
            read_heads,
            "the record reads back at the heads it was written at"
        );
        let title = match copy.get(automerge::ROOT, "title").unwrap().unwrap().0 {
            automerge::Value::Scalar(scalar) => match scalar.as_ref() {
                automerge::ScalarValue::Str(text) => text.to_string(),
                other => panic!("the title reads as a scalar: {other:?}"),
            },
            other @ automerge::Value::Object(_) => panic!("the title reads as a value: {other:?}"),
        };
        assert_eq!(title, "a note", "the record keeps what it held");
        assert!(
            port.documents().is_empty(),
            "a record is no store document: {:?}",
            port.documents()
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// The device's store as a window that runs with no workspace holds it: a port in this process.
mod port {
    use super::*;
    use collab_types::store::Resource;
    use collab_types::store::wire::{Command, Reply};
    use tilo_resource_store::{LocalPort, Port, Stamp};

    /// A directory no other test here reads, beside the process's own.
    fn dir(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("tilo-resource-store-{name}-{}", std::process::id()))
    }

    #[test]
    fn a_local_port_answers_the_store_s_commands_and_keeps_them_on_disk() {
        let dir = dir("port");
        let _ = std::fs::remove_dir_all(&dir);
        let port = LocalPort::at(dir.clone()).unwrap();
        let mut fields = BTreeMap::new();
        fields.insert("title".to_owned(), Cell::One("Notes".into()));
        fields.insert("state".to_owned(), Cell::One("open".into()));
        let written = port
            .command(Command::Put {
                kind: ISSUE.to_owned(),
                id: "i1".to_owned(),
                resource: Resource {
                    readers: "everyone".to_owned(),
                    parent: Some("board".to_owned()),
                    order: Some("a1".to_owned()),
                    fields,
                    read: None,
                },
                stamp: Stamp::default(),
            })
            .unwrap();
        assert!(matches!(written, Reply::Written), "{written:?}");
        let documents = port.documents();
        assert_eq!(documents.len(), 1, "the store placed it in one document");
        drop(port);

        // What the port kept reads again when a store opens the same directory.
        let port = LocalPort::at(dir.clone()).unwrap();
        let read = port
            .command(Command::Get {
                kind: ISSUE.to_owned(),
                id: "i1".to_owned(),
            })
            .unwrap();
        let Reply::Resource(Some(indexed)) = read else {
            panic!("the resource the port wrote reads: {read:?}");
        };
        assert_eq!(
            indexed.fields.get("title"),
            Some(&Cell::One("Notes".into()))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

mod outside_effects {
    //! Admitting a queued outside effect: the app whose package wrote it declares the capability it
    //! carries out, and a type whose reader rule keeps its parent's readers is still nested only
    //! where its parent's type nests it.
    use std::collections::BTreeMap;

    use collab_types::store::{Cell, Resource};
    use tilo_actions::surface::ReaderRule;
    use tilo_resource_store::{
        Expected, Field, FieldKind, Proposal, Received, Refusal, Schema, Stamp, Store, Type, Verb,
        Writes, Written,
    };

    const ITEM: &str = "tl.so.example.Item";
    const EFFECT: &str = "tilolang.effect";

    fn text(name: &str) -> Field {
        Field {
            name: name.to_owned(),
            kind: FieldKind::Scalar,
            value: Expected::Text,
            optional: true,
            merges: false,
        }
    }

    fn flag(name: &str) -> Field {
        Field {
            name: name.to_owned(),
            kind: FieldKind::Scalar,
            value: Expected::Bool,
            optional: true,
            merges: false,
        }
    }

    /// The schema of an app that queues outside effects on its items: its surface declares the entry
    /// a send waits in, as every app's does, read by its author alone.
    fn schema(outside: &[(&str, &[&str])]) -> Schema {
        Schema {
            kind: String::new(),
            types: vec![
                Type {
                    name: ITEM.to_owned(),
                    fields: vec![text("title")],
                    nested: Vec::new(),
                    live: None,
                    founding: Vec::new(),
                    origin: None,
                    version: 1,
                },
                Type {
                    name: EFFECT.to_owned(),
                    fields: vec![
                        text("doc"),
                        text("entry"),
                        text("app"),
                        text("capability"),
                        text("payload"),
                        text("owner"),
                        text("state"),
                        text("detail"),
                        text("outcome"),
                        text("reason"),
                        text("held_until"),
                        flag("settled"),
                    ],
                    nested: Vec::new(),
                    live: None,
                    founding: Vec::new(),
                    origin: None,
                    version: 1,
                },
            ],
            verbs: vec![Verb {
                name: "send".to_owned(),
                writes: BTreeMap::from([(ITEM.to_owned(), Writes::default())]),
                outside: outside
                    .iter()
                    .map(|(surface, capabilities)| {
                        (
                            (*surface).to_owned(),
                            capabilities.iter().map(|c| (*c).to_owned()).collect(),
                        )
                    })
                    .collect(),
                ..Verb::default()
            }],
            readers: BTreeMap::from([(
                EFFECT.to_owned(),
                ReaderRule::Author {
                    until: None,
                    here: false,
                },
            )]),
            queues: BTreeMap::new(),
            units: BTreeMap::new(),
            owners: BTreeMap::new(),
            ..Schema::default()
        }
    }

    fn store(schema: Schema) -> Store {
        let mut store = Store::new(crate::WORKSPACE);
        store.declare(schema).unwrap();
        store
    }

    fn stamp(verb: &str, invocation: &str) -> Stamp {
        Stamp {
            invoked: String::new(),
            verb: verb.to_owned(),
            invoker: "ada".to_owned(),
            invocation: invocation.to_owned(),
            membership: vec!["m1".to_owned()],
            ..Stamp::default()
        }
    }

    fn item(store: &mut Store) -> Vec<Written> {
        store
            .put(
                ITEM,
                "i",
                Resource {
                    readers: String::new(),
                    parent: None,
                    order: None,
                    fields: BTreeMap::from([("title".to_owned(), Cell::One("Hi".into()))]),
                    read: None,
                },
                &stamp("send", "i1"),
            )
            .unwrap()
    }

    fn entry(store: &mut Store, app: &str, capability: &str) -> Vec<Written> {
        store
            .put(
                EFFECT,
                "e",
                Resource {
                    readers: "ada".to_owned(),
                    parent: Some("i".to_owned()),
                    order: None,
                    fields: BTreeMap::from([
                        ("doc".to_owned(), Cell::One("d".into())),
                        ("entry".to_owned(), Cell::One("e".into())),
                        ("app".to_owned(), Cell::One(app.into())),
                        ("capability".to_owned(), Cell::One(capability.into())),
                        ("payload".to_owned(), Cell::One("{}".into())),
                        ("owner".to_owned(), Cell::One("dev".into())),
                        ("settled".to_owned(), Cell::One(false.into())),
                    ]),
                    read: None,
                },
                &stamp("send", "i2"),
            )
            .unwrap()
    }

    /// Carries `written` to `to`, as sync does, answered by why each refused one was refused.
    fn deliver(written: &[Written], to: &mut Store) -> Vec<Refusal> {
        let mut refused = Vec::new();
        for write in written {
            refused.extend(
                to.receive(
                    &write.doc,
                    &write.readers,
                    vec![Received {
                        change: write.change.clone(),
                        author: [7; 32],
                        claimed: None,
                    }],
                    &|_: &Proposal<'_>| true,
                )
                .unwrap()
                .into_iter()
                .map(|(_, why)| why),
            );
        }
        refused
    }

    fn refused(written: &[Written], to: &mut Store) -> String {
        let refused = deliver(written, to);
        let [Refusal::Undeclared(why)] = &refused[..] else {
            panic!("the write is refused as undeclared: {refused:?}");
        };
        why.clone()
    }

    /// An app queues a send its surface does not declare: admission refuses it, so no app queues a
    /// capability it was never granted.
    #[test]
    fn an_undeclared_capability_is_refused_when_it_is_queued() {
        let declared = schema(&[("tl.so.example", &["imap.check"])]);
        let mut writer = store(declared.clone());
        let mut there = store(declared);
        deliver(&item(&mut writer), &mut there);
        let why = refused(&entry(&mut writer, "so.example", "smtp.send"), &mut there);
        assert!(
            why.contains("declares no outside capability `smtp.send`"),
            "{why}"
        );
    }

    /// An app declares the capability it queues: the entry is admitted, naming the app whose package
    /// wrote it.
    #[test]
    fn a_declared_capability_is_admitted_for_the_app_that_declared_it() {
        let declared = schema(&[("tl.so.example", &["smtp.send"])]);
        let mut writer = store(declared.clone());
        let mut there = store(declared);
        deliver(&item(&mut writer), &mut there);
        let admitted = deliver(&entry(&mut writer, "so.example", "smtp.send"), &mut there);
        assert!(
            admitted.is_empty(),
            "the app declares the capability it queues: {admitted:?}"
        );
    }

    /// An entry claiming another app queued it is refused: the app an entry is for is the one whose
    /// package wrote it, never what the entry says of itself.
    #[test]
    fn an_entry_claiming_another_app_queued_it_is_refused() {
        let declared = schema(&[("tl.so.example", &["smtp.send"])]);
        let mut writer = store(declared.clone());
        let mut there = store(declared);
        deliver(&item(&mut writer), &mut there);
        let why = refused(&entry(&mut writer, "so.tilo.mail", "smtp.send"), &mut there);
        assert!(why.contains("whose package wrote it not"), "{why}");
    }

    /// A type whose reader rule keeps its parent's readers (`author until ready`, once it is ready)
    /// is nested only where its parent's type nests it: the rule's own document does not place it
    /// elsewhere any more.
    #[test]
    fn a_ruled_kind_that_keeps_its_parents_readers_is_nested_where_its_parent_nests_it() {
        let schema = || Schema {
            kind: String::new(),
            types: vec![
                Type {
                    name: "Holder".to_owned(),
                    fields: Vec::new(),
                    nested: Vec::new(),
                    live: None,
                    founding: Vec::new(),
                    origin: None,
                    version: 1,
                },
                Type {
                    name: "Ruled".to_owned(),
                    fields: vec![flag("ready")],
                    nested: Vec::new(),
                    live: None,
                    founding: Vec::new(),
                    origin: None,
                    version: 1,
                },
            ],
            verbs: Vec::new(),
            readers: BTreeMap::from([(
                "Ruled".to_owned(),
                ReaderRule::Author {
                    until: Some("ready".to_owned()),
                    here: false,
                },
            )]),
            queues: BTreeMap::new(),
            units: BTreeMap::new(),
            owners: BTreeMap::new(),
            ..Schema::default()
        };
        let held = |ready: bool| {
            let mut writer = store(schema());
            let mut there = store(schema());
            let holder = writer
                .put("Holder", "h", Resource::default(), &stamp("create", "i1"))
                .unwrap();
            deliver(&holder, &mut there);
            let ruled = writer
                .put(
                    "Ruled",
                    "r",
                    Resource {
                        // Its author alone reads it until `ready`, then every member, as its parent
                        // is read: what its rule gives, which the writer names as a store placing it
                        // by the rule does.
                        readers: if ready {
                            "*".to_owned()
                        } else {
                            "ada".to_owned()
                        },
                        parent: Some("h".to_owned()),
                        fields: BTreeMap::from([("ready".to_owned(), Cell::One(ready.into()))]),
                        ..Resource::default()
                    },
                    &stamp("create", "i2"),
                )
                .unwrap();
            deliver(&ruled, &mut there)
        };
        let refused = held(true);
        let [Refusal::Undeclared(why)] = &refused[..] else {
            panic!("the write is refused as undeclared: {refused:?}");
        };
        assert!(why.contains("nests no `Ruled`"), "{why}");
        // Its author alone reads it until then: a document of its own, not its parent's.
        let alone = held(false);
        assert!(
            alone.is_empty(),
            "its author alone reads it, in a document of its own: {alone:?}"
        );
    }

    /// The entry `store` wrote as `entry(...)`, written again with the fields a settlement adds:
    /// the effect taken back before it went.
    fn settled(store: &mut Store, outcome: &str) -> Vec<Written> {
        store
            .put(
                EFFECT,
                "e",
                Resource {
                    readers: "ada".to_owned(),
                    parent: Some("i".to_owned()),
                    order: None,
                    fields: BTreeMap::from([
                        ("doc".to_owned(), Cell::One("d".into())),
                        ("entry".to_owned(), Cell::One("e".into())),
                        ("app".to_owned(), Cell::One("so.example".into())),
                        ("capability".to_owned(), Cell::One("smtp.send".into())),
                        ("payload".to_owned(), Cell::One("{}".into())),
                        ("owner".to_owned(), Cell::One("dev".into())),
                        ("settled".to_owned(), Cell::One(true.into())),
                        ("outcome".to_owned(), Cell::One(outcome.into())),
                        (
                            "reason".to_owned(),
                            Cell::One("Taken back before it went".into()),
                        ),
                    ]),
                    read: None,
                },
                &stamp("send", "i3"),
            )
            .unwrap()
    }

    /// Taking back the effect it queued is the action's own change: the entry settles as
    /// withdrawn, and admission takes it. An action says that and nothing else of how an effect
    /// went.
    #[test]
    fn an_action_takes_back_the_effect_it_queued() {
        let declared = schema(&[("tl.so.example", &["smtp.send"])]);
        let mut writer = store(declared.clone());
        let mut there = store(declared);
        deliver(&item(&mut writer), &mut there);
        deliver(&entry(&mut writer, "so.example", "smtp.send"), &mut there);
        let taken_back = deliver(&settled(&mut writer, "withdrawn"), &mut there);
        assert!(
            taken_back.is_empty(),
            "taking the effect back is admitted: {taken_back:?}"
        );
    }

    /// An action saying its effect went — anything but that it was taken back — is refused: only
    /// the device that carried it out says how it went.
    #[test]
    fn an_action_says_no_other_word_of_how_its_effect_went() {
        let declared = schema(&[("tl.so.example", &["smtp.send"])]);
        let mut writer = store(declared.clone());
        let mut there = store(declared);
        deliver(&item(&mut writer), &mut there);
        deliver(&entry(&mut writer, "so.example", "smtp.send"), &mut there);
        let why = refused(&settled(&mut writer, "sent"), &mut there);
        assert!(why.contains("may not change a queued effect"), "{why}");
    }
}

/// The content a resource's fields name is found by its address, as every commit leaves it: a
/// put names it, an edit that drops the reference and a removal take it back, a move to other
/// readers files it under them, and a document the store forgets names nothing.
#[test]
fn the_content_a_resource_names_is_found_by_its_address_as_commits_leave_it() {
    const ATTACHED: &str = "Attached";
    let (sent, other) = ("a1".repeat(32), "b2".repeat(32));
    let attached = |id: &str, field: &str, value: String| {
        let mut fields = BTreeMap::new();
        fields.insert(field.to_owned(), Cell::One(Value::Text(value)));
        Change::Put {
            kind: ATTACHED.to_owned(),
            id: id.to_owned(),
            parent: Some("message".to_owned()),
            order: None,
            fields,
        }
    };
    let naming = |index: &Index, address: &str| -> Vec<(String, String, String)> {
        let mut found: Vec<_> = index
            .naming_content(address)
            .map(|(kind, id, readers, _)| (kind.to_owned(), id.to_owned(), readers.to_owned()))
            .collect();
        found.sort();
        found
    };
    let named = |id: &str, readers: &str| (ATTACHED.to_owned(), id.to_owned(), readers.to_owned());
    let mut index = Index::new();
    let put = |index: &mut Index, doc: &str, readers: &str, changes: &[Change]| {
        index.committed(&Commit {
            doc,
            readers,
            heads: &[],
            changes,
        });
    };

    // A link and an address name the content; its key, upper case and a text that only looks
    // like one do not change what they name, or name nothing.
    put(
        &mut index,
        "doc-a",
        "everyone",
        &[
            attached("by-link", "blob", format!("tilo-blob://{sent}")),
            attached(
                "by-address",
                "file",
                format!("tilo.content:{}", sent.to_uppercase()),
            ),
            attached("just-text", "note", sent.clone()),
        ],
    );
    assert_eq!(
        naming(&index, &sent),
        vec![
            named("by-address", "everyone"),
            named("by-link", "everyone")
        ],
    );
    assert!(
        naming(&index, &other).is_empty(),
        "nothing names other content"
    );

    // An edit that names other content drops the first.
    put(
        &mut index,
        "doc-a",
        "everyone",
        &[attached("by-link", "blob", format!("tilo-blob://{other}"))],
    );
    assert_eq!(naming(&index, &sent), vec![named("by-address", "everyone")]);
    assert_eq!(naming(&index, &other), vec![named("by-link", "everyone")]);

    // Moved to a document of other readers, it is filed under them.
    put(
        &mut index,
        "doc-b",
        "ada",
        &[attached(
            "by-address",
            "file",
            format!("tilo.content:{sent}"),
        )],
    );
    assert_eq!(naming(&index, &sent), vec![named("by-address", "ada")]);

    // Removed, nothing names it.
    put(
        &mut index,
        "doc-b",
        "ada",
        &[Change::Remove {
            kind: ATTACHED.to_owned(),
            id: "by-address".to_owned(),
        }],
    );
    assert!(
        naming(&index, &sent).is_empty(),
        "the removed resource names nothing"
    );

    // A document the store forgets names nothing it held.
    index.forget("doc-a");
    assert!(
        naming(&index, &other).is_empty(),
        "a forgotten document names nothing"
    );
}
/// The surface of an app that declares the kind `kind` and the verb `save` on it.
fn app_surface(kind: &str) -> tilo_actions::surface::Surface {
    use tilo_actions::surface::{RESOURCE_UNIT, Surface, VerbSurface};
    Surface {
        kind: kind.to_owned(),
        label: kind.to_owned(),
        version: 1,
        person: false,
        readers: None,
        verbs: vec![VerbSurface {
            id: "save".to_owned(),
            name: String::new(),
            label: "Save".to_owned(),
            description: None,
            kind: tilo_action_types::ActionKind::Undoable,
            destructive: false,
            incoming_message: false,
            params: Vec::new(),
            returns: None,
            writes: vec![RESOURCE_UNIT.to_owned()],
            field: None,
            tags: Vec::new(),
            outside: Vec::new(),
            notice: false,
            origin: None,
        }],
        fields: Vec::new(),
        types: Vec::new(),
        shows: Vec::new(),
        live: None,
        setters: false,
    }
}

/// Two stores that know the two apps' surfaces, as a holder of the workspace does.
fn two_apps() -> tilo_resource_store::Store {
    let mut store = tilo_resource_store::Store::new(WORKSPACE);
    store
        .declare(Schema::of_app("so.tilo.a", &app_surface("test.a.record")))
        .unwrap();
    store
        .declare(Schema::of_app("so.tilo.b", &app_surface("test.b.record")))
        .unwrap();
    store
}

/// Admits every change, as a holder of records with no permission rule of their own does.
fn admits_everything(_: &tilo_resource_store::Proposal<'_>) -> bool {
    true
}

/// A change of app A's kind whose stamp names app B as its invoker is refused by every holder: a
/// kind is its app's to write, whatever device carries the change.
#[test]
fn a_change_of_one_apps_kind_stamped_by_another_app_is_refused() {
    use tilo_actions::Actor;
    use tilo_resource_store::{Received, Refusal, Stamp};
    let mut writer = two_apps();
    let mut holder = two_apps();
    let stamp = Stamp {
        invoked: String::new(),
        verb: "save".to_owned(),
        invoker: Stamp::by(&Actor::App("so.tilo.b".into())),
        invocation: "i1".to_owned(),
        ..Stamp::default()
    };
    let resource = collab_types::store::Resource {
        readers: "*".to_owned(),
        parent: None,
        order: None,
        fields: BTreeMap::new(),
        read: None,
    };
    let written = writer
        .put("test.a.record", "r1", resource, &stamp)
        .expect("the writer makes it");
    assert_eq!(written.len(), 1);
    let write = &written[0];
    let refused = holder
        .receive(
            &write.doc,
            &write.readers,
            vec![Received {
                change: write.change.clone(),
                author: [7; 32],
                claimed: None,
            }],
            &admits_everything,
        )
        .expect("the holder reads it");
    assert!(
        matches!(
            refused.as_slice(),
            [(_, Refusal::Undeclared(why))]
                if why.contains("so.tilo.b") && why.contains("test.a.record")
        ),
        "app B writing app A's kind is refused, not {refused:?}"
    );
    assert_eq!(
        holder.index().ids_of("test.a.record").count(),
        0,
        "nothing of the refused change is kept"
    );
}

/// A device's own write of several changes to one document is taken whole or not at all: a later
/// change the store refuses takes back the ones before it, so the document holds nothing of the
/// write, and a change whose earlier change is not here is refused rather than left waiting.
#[test]
fn an_own_write_with_a_refused_change_keeps_none_of_its_changes() {
    use tilo_actions::Actor;
    use tilo_resource_store::{Received, Refusal, Stamp};
    let stamp = |app: &str, invocation: &str| Stamp {
        invoked: String::new(),
        verb: "save".to_owned(),
        invoker: Stamp::by(&Actor::App(app.into())),
        invocation: invocation.to_owned(),
        ..Stamp::default()
    };
    let resource = || collab_types::store::Resource {
        readers: "*".to_owned(),
        parent: None,
        order: None,
        fields: BTreeMap::new(),
        read: None,
    };
    let mut writer = two_apps();
    let mut made = writer
        .put("test.a.record", "r1", resource(), &stamp("so.tilo.a", "i1"))
        .expect("the writer makes it");
    // App B writing app A's kind, which every holder refuses.
    made.extend(
        writer
            .put("test.a.record", "r2", resource(), &stamp("so.tilo.b", "i2"))
            .expect("the writer makes it"),
    );
    let [first, refused] = made.as_slice() else {
        panic!("two writes, not {made:?}");
    };
    assert_eq!(
        first.doc, refused.doc,
        "both records are placed in one document"
    );
    let received = |write: &tilo_resource_store::Written| Received {
        change: write.change.clone(),
        author: [7; 32],
        claimed: None,
    };

    let mut holder = two_apps();
    let taken = holder
        .receive_whole(
            &first.doc,
            &first.readers,
            vec![received(first), received(refused)],
            &admits_everything,
        )
        .expect("the holder reads it");
    assert!(
        matches!(taken, Some((hash, Refusal::Undeclared(_))) if hash == refused.change.hash()),
        "the second change is refused, not {taken:?}"
    );
    assert_eq!(holder.index().ids_of("test.a.record").count(), 0);
    assert!(
        holder.document(&first.doc).is_none(),
        "the document the write founded is let go with it"
    );

    // The second change alone builds on one the holder does not hold.
    let taken = holder
        .receive_whole(
            &first.doc,
            &first.readers,
            vec![received(refused)],
            &admits_everything,
        )
        .expect("the holder reads it");
    assert!(
        matches!(taken, Some((_, Refusal::Unplaced))),
        "a change whose earlier change is not here is refused, not {taken:?}"
    );
    assert!(holder.document(&first.doc).is_none());

    // The first change alone is the store's to keep, and a later refused one takes back only
    // what its own write applied.
    let taken = holder
        .receive_whole(
            &first.doc,
            &first.readers,
            vec![received(first)],
            &admits_everything,
        )
        .expect("the holder reads it");
    assert_eq!(taken, None);
    let heads = holder.document(&first.doc).expect("kept").get_heads();
    let taken = holder
        .receive_whole(
            &first.doc,
            &first.readers,
            vec![received(refused)],
            &admits_everything,
        )
        .expect("the holder reads it");
    assert!(
        matches!(taken, Some((_, Refusal::Undeclared(_)))),
        "{taken:?}"
    );
    assert_eq!(
        holder.document(&first.doc).expect("still kept").get_heads(),
        heads
    );
    assert_eq!(
        holder.index().ids_of("test.a.record").collect::<Vec<_>>(),
        ["r1"]
    );
}

/// A store that declares the kind `kind` and no app's surface names it: the holder cannot tell
/// whose kind it is.
fn kind_without_owner(kind: &str) -> tilo_resource_store::Store {
    let mut store = tilo_resource_store::Store::new(WORKSPACE);
    store
        .declare(Schema {
            types: vec![tilo_resource_store::Type {
                name: kind.to_owned(),
                fields: vec![tilo_resource_store::Field {
                    name: "title".to_owned(),
                    kind: FieldKind::Scalar,
                    value: tilo_resource_store::Expected::Any,
                    optional: true,
                    merges: false,
                }],
                nested: Vec::new(),
                live: None,
                founding: Vec::new(),
                origin: None,
                version: 1,
            }],
            ..Schema::default()
        })
        .unwrap();
    store
}

/// An app-stamped change for a kind no app's surface declares is refused: a holder takes no
/// app's word for a kind it cannot place, and every holder reaches the same refusal.
#[test]
fn an_app_stamped_change_for_a_kind_with_no_declared_owner_is_refused() {
    use tilo_actions::Actor;
    use tilo_resource_store::{Received, Refusal, Stamp};
    const KIND: &str = "test.unowned.record";
    let mut writer = kind_without_owner(KIND);
    let mut holder = kind_without_owner(KIND);
    let stamp = Stamp {
        invoked: String::new(),
        verb: "save".to_owned(),
        invoker: Stamp::by(&Actor::App("so.tilo.a".into())),
        invocation: "i1".to_owned(),
        ..Stamp::default()
    };
    let written = writer
        .put(
            KIND,
            "r1",
            collab_types::store::Resource {
                readers: "*".to_owned(),
                parent: None,
                order: None,
                fields: BTreeMap::new(),
                read: None,
            },
            &stamp,
        )
        .expect("the writer makes it");
    let refused = holder
        .receive(
            &written[0].doc,
            &written[0].readers,
            vec![Received {
                change: written[0].change.clone(),
                author: [7; 32],
                claimed: None,
            }],
            &admits_everything,
        )
        .expect("the holder reads it");
    assert!(
        matches!(
            refused.as_slice(),
            [(_, Refusal::Undeclared(why))]
                if why.contains("so.tilo.a") && why.contains(KIND)
        ),
        "an app-stamped change of a kind with no declared owner is refused, not {refused:?}"
    );
}

/// A person's own record id — one `member_record` derives, naming neither a kind nor its readers
/// — is no one's to write: every holder refuses a change that writes one, whoever carries it.
#[test]
fn a_change_writing_a_persons_own_record_is_refused() {
    use tilo_actions::{Actor, MemberId, PersonId};
    use tilo_resource_store::{Received, Refusal, Stamp};
    const KIND: &str = "test.a.declared.record";
    let mut writer = kind_without_owner(KIND);
    let mut holder = kind_without_owner(KIND);
    let person = "09".repeat(32);
    let record = collab_types::document::DocumentId::of_member(&person, KIND)
        .expect("a member record")
        .as_str()
        .to_owned();
    assert!(collab_types::is_person_record(&record));
    let stamp = Stamp {
        invoked: String::new(),
        verb: "save".to_owned(),
        invoker: Stamp::by(&Actor::Member(MemberId::person(
            PersonId::parse(&person).expect("a root key names a person"),
        ))),
        invocation: "i1".to_owned(),
        ..Stamp::default()
    };
    let written = writer
        .put(
            KIND,
            &record,
            collab_types::store::Resource {
                readers: "*".to_owned(),
                parent: None,
                order: None,
                fields: BTreeMap::new(),
                read: None,
            },
            &stamp,
        )
        .expect("the writer makes it");
    let refused = holder
        .receive(
            &written[0].doc,
            &written[0].readers,
            vec![Received {
                change: written[0].change.clone(),
                author: [7; 32],
                claimed: None,
            }],
            &admits_everything,
        )
        .expect("the holder reads it");
    assert!(
        matches!(
            refused.as_slice(),
            [(_, Refusal::Undeclared(why))]
                if why.contains(&record) && why.contains("no app's surface declares")
        ),
        "a change writing a person's own record is refused, not {refused:?}"
    );
    assert_eq!(
        holder.index().ids_of(KIND).count(),
        0,
        "nothing of the refused change is kept"
    );
}

/// A window writes a resource again with what the index told it of the resource's times
/// (`$changed.<field>`, `$created`, `$updated`). Those times are the index's, not the
/// resource's: reflecting them again would give every write a time of a time, and a resource
/// written a few times would hold a field per write.
#[test]
fn a_time_the_index_reflects_is_not_reflected_again() {
    use collab_types::store::Resource;
    use tilo_resource_store::Store;

    let mut store = Store::new(WORKSPACE);
    let stamp = |at: &str| tilo_resource_store::Stamp {
        verb: "edit".to_owned(),
        invoker: "ada".to_owned(),
        invocation: "i1".to_owned(),
        membership: vec!["m1".to_owned()],
        at: at.to_owned(),
        ..tilo_resource_store::Stamp::default()
    };
    let mut write = |fields: &[(&str, &str)], at: &str| {
        let fields = fields
            .iter()
            .map(|(field, value)| ((*field).to_owned(), Cell::One((*value).into())))
            .collect();
        store
            .put(
                ISSUE,
                "a",
                Resource {
                    readers: "*".to_owned(),
                    parent: None,
                    order: None,
                    fields,
                    read: None,
                },
                &stamp(at),
            )
            .expect("the store takes the write");
    };
    write(&[("title", "One")], "2026-10-28T09:00:00Z");
    // The resource is written again, carrying the time the index gave its title.
    write(
        &[
            ("title", "Two"),
            ("$changed.title", "2026-10-28T09:00:00Z"),
            ("$created", "2026-10-28T09:00:00Z"),
        ],
        "2026-10-28T10:00:00Z",
    );
    let row = store.index().get(ISSUE, "a").expect("the index holds it");
    assert_eq!(
        row.scalar("$changed.title"),
        Value::from("2026-10-28T10:00:00Z"),
        "the title's last change is the write that changed it"
    );
    assert_eq!(
        row.scalar("$created"),
        Value::from("2026-10-28T09:00:00Z"),
        "when it was made stands"
    );
    let times: Vec<&String> = row
        .fields
        .keys()
        .filter(|field| field.starts_with("$changed.$changed."))
        .collect();
    assert!(
        times.is_empty(),
        "a time of a time is no field of the resource: {times:?}"
    );
}

/// What the apps a workspace runs read as, read again after each install, is what a store that
/// took the same installs reads at the end in one read: each read reads again only the records
/// whose versions moved, and keeps the versions of the rest as it read them.
#[test]
fn the_apps_read_after_each_install_are_what_one_read_at_the_end_finds() {
    use tilo_resource_store::apps;
    let install = |store: &mut tilo_resource_store::Store, app: &str, version: &str, at: usize| {
        let fields = BTreeMap::from([
            (apps::ID.to_owned(), Cell::One(app.into())),
            (apps::VERSION.to_owned(), Cell::One(version.into())),
            (apps::INSTALLED_BY.to_owned(), Cell::One("someone".into())),
        ]);
        let resource = collab_types::store::Resource {
            readers: "*".to_owned(),
            parent: None,
            order: None,
            fields,
            read: None,
        };
        let stamp = tilo_resource_store::Stamp {
            verb: apps::INSTALL.to_owned(),
            invocation: format!("install-{at}"),
            ..tilo_resource_store::Stamp::default()
        };
        store
            .put(apps::KIND, &apps::id_of(app), resource, &stamp)
            .expect("the install is written");
    };
    let installs = [
        ("so.tilo.notes", "1.0.0"),
        ("so.tilo.chat", "1.0.0"),
        ("so.tilo.notes", "1.1.0"),
        ("so.tilo.mail", "2.0.0"),
        ("so.tilo.chat", "1.2.0"),
        ("so.tilo.notes", "1.2.0"),
    ];
    let mut read_each_time = tilo_resource_store::Store::new(WORKSPACE);
    read_each_time.declare(apps::schema()).unwrap();
    let mut read_once = tilo_resource_store::Store::new(WORKSPACE);
    read_once.declare(apps::schema()).unwrap();
    for (at, (app, version)) in installs.iter().enumerate() {
        install(&mut read_each_time, app, version, at);
        install(&mut read_once, app, version, at);
        let read = apps::read(&mut read_each_time).unwrap();
        assert_eq!(
            apps::read(&mut read_each_time).unwrap(),
            read,
            "a read with nothing written since reads the same"
        );
    }
    let each = apps::read(&mut read_each_time).unwrap();
    assert_eq!(each, apps::read(&mut read_once).unwrap());
    let notes = &each[&apps::id_of("so.tilo.notes")];
    let versions: Vec<String> = notes
        .1
        .iter()
        .map(|fields| apps::text(fields, apps::VERSION))
        .collect();
    assert_eq!(
        versions,
        ["1.0.0", "1.1.0", "1.2.0"],
        "every release notes ran"
    );
}

/// Each change of an app's record is judged by the device that signed it, against the record
/// before and after it, whether the change came in from another holder or is drafted here: only
/// the device that built a development build writes its record, nobody takes its mark away, a
/// package file another key signed does not go under an installed app's id, and an undo that
/// would bring another device's build back is refused as its install is. An ordinary update by
/// the app's own key, and the builder's own undo, are taken.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one app record's changes by its builder and by another device are one story"
)]
fn an_apps_record_is_judged_by_the_device_that_signed_each_change() {
    use collab_types::store::Resource;
    use collab_types::store::wire::Command;
    use tilo_resource_store::{Proposal, Received, Stamp, Store, apps, wire};
    const NOTES: &str = "so.tilo.notes";
    const NONE: [String; 0] = [];
    let hex = |key: &[u8]| {
        key.iter().fold(String::new(), |mut out, byte| {
            use std::fmt::Write as _;
            let _ = write!(out, "{byte:02x}");
            out
        })
    };
    let (builder, other) = ([7_u8; 32], [8_u8; 32]);
    let dev_id = format!("{NOTES}.dev.{}", hex(&builder[..8]));
    let record = |app: &str, publisher: &str, file: &str, dev: bool| {
        let text = |value: &str| Cell::One(Value::Text(value.to_owned()));
        Resource {
            readers: "*".to_owned(),
            parent: None,
            order: None,
            fields: BTreeMap::from([
                (apps::ID.to_owned(), text(app)),
                (apps::VERSION.to_owned(), text("1.0.0")),
                (apps::INSTALLED_BY.to_owned(), text("ada")),
                (apps::PUBLISHER.to_owned(), text(publisher)),
                (apps::FILE.to_owned(), text(file)),
                (apps::DEV.to_owned(), Cell::One(Value::Bool(dev))),
            ]),
            read: None,
        }
    };
    let stamp = |verb: &str, invocation: &str| Stamp {
        verb: verb.to_owned(),
        invocation: invocation.to_owned(),
        ..Stamp::default()
    };
    let put = |resource: Resource, invocation: &str| Command::Put {
        kind: apps::KIND.to_owned(),
        id: apps::id_of(&apps::text(&resource.fields, apps::ID)),
        resource,
        stamp: stamp(apps::INSTALL, invocation),
    };
    // A change drafted against what `holder` holds, received from the device `author`: why it
    // refused it, if it did.
    let offer = |holder: &mut Store, command: Command, author: [u8; 32]| -> Vec<String> {
        let written = wire::draft(holder, command).expect("the change drafts");
        written
            .into_iter()
            .flat_map(|write| {
                let received = Received {
                    change: write.change,
                    author,
                    claimed: None,
                };
                holder
                    .receive(
                        &write.doc,
                        &write.readers,
                        vec![received],
                        &|_: &Proposal<'_>| true,
                    )
                    .expect("the store takes the change in or refuses it")
            })
            .map(|(_, refusal)| refusal.to_string())
            .collect()
    };
    let held = |holder: &Store, app: &str| {
        holder
            .get(apps::KIND, &apps::id_of(app), &|_| true)
            .map(|held| held.fields.clone())
    };
    let mut holder = Store::new(WORKSPACE);
    holder.declare(apps::schema()).unwrap();
    let (key_a, key_c) = ("aa".repeat(32), "cc".repeat(32));
    let build = record(&dev_id, &hex(&builder), "f0", true);
    assert_eq!(offer(&mut holder, put(build.clone(), "i1"), builder), NONE);
    assert_eq!(
        offer(
            &mut holder,
            put(record(NOTES, &key_a, "f1", false), "i2"),
            other
        ),
        NONE
    );
    let refused_build = format!(
        "only the device {} that built the development build {dev_id} writes its record",
        hex(&builder)
    );
    // Another device writes the build's record: refused, pinned or not.
    let mut pinned = build;
    pinned
        .fields
        .insert(apps::PINNED.to_owned(), Cell::One(Value::Bool(true)));
    assert_eq!(
        offer(&mut holder, put(pinned.clone(), "i3"), other),
        std::slice::from_ref(&refused_build)
    );
    // Nobody clears its mark, its own device neither.
    let cleared = record(&dev_id, &hex(&builder), "f0", false);
    for (author, invocation) in [(other, "i4"), (builder, "i4b")] {
        assert_eq!(
            offer(&mut holder, put(cleared.clone(), invocation), author),
            std::slice::from_ref(&refused_build)
        );
    }
    // A build marked as one under an installed app's id, by a device that built nothing there.
    assert_eq!(
        offer(
            &mut holder,
            put(record(NOTES, &key_c, "f2", true), "i5"),
            other
        ),
        [format!(
            "only the device {key_c} that built the development build {NOTES} writes its record"
        )]
    );
    // Another key's file under Notes' id, with no mark at all.
    assert_eq!(
        offer(
            &mut holder,
            put(record(NOTES, &key_c, "f2", false), "i6"),
            other
        ),
        [format!(
            "a package file {key_c} signed, under an app {key_a} signed"
        )]
    );
    let notes = held(&holder, NOTES).expect("Notes is installed");
    assert_eq!(apps::text(&notes, apps::PUBLISHER), key_a);
    assert_eq!(apps::text(&notes, apps::FILE), "f1");
    let kept = held(&holder, &dev_id).expect("the build is installed");
    assert!(apps::flag(&kept, apps::DEV) && !apps::flag(&kept, apps::PINNED));
    // An update of Notes by its own key, and its builder pinning the build, are taken.
    assert_eq!(
        offer(
            &mut holder,
            put(record(NOTES, &key_a, "f3", false), "i7"),
            other
        ),
        NONE
    );
    assert_eq!(offer(&mut holder, put(pinned, "i8"), builder), NONE);

    // Another device uninstalls the build; its undo would bring another device's build back.
    let uninstall = Command::Remove {
        kind: apps::KIND.to_owned(),
        id: apps::id_of(&dev_id),
        stamp: stamp(apps::UNINSTALL, "u1"),
    };
    assert_eq!(offer(&mut holder, uninstall, other), NONE);
    assert_eq!(held(&holder, &dev_id), None);
    let undo = |invocation: &str| Command::Undo {
        invocation: "u1".to_owned(),
        stamp: Stamp {
            undoes: Some("u1".to_owned()),
            ..stamp(apps::INSTALL, invocation)
        },
    };
    assert_eq!(offer(&mut holder, undo("u2"), other), [refused_build]);
    assert_eq!(held(&holder, &dev_id), None);
    assert_eq!(offer(&mut holder, undo("u3"), builder), NONE);
    assert!(held(&holder, &dev_id).is_some_and(|fields| apps::flag(&fields, apps::DEV)));
}

/// The heads a review holds, as a restore takes them.
fn heads(review: &tilo_resource_store::Review) -> Vec<String> {
    review.live.keys().cloned().collect()
}
