app so.tilo.lang.dirtybox "Dirty box" (icon: .check, category: .office)

/// A page whose view says so of a code written in it: a code editor typed into and what reads it.
type Page {
    title: Text
}

root page: Page

default view page_view for Page

view page_view(p: Page) {
    stack {
        if p.title != "" {
            ui.Badge("Changed", tone: .warning)
        }
        ui.CodeEditor(bind: p.title, language: .plain_text)
    }
}
