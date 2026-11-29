app so.tilo.example.virtual-list "Virtual List" (icon: .list, category: .development)

// Virtual list: a hundred million rows, a few dozen built.
//
// A `ui.VirtualList` over `for i in 0..activity_count()` holds the numbers of the range, not
// rows for them: the runtime builds the row of a number only when the list shows it (the rows in
// view and a little overscan) and forgets it when it scrolls away. The source here is a range of
// ids standing in for a database or a service; what a row shows of activity `i` is worked out
// from `i` when the row is built. Only what the person did with the rows, which ones they
// opened, is resource state.
//
// Rows have stable keys (their number) and heights of their own: every fifth row says more, and
// the list measures each row as it builds it. Each row is an ordinary view, so its Open button is
// a control of its own, and pressing it does not select the row.
/// How many activities the source holds. None is built until its row is in view.
fn activity_count() -> Int {
    100000000
}

/// What the person did with the activities: the ones they opened, newest first. Stored, synced
/// and undoable; the activities themselves stay in their source.
type Feed {
    /// The activities opened last, newest first: five at most.
    opened: List<Int>
}

root Feed

default view window for Feed

/// Opens an activity: it moves to the front of the five opened last.
action open_activity(f: Feed, id: Int) (icon: .external_link, label: "Open an activity") {
    require id >= 0 and id < activity_count() "No such activity"
    f.opened = ([id] + f.opened.filter(x -> x != id)).take(5)
}

/// What the list says of the activity opened last.
fn last_opened(f: Feed) -> Text {
    if let id = f.opened.first() { "Last opened: Activity {id}" } else { "Nothing opened yet" }
}

/// The feed's window: every activity in one list, and the one opened last under it.
view window(f: Feed) {
    // Which rows the person chose: the window's own presentation, by each row's stable key, so
    // a chosen row stays chosen when it scrolls away and its row is built again.
    state chosen: List<Text> = []
    std.page(f, fill: true) {
        ui.VirtualList(name: "Activities", multi_select: true, chosen_values: chosen) {
            on selected_values(keys: List<Text>): set(chosen, keys)
            for i in 0..activity_count() {
                ui.ListItem(value: "{i}") {
                    activity_row(f, i)
                }
            }
        }
        ui.Text(last_opened(f), role: .caption, secondary: true, live: .polite)
    }
}

/// One activity's row: what it is called, a second line on every fifth one, and its own Open.
view activity_row(f: Feed, i: Int) {
    ui.ListRow(
        title: "Activity {i}",
        secondary: if i % 5 == 0 {
            "A longer entry: the list measures each row it builds"
        },
    ) {
        trailing: {
            ui.Button("Open", size: .small) {
                on press: open_activity(f, i)
            }
        }
    }
}

/// A feed someone has been reading: three activities opened, the last one first.
scenario "a morning's reading" {
    let f = root Feed
    open_activity(f, 42)
    open_activity(f, 7)
    open_activity(f, 1999)
}
