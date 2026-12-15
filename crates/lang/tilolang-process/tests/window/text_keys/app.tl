app so.tilo.lang.text-keys "Text keys" (icon: .keyboard, category: .utility)

/// The page whose field a person names something in, its menu offering the same key.
type Page {
    title: Text = ""
    naming: Bool = false
    selected: Bool = false
}

root page: Page

/// Runs what the menu's Ctrl+A names: the page says it selected everything.
action select_all(p: Page) {
    p.selected = true
}

default view page_view for Page

view page_view(p: Page) {
    ui.NavShell(content_kind: .document, overview_title: "Text keys") {
        overview_actions: {
            ui.MenuButton("More", icon: .ellipsis, icon_only: true) {
                ui.MenuItem("Select all", icon: .check, key: "Ctrl+A") {
                    on choose: select_all(p)
                }
            }
        }
        overview: {
            ui.EmptyState("Nothing to list", icon: .check)
        }
        content: {
            stack {
                ui.Text(p.title)
                if p.selected {
                    ui.Text("Selected all")
                }
                if p.naming {
                    ui.TextInput(bind: p.title, autofocus: true, entry: true)
                }
            }
        }
    }
}

scenario "naming" -> Page {
    let p = root Page
    p.naming = true
    p.title = "Projects"
    p
}

scenario "plain" -> Page {
    root Page
}
