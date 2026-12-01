app so.tilo.lang.statebox "State box" (icon: .check, category: .office)

/// A page whose head is a template given view state: what it says follows the title typed
/// below it.
type Page {
    title: Text
}

root page: Page

default view page_view for Page

view page_view(p: Page) {
    state panel: Text = "problems"
    state goto: Text = ""
    stack {
        head(p, panel, goto)
        ui.TextInput(bind: p.title, placeholder: "Title")
    }
}

/// The page's head, as a template that takes state: what it says is the title written in the
/// field below it.
template view head(p: Page, panel: State<Text>, goto: State<Text>) {
    if p.title != "" {
        ui.Badge("Changed", tone: .warning)
    }
    if panel == "problems" and goto == "" {
        ui.Text("", role: .caption)
    }
}
