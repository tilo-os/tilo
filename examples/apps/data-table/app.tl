app so.tilo.example.data-table "Data Table" (icon: .table, category: .development)

// Data table: columns over a source of a hundred million rows.
//
// A `ui.DataTable` is its columns and its rows. A text column reads each row's cell by the
// column's header, and that text is also what the cell says to assistive technology; a column of
// controls (`controls: true`) holds a live control in each cell, a button that acts on its own
// row. The rows come from `for id in 0..row_count()`, a range standing in for a database: the
// host renders the rows the table shows, so opening the window builds a screen of rows, not a
// hundred million.
//
// The rows are not resource state. What the person did with them, the rows they opened, is:
// stored, synced and undoable. A cell's Open button calls the review's own action, so a press, the
// palette and an agent open a row the same way. Which row is selected is the window's own.
/// How many rows the source holds. A row is read when the table shows it.
fn row_count() -> Int {
    100000000
}

/// What the person did with the rows: the ones they opened, newest first. Stored, synced and
/// undoable; the rows themselves stay in their source.
type Review {
    /// The rows opened last, newest first: five at most.
    opened: List<Int>
}

root Review

default view window for Review

/// Opens a row: it moves to the front of the five opened last.
action open_row(r: Review, id: Int) (icon: .external_link, label: "Open a row") {
    require id >= 0 and id < row_count() "No such row"
    r.opened = ([id] + r.opened.filter(x -> x != id)).take(5)
}

/// A row's status, as the source says it: every third row is closed.
fn status_of(id: Int) -> Text {
    if id % 3 == 0 { "Closed" } else { "Open" }
}

/// What the window says of the rows opened last.
fn recently_opened(r: Review) -> Text {
    if r.opened.is_empty() {
        "No rows opened yet"
    } else {
        "Recently opened: {r.opened.map(id -> "Row {id}").join(", ")}"
    }
}

/// The review's window: the table over every row, and the rows opened last under it.
view window(r: Review) {
    // The row selected, by the value it stands for: the window's own, never stored.
    state chosen: List<Text> = []
    std.page(r, fill: true) {
        ui.DataTable(name: "Results", fill: true, selectable: true, chosen_values: chosen) {
            on select_value(id: Text): set(chosen, [id])
            columns: {
                ui.DataTableColumn("Name", width: .flex)
                ui.DataTableColumn("Status", width: .fixed, pixels: 120.0)
                ui.DataTableColumn("Actions", width: .fixed, pixels: 120.0, controls: true)
            }
            for id in 0..row_count() {
                ui.DataTableRow(value: "{id}") {
                    ui.DataTableCell("Name", value: "Row {id}")
                    ui.DataTableCell("Status", value: status_of(id))
                    ui.DataTableCell("Actions", value: "Open") {
                        control: {
                            ui.Button("Open", size: .small) {
                                on press: open_row(r, id)
                            }
                        }
                    }
                }
            }
        }
        ui.Text(recently_opened(r), role: .caption, secondary: true, live: .polite) as recent
    }
}

/// A review of a few rows opened.
scenario "a few rows opened" {
    let r = root Review
    open_row(r, 3)
    open_row(r, 7)
    open_row(r, 41999)
}
