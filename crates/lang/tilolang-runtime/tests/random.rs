//! Draws: `random.int`, `random.float`, `random.choice`, `random.shuffle` and `random.id` are
//! made where the action runs, and the numbers they drew are kept in its journal, so a
//! journal, so a run resumed or replayed reads the numbers it drew the first time.

#[cfg(test)]
mod cases {
    use crate::support::*;
    use tilolang_runtime::run::{JournalEntry, RunOutcome};
    use tilolang_runtime::{InvokeOutcome, ResourceRef, Runtime, Store, Value};

    const DICE: &str = r#"app so.tilo.dice "Dice"

type Roll {
    value: Int
    mark: Text
}

action roll(r: Roll) uses random {
    r.value = random.int(1, 6)
    r.mark = random.id()
}

action pick() -> Option<Int> uses random {
    return random.choice([3, 5, 7])
}

action none_pick() -> Option<Int> uses random {
    return random.choice([1, 2].filter(x -> x > 9))
}

action mixed() -> List<Int> uses random {
    return random.shuffle([1, 2, 3, 4, 5])
}

action half() -> Float uses random {
    return random.float()
}
"#;

    const BOARD: &str = r#"app so.tilo.board "Board"

type Board {
    marks: Int merge counter
    drawn: Int
}

action mark(b: Board, n: Int) {
    b.marks += 1
    b.drawn = n
}
"#;

    /// The runner's action draws before it calls another package's action, which asks: what it
    /// drew has to survive the run waiting for a person.
    const RUNNER: &str = r#"app so.tilo.runner "Runner"

use so.tilo.board as board

action start(b: board.Board) -> Int uses random {
    let first = random.int(1, 1000)
    board.mark(b, n: first)
    return first
}
"#;

    fn runtime() -> (Runtime, ResourceStore) {
        let store = ResourceStore::in_memory();
        let rt = Runtime::new(store.clone(), TestAuthority::new()).unwrap();
        (rt, store)
    }

    /// A draw of `0..2^32` is one eight-digit part of an id.
    const ID_BITS: i64 = 1 << 32;

    fn marks(rt: &Runtime, board: &ResourceRef) -> i64 {
        match rt.read(board, "marks").unwrap() {
            Value::Int(n) => n,
            other => panic!("marks is {other:?}"),
        }
    }
}
