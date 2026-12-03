app so.tilo.lang.reaching "Reaching" (icon: .check, category: .office)

/// A desk: the size it is cut to, and what was last done to it.
type Desk {
    size: Text
    said: Text
}

root desk: Desk

/// Cuts the desk to a size.
action pick(d: Desk, size: Text) {
    d.size = size
}

/// Marks the desk.
action mark(d: Desk) {
    d.said = "Marked"
}

/// Clears the mark.
action clear(d: Desk) {
    d.said = "Cleared"
}

default view desk_view for Desk

view desk_view(d: Desk) {
    stack {
        ui.Text("Cut to {d.size}", role: .caption)
        ui.Dropdown(value: "{d.size}", options: ["Small", "Large"], caption: "Size") {
            on change(size: Text): pick(d, size)
        }
        ui.MenuButton("Desk") {
            ui.MenuItem("Mark") {
                on choose: mark(d)
            }
            ui.MenuSeparator()
            ui.MenuItem("Clear") {
                on choose: clear(d)
            }
        }
        said_row(d)
        shelves(d)
        ui.EmptyState("No shelf yet", icon: .folder, action: "Mark the desk", hint: "Or clear it") {
            on act: mark(d)
            on hint_act: clear(d)
        }
    }
}

/// Two shelves, each opening through an action of its own.
view shelves(d: Desk) {
    ui.VirtualList {
        ui.ListItem(value: "first") {
            ui.ListRow(title: "First shelf") {
                on activate: clear(d)
            }
        }
        ui.ListItem(value: "second") {
            ui.ListRow(title: "Second shelf") {
                on activate: mark(d)
            }
        }
    }
}

/// What was last done to the desk, with a menu of its own.
view said_row(d: Desk) {
    ui.ListRow("The desk", secondary: d.said)
    ui.ContextMenu {
        ui.MenuItem("Mark it") {
            on choose: mark(d)
        }
    }
}
