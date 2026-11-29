app so.tilo.example.background-task "Background Task" (icon: .timer, category: .development)

// Background task: slow work as a job, startable and cancellable by anyone.
//
// Counting the primes below a limit takes a while. `start_count` starts it as a job whose work is one of
// the app's own actions, `count_batch`: the framework calls it batch after batch in the
// background, with no window of the app needed, and each batch says how far the count has got.
// Three ideas carry the example:
//
// - The input (the limit) is resource state: durable, synced and undoable. `set_limit` settles
//   it, so every write of it, a control's, an agent's or a script's, is kept to 2 to 50,000,000.
// - The count is a job, the record every job is: the window reads it with `engine.job`, which
//   draws the spinner and then the result as it moves, and `engine.cancel` stops it after the
//   batch it runs. Starting again stops the count before, so a slow answer never stands in for
//   a newer one.
// - Run and Cancel are actions like any other, so the palette, agents and scripts start and stop
//   the count exactly as the buttons do. `count` starts it and waits on its job with
//   `engine.wait`, so an agent or a script that asks is answered with the count once it ends.
/// The largest limit accepted.
fn max_limit() -> Int {
    50000000
}

/// How many numbers one batch of the count tests: what a cancel waits for at most.
fn batch_size() -> Int {
    4096
}

/// Whether `n` is prime, by trial division.
fn is_prime(n: Int) -> Bool {
    if n < 2 {
        return false
    }
    if n % 2 == 0 {
        return n == 2
    }
    for k in 1..n {
        let d = 2 * k + 1
        if d * d > n {
            return true
        }
        if n % d == 0 {
            return false
        }
    }
    true
}

/// How many primes stand in `from..to`.
fn primes_in(from: Int, to: Int) -> Int {
    let found = 0
    for n in from..to {
        if is_prime(n) {
            found = found + 1
        }
    }
    found
}

/// What to compute, and the count of it last started. Stored, synced and undoable.
type Search {
    /// Count the primes below this number.
    limit: Int = 1000000
    /// The count started last, by its job: running, or how it ended. Empty before the first. A
    /// path is replaced whole, never merged as text, and names nothing a person reads.
    job: Text merge register = ""
    /// Why the last count could not start; empty when it did.
    trouble: Text merge register = ""
}

/// How far a count has got: what each batch answers, and what the count's job holds.
type Progress {
    /// How many numbers were tested.
    done: Int
    /// How many numbers there are to test.
    total: Int
    /// Whether every number was tested.
    finished: Bool
    /// How many of them are prime.
    found: Int
    /// The number the count stops below.
    limit: Int
}

root Search

default view window for Search

/// Sets the number the count stops below: 2 to 50,000,000.
action set_limit(s: Search, limit: Int) (label: "Limit", settles: s.limit) {
    require limit >= 2 and limit <= max_limit() "The limit is 2 to 50,000,000"
    s.limit = limit
}

/// Starts counting the primes below the limit in the background, stopping the count before if it
/// still runs, and answers the count's job at once: the window follows it from there. Nothing when
/// the device runs no count, and the window says why.
primary action start_count(s: Search) -> Text (icon: .play, label: "Count primes") {
    if s.job != "" { engine.cancel(s.job) }
    // The job counts below the limit as it reads now: a later change of it starts no other count.
    let limit = s.limit
    match engine.start(j -> count_batch(s, limit, j), "") {
        .ok(job) => {
            s.job = job
            s.trouble = ""
            job
        }
        .err(why) => {
            s.trouble = why
            ""
        }
    }
}

/// Counts the primes below the limit and answers how many there are once the count ends: what an
/// agent or a script asks for the answer itself. The count runs as `start_count` starts it, so the window
/// shows it under way meanwhile.
action count(s: Search) -> Int (icon: .play, label: "Count primes and answer") {
    // A run's writes are one change, told when it ends; the start is a change of its own, so
    // the window sees the count under way while this run waits on it.
    counted(s, engine.wait(started(s, start_count(s))))
}

/// The count's job `job`, once it started: a count that could not start answers why.
action started(s: Search, job: Text) -> Text {
    require job != "" "The count could not start: {s.trouble}"
    job
}

/// Stops the count that is running.
action cancel(s: Search) (icon: .x, label: "Cancel the count") {
    require running(s) "No count is running"
    engine.cancel(s.job)
}

/// One batch of a count: the next numbers below `limit`, from where the job stands.
action count_batch(s: Search, limit: Int, j: host.Job) -> Text {
    let total = limit - 2
    let from = 2 + j.done
    let to = (from + batch_size()).min(limit)
    let found = found_of(j) + primes_in(from, to)
    json.encode(
        Progress(done: to - 2, total: total, finished: to >= limit, found: found, limit: limit),
    )
}

/// The count's job ended: how many primes it found, or why it found none.
action counted(s: Search, j: host.Job) -> Int {
    require j.state == .done "The count was cancelled"
    found_of(j)
}

/// How many primes a count's job found so far.
fn found_of(j: host.Job) -> Int {
    match json.parse(j.detail) {
        .ok(detail) => std.json_number(detail, "found"),
        .err(why) => 0,
    }
}

/// The number a count's job counts below.
fn limit_of(j: host.Job) -> Int {
    match json.parse(j.detail) {
        .ok(detail) => std.json_number(detail, "limit"),
        .err(why) => 0,
    }
}

/// The count started last, when it ran to its end.
fn counted_job(s: Search) -> Option<host.Job> {
    if let j = engine.job(s.job) {
        if j.state == .done {
            return .some(j)
        }
    }
    .none
}

/// Whether the count started last is still under way.
fn running(s: Search) -> Bool {
    if let j = engine.job(s.job) {
        j.state == .queued or j.state == .running
    } else { false }
}

/// The counter's window: the limit, Count, and the count as its job stands.
view window(s: Search) {
    std.page(s) {
        section("Prime counter") {
            ui.Text("Count the primes below", role: .label)
            ui.NumberInput(
                bind: s.limit,
                label: "Count the primes below",
                min: 2.0,
                max: 50000000.0,
                step: 100000.0,
            )
            ui.Button("Count", icon: .play, role: .primary) {
                on press: start_count(s)
            } as count
            count_state(s)
        }
    }
}

/// Where the count stands: nothing started, under way with a spinner and Cancel, or its result.
view count_state(s: Search) {
    if running(s) {
        row(gap: .related) {
            ui.Spinner("Counting…", beside: .body)
            ui.Text("Counting…") as counting
            ui.Button("Cancel", icon: .x) {
                on press: cancel(s)
            } as stop
        }
    } else if let j = counted_job(s) {
        let found = found_of(j)
        ui.Text(
            if found == 1 {
                "Found one prime below {limit_of(j)}."
            } else {
                "Found {found} primes below {limit_of(j)}."
            },
            live: .polite,
        ) as result
    } else if s.trouble != "" {
        ui.Text("The count could not start: {s.trouble}", live: .polite) as trouble
    } else {
        ui.Text("Press Count to start.") as status
    }
}

/// A counter set to count the primes below a hundred.
scenario "a small count" {
    let s = root Search
    set_limit(s, 100)
}
