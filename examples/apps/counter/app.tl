app so.tilo.example.counter "Counter" (icon: .hash, category: .utility)

// Counter: resources and actions.
//
// The smallest program that shows the whole contract. The app's state is a resource, and the
// only way to change it is an action with typed parameters. The buttons, the palette, agents,
// scripts and tests all call the same actions through the same action API, so each one is
// validated, attributed, undoable and permission-checked for every caller alike. A refused
// action changes nothing.

/// A number that changes only through its actions.
type Counter {
    /// The count, a million at most either way. `merge counter` makes concurrent additions
    /// add up: two people pressing +1 at once count two.
    count: Int merge counter
}

root Counter

default view counter for Counter

/// The largest count, either way. Keeping it far below the largest whole number gives every
/// action simple validation.
fn limit() -> Int {
    1000000
}

/// Adds an amount to the count. Its `require` lines are its rules: an invocation that fails one
/// is refused with the reason, wherever it comes from, before it writes anything.
primary action add(c: Counter, amount: Int (label: "Amount to add; negative subtracts")) (
    icon: .plus,
    label: "Add to the count",
    did: "added {amount}",
) {
    require amount >= 0 - 2 * limit() and amount <= 2 * limit() "the count would pass its limit"
    require c.count + amount >= 0 - limit() and c.count + amount <= limit() "the count would pass its limit"
    c.count += amount
}

/// Resets the count to zero. It is `destructive`, since it loses the count; undo brings the
/// count back, so it runs at once from the API and an agent, and the window's press of it
/// offers Undo.
destructive action reset(c: Counter) (icon: .refresh, label: "Reset the count", did: "reset the count") {
    c.count -= c.count
}

/// The counter's window: the count, and the buttons that change it. Each button is bound to an
/// action with its own arguments, never to a click handler: one action, three fixed
/// invocations.
view counter(c: Counter) {
    std.page(c) {
        ui.Text("{c.count}", role: .display, numeric: true) as count
        row(gap: .related) {
            button(label: "−1", on: add(c, -1)) as subtract_one
            button(label: "+1", on: add(c, 1)) as add_one
            button(label: "+10", on: add(c, 10)) as add_ten
        }
        button(label: "Reset", on: reset(c)) as reset_count
    }
}

/// A screenshot that needs a busier state stages it with the same action a person or an agent
/// would use: apps start empty.
scenario "counted" {
    let c = root Counter
    invoke(add(c, 42))
}
