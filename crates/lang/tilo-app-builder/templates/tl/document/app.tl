app so.tilo.template.document "Document" (icon: .file_text, category: .office)

// Document: collaborative text with a live preview.
//
// The title and the body are `Text`, so they merge character by character while two people type.
// The preview reads the same fields the inputs bind, so it follows every edit — this window's, a
// member's, an undo — with no notification code of its own. `clear` loses the words, so it is
// marked destructive: it runs at once from the API and every surface offers Undo for it.

/// A document: its title and its body.
type Document (untitled: "Untitled") {
    title: Text
    body: Text
}

root Document

default view document for Document

/// Clears the title and the body. Destructive, so Undo takes it back.
destructive action clear(d: Document) (icon: .trash, label: "Clear the document", did: "cleared the document") {
    d.title = ""
    d.body = ""
}

/// The editor and, under it, the preview of what it holds.
view document(d: Document) {
    std.page(d) {
        ui.Text("Title", role: .caption) as title_label
        ui.TextInput(bind: d.title, placeholder: "Untitled", autofocus: true) as title_input
        ui.TextInput(bind: d.body, placeholder: "Start writing…", lines: 10) as body_input
        section("Preview") {
            ui.Text(d.title, role: .heading) as preview_title
            ui.Text(d.body) as preview_body
        }
        button(label: "Clear", on: clear(d)) as clear_button
    }
}

/// A document with a title and a paragraph, to screenshot.
scenario "written" {
    let d = root Document
    d.title = "Launch plan"
    d.body = "Ship the first build on Thursday, and read what people ask before the next one."
}
