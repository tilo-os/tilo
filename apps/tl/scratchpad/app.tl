app so.tilo.scratchpad "Scratchpad" (
    icon: .sticky_note,
    category: .office,
    tagline: "Text you need only for a moment",
    keywords: ["scratch", "notepad", "quick note", "jot", "temporary", "sticky notes", "draft", "scribble", "notiz", "notizzettel", "schmierzettel", "schnellnotiz", "entwurf", "notizblock", "kritzelblock", "haftnotizen"],
)

/// The workspace's one note: what a person writes and nothing else. The app is this resource
/// and the editor over it; its history, sync and search are the system's, and it is named by
/// its first line, as a note begins.
type Note (untitled: "Untitled note") {
    body: RichText
}

root note: Note

default view note_page for Note

view note_page(n: Note) {
    std.document(n) {
        ui.BlockEditor(bind: n.body, placeholder: "Start writing…")
    }
}
