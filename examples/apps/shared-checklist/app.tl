app so.tilo.example.shared-checklist "Shared Checklist" (icon: .check, category: .office)

// Shared checklist: what collaboration and undo mean for an app's state.
//
// The app has no networking, no locking and no undo stack of its own. Its state is resources the
// system keeps, syncs and versions, so every choice that matters for collaboration is made in
// the types of its fields:
//
// - A `Text` field is collaborative text. Two people typing in the same title merge character
//   by character.
// - A `Bool` or a number is a register. Concurrent writes settle on one of them, the same one on
//   every device.
// - A `Collection` gives each item an id of its own, so concurrent adds keep both items, and an
//   edit follows its item wherever it moves.
// - Each edit of a field and each action is one undo step and one version, attributed to whoever
//   made it. Undo takes back the person's own steps, never another member's.
//
// The next item's title is typed into the window's own state: it is nobody's change until it is
// added, and then it is one call of `add`.
//
// The tests are the lesson (`crates/lang/tilolang-tilo/tests/example_shared_checklist.rs`): they
// make a second device, change both at once and show what the merge keeps.

/// One item of the checklist. While its title is empty it reads "Untitled".
type Item (untitled: "Untitled") {
    /// Collaborative text.
    title: Text
    /// A register: concurrent writes settle on one value.
    done: Bool = false
}

/// A checklist several people keep together.
type Checklist (untitled: "Untitled checklist") {
    /// Collaborative text, like every `Text`.
    name: Text
    /// The items, each with an id of its own.
    items: Collection<Item>
}

root Checklist

default view checklist for Checklist

/// Adds an item to the checklist.
primary action add(c: Checklist, title: Text (label: "Title of the new item")) -> Item (
    icon: .plus,
    label: "Add an item",
    did: "added {title}",
) {
    require title.trim() != "" "an item needs a title"
    c.items.insert(Item(title: title.trim()))
}

/// Checks an item off, or unchecks it. It settles `done`, so the row's checkbox and an agent's
/// edit of the field are this one action, said in history by what it did.
action check(i: Item, done: Bool) (
    label: "Check off",
    settles: i.done,
    did: if done { "checked" } else { "unchecked" },
) {
    i.done = done
}

/// Removes every checked item, as one undo step.
destructive action clear_done(c: Checklist) (
    icon: .trash,
    label: "Remove checked items",
    did: "removed the checked items",
) {
    require c.items.filter(i -> i.done).len() > 0 "nothing is checked"
    for i in c.items.filter(i -> i.done) {
        c.items.remove(i)
    }
}

/// The checklist's window: its name, the field for the next item, how far it has got, and its
/// items.
view checklist(c: Checklist) {
    // The next item's title is this window's own until it is added.
    state draft: Text = ""
    let total = c.items.len()
    let done = c.items.filter(i -> i.done).len()
    std.page(c) {
        ui.ControlRow(label: "Checklist") {
            ui.TextInput(bind: c.name, placeholder: "Name this checklist", fill: 1.0) as name_input
        }
        row(gap: .related) {
            ui.ControlRow(label: "New item") {
                ui.TextInput(bind: draft, placeholder: "What needs doing?", fill: 1.0) as draft_input
            }
            button(label: "Add", on: add(c, draft).then(set(draft, ""))) as add_button
        }
        if total == 0 {
            ui.Text("Nothing on the list yet. Add the first item above.", secondary: true) as progress
        } else {
            ui.Text("{done} of {total} done") as progress_count
        }
        for i in c.items {
            row(gap: .related) {
                ui.Checkbox(bind: i.done, label: "Done")
                ui.TextInput(bind: i.title, fill: 1.0)
            }
        }
        button(label: "Remove checked items", on: clear_done(c)) as clear_button
    }
}

/// A list half done, for a screenshot of a checklist in use.
scenario "groceries" {
    let c = root Checklist
    c.name = "Groceries"
    let milk = invoke(add(c, "Milk"))
    invoke(add(c, "Bread"))
    invoke(add(c, "Eggs"))
    invoke(check(milk, true))
}
