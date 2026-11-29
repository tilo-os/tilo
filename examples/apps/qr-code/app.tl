app so.tilo.example.qr-code "QR Code" (icon: .qr_code, category: .utility)

// QR code: a generated visual that follows a resource.
//
// The text field edits the payload; the code below it is drawn from the payload on every change.
// A view is a function of what it reads, so nothing copies the payload into the picture or
// listens for it to change: the part of the view that reads it is drawn again, and typing never
// rebuilds the field itself.
//
// A picture is invisible to a screen reader, an agent or a test, so the code carries alternative
// text naming what it encodes. Until there is a payload the app shows an empty state saying what
// to do, rather than a code for some sample text.

/// What the code encodes: stored, synced and undoable.
type Code (label: "QR code") {
    /// The text or link the code holds.
    payload: Text (label: "Text or link")
}

root Code

default view code for Code

/// Clears the payload. It is an action, so the palette and agents offer it by name, and undo
/// brings the payload back.
action clear(c: Code) (icon: .x, label: "Clear the payload", did: "cleared the code") {
    c.payload = ""
}

/// The window: the field that edits the payload, and the code drawn from it.
view code(c: Code) {
    std.page(c) {
        ui.ControlRow(label: "Text or link") {
            ui.TextInput(bind: c.payload, placeholder: "Paste a link or type some text", fill: 1.0) as payload_input
        }
        if c.payload.is_empty() {
            ui.EmptyState("Nothing to encode yet", icon: .qr_code)
        } else {
            ui.QrCode(c.payload, alt: "QR code for {c.payload}") as output
        }
        button(label: "Clear", on: clear(c)) as clear_button
    }
}

/// A code for a link, for a screenshot of the code drawn.
scenario "encoded" {
    let c = root Code
    c.payload = "https://tilo.dev"
}
