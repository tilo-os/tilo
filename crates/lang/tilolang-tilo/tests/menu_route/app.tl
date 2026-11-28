app so.tilo.lang.menu_route "Menu route" (icon: .folder, category: .office)

/// A note that sits in a folder, or in the inbox when it sits in none.
type Note {
    title: Text
    folder: Text = ""
}

root note: Note

/// Puts the note back in the inbox.
action unfile(n: Note) (label: "Inbox", icon: .inbox) {
    require n.folder != "" "It is in the inbox already"
    n.folder = ""
}

/// Files the note into `folder`.
action file(n: Note, folder: Text) (label: "File", icon: .folder) {
    n.folder = folder
}

default view note_view for Note

view note_view(n: Note) {
    stack {
        ui.Text(n.title)
        ui.MenuButton(if n.folder == "" { "Inbox" } else { n.folder }, icon: .folder) {
            ui.MenuItem("Inbox", icon: .inbox, checked: n.folder == "") {
                on choose: unfile(n)
            }
            ui.MenuItem("Work", icon: .folder, checked: n.folder == "Work") {
                on choose: file(n, "Work")
            }
            ui.MenuItem("Home", icon: .folder, checked: n.folder == "Home") {
                on choose: file(n, "Home")
            }
        }
    }
}
