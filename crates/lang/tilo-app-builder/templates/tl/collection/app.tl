app so.tilo.template.collection "Reading list" (icon: .check, category: .office)

// Collection: items a person adds, edits, checks off and removes.
//
// Items live in a `Collection`, so each has an id of its own: concurrent adds keep both items,
// and an edit follows its item wherever it moves. `add` is the primary action, so a button, the
// palette, an agent and a test all make an item the same way. A checked item is one edit of its
// field, which is one undo step for whoever made it.

/// One thing to read.
type Item (untitled: "Untitled") {
    /// What the item is called. Collaborative text.
    title: Text
    /// Whether it has been read.
    done: Bool = false
}

/// The list of things to read.
type ReadingList (label: "Reading list") {
    /// The items, each with an id of its own.
    items: Collection<Item>
}

root ReadingList

default view reading_list for ReadingList

/// Adds an item to the list.
primary action add(list: ReadingList, title: Text (label: "Title of the new item")) -> Item (
    icon: .plus,
    label: "Add an item",
    did: "added {title}",
) {
    require title.trim() != "" "an item needs a title"
    list.items.insert(Item(title: title.trim()))
}

/// Marks an item read, or unread. It settles `done`, so the row's checkbox and an agent's edit
/// of the field are this one action, said in history by what it did.
action check(item: Item, done: Bool) (
    label: "Mark as read",
    settles: item.done,
    did: if done { "read" } else { "unread" },
) {
    item.done = done
}

/// Removes an item from the list, as one undo step.
action remove(list: ReadingList, item: Item) (icon: .trash, label: "Remove", did: "removed an item") {
    list.items.remove(item)
}

/// The list's window: the field for the next item and the items it holds.
view reading_list(list: ReadingList) {
    // The next item's title is this window's own until it is added.
    state draft: Text = ""
    std.page(list) {
        row(gap: .related) {
            ui.ControlRow(label: "Next item") {
                ui.TextInput(bind: draft, placeholder: "What to read next", fill: 1.0) as draft_input
            }
            button(label: "Add", on: add(list, draft).then(set(draft, ""))) as add_button
        }
        if list.items.len() == 0 {
            ui.Text("Nothing on the list yet. Add the first item above.", secondary: true) as empty
        }
        for item in list.items {
            row(gap: .related) {
                ui.Checkbox(bind: item.done, label: "Read")
                ui.TextInput(bind: item.title, fill: 1.0)
                button(label: "Remove", on: remove(list, item)) as remove_item
            }
        }
    }
}

/// A list with one item read, for a screenshot.
scenario "started" {
    let list = root ReadingList
    let first = invoke(add(list, "The Design of Everyday Things"))
    invoke(add(list, "Thinking in Systems"))
    invoke(check(first, true))
}
