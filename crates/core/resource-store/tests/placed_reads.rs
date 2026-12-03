//! What the reads that place a record in a whole kind cost: a count, where one record stands and
//! the page a place falls on, over 10k and 100k records. Each is read first right after a write
//! to the kind it reads, a new record or a changed one, and then again with nothing written
//! between: once with every record readable, once spread over four reader sets with one of them
//! not the reader's. The median first read of twenty writes stays under 16 ms, a frame. A debug
//! build measures the compiler's leftovers, so the test is ignored in the suites and its family
//! builds it optimised.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "places among a few hundred thousand records, far from any bound"
)]

use std::time::{Duration, Instant};

use collab_types::store::wire::{Command, Reply};
use tilo_resource_store::wire::read_index;

use super::*;

/// Reader sets the records are spread over, and the one the reader is not in.
const SETS: usize = 4;
const NOT_THEIRS: &str = "set-3";

fn note(n: usize) -> String {
    format!("note-{n:06}")
}

/// Record `n`, titled for the write that left it.
fn put(n: usize, title: &str) -> Change {
    Change::Put {
        kind: ISSUE.to_owned(),
        id: note(n),
        parent: None,
        order: None,
        fields: BTreeMap::from([("title".to_owned(), Cell::One(title.into()))]),
    }
}

fn write(index: &mut Index, changes: &[Change], set: usize) {
    index.committed(&Commit {
        doc: &format!("doc-{set}"),
        readers: &format!("set-{set}"),
        heads: &[],
        changes,
    });
}

/// `held` records, record `n` read by set `n % sets`.
fn holding(held: usize, sets: usize) -> Index {
    let mut index = Index::new();
    for set in 0..sets {
        let seed: Vec<Change> = (set..held)
            .step_by(sets)
            .map(|n| put(n, "seeded"))
            .collect();
        write(&mut index, &seed, set);
    }
    index
}

fn timed(read: impl FnOnce() -> Option<Reply>) -> (Duration, Reply) {
    let start = Instant::now();
    let reply = read().expect("the index answers the read");
    (start.elapsed(), reply)
}

/// Every placed read of `held` records over `sets` reader sets, each read first after twenty
/// writes and again; prints and returns the median first read and the quickest repeated one.
#[expect(clippy::print_stdout, reason = "a measurement prints what it counted")]
fn placed(held: usize, sets: usize) -> Vec<(&'static str, Duration, Duration)> {
    let may_read = |readers: &str| readers != NOT_THEIRS;
    let theirs = |n: usize| sets == 1 || format!("set-{}", n % sets) != NOT_THEIRS;
    // Where record `n`, one the reader reads, stands among those the reader reads, and back.
    let shown = |n: usize| if sets == 1 { n } else { n - n / SETS };
    let nth = |at: usize| {
        if sets == 1 {
            at
        } else {
            at / 3 * SETS + at % 3
        }
    };
    let mut index = holding(held, sets);
    let mut counted = (0..held).filter(|n| theirs(*n)).count();
    let mut added = held;
    let standing = held / 10 * 7;
    assert!(theirs(standing), "the record placed is the reader's");
    let reads = [
        (
            "count",
            Command::Count {
                kind: ISSUE.to_owned(),
                filters: Vec::new(),
            },
        ),
        (
            "position",
            Command::Positions {
                query: Query::of(ISSUE, 50),
                ids: vec![note(standing)],
            },
        ),
        (
            "page at a quarter",
            Command::PageAt {
                query: Query::of(ISSUE, 50),
                at: held / 4,
            },
        ),
    ];
    let mut measured = Vec::new();
    for (name, command) in &reads {
        let check = |reply: Reply, counted: usize| match reply {
            Reply::Count(count) => assert_eq!(count, counted, "the count of {held}"),
            Reply::Positions(at) => assert_eq!(at, [Some(shown(standing))], "at {held}"),
            Reply::Page(page) => {
                let ids: Vec<&str> = page.resources.iter().map(|(id, _)| id.as_str()).collect();
                let expected: Vec<String> = (0..50).map(|at| note(nth(held / 4 + at))).collect();
                assert_eq!(ids, expected, "the page at {held}");
            }
            other => panic!("{name} answered {other:?}"),
        };
        let mut firsts: Vec<Duration> = (0..20)
            .map(|round| {
                // A new record past every other, or a changed one: neither moves the places read.
                if round % 2 == 0 {
                    write(&mut index, &[put(added, "added")], 0);
                    added += 1;
                    counted += 1;
                } else {
                    write(
                        &mut index,
                        &[put(round, &format!("changed {round}"))],
                        round % sets,
                    );
                }
                let (took, reply) = timed(|| read_index(&index, command, &may_read));
                check(reply, counted);
                took
            })
            .collect();
        firsts.sort_unstable();
        let first = firsts[firsts.len() / 2];
        let again = (0..100)
            .map(|_| timed(|| read_index(&index, command, &may_read)).0)
            .min()
            .unwrap();
        println!(
            "held={held} sets={sets} read=\"{name}\" first_median_us={:.3} again_us={:.3}",
            first.as_secs_f64() * 1e6,
            again.as_secs_f64() * 1e6,
        );
        measured.push((*name, first, again));
    }
    measured
}

#[test]
#[ignore = "a timing, run optimised by its own family"]
fn a_first_placed_read_takes_under_a_frame_at_a_hundred_thousand_records() {
    // Untimed, so that no first read below pays for the process's own start.
    placed(1_000, 1);
    for (held, sets) in [(10_000, 1), (100_000, 1), (100_000, SETS)] {
        for (name, first, _) in placed(held, sets) {
            assert!(
                first < Duration::from_millis(16),
                "a first {name} at {held} records over {sets} reader sets takes {first:?}"
            );
        }
    }
}
