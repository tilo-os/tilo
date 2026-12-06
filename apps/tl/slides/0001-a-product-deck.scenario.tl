/// A populated three-slide product deck with title, content, and two-column layouts.
scenario "a product deck" -> Deck {
    let d = root Deck
    d.title = "Introducing Tilo"
    invoke(
        add_slide(
            d,
            title: "Introducing Tilo",
            body: "One workspace across all your devices.",
            layout: .title,
        ),
    )
    invoke(
        add_slide(
            d,
            title: "Why we built it",
            body: "Local-first CRDT resources, live collaboration, and fast native apps.",
            layout: .title_content,
        ),
    )
    invoke(
        add_slide(
            d,
            title: "Core apps",
            body: "Writer, Sheets, Slides, Mail, Chat, and Video Editor.",
            layout: .two_column,
        ),
    )
    d
}
