app so.tilo.lang.private-places "Private places" (icon: .file_text, category: .utility)

/// A note only the person who wrote it reads.
type Note (readers: author) {
    title: Text = ""
}

/// A card every member reads.
type Card {
    title: Text = ""
}

/// The workspace's shelf: notes, each its author's alone, and cards everyone reads.
type Shelf {
    notes: Collection<Note>
    cards: Collection<Card>
}

root Shelf

default view shelf for Shelf

default view note for Note

default view card for Card

/// The notes and cards the person reads.
view shelf(s: Shelf) {
    std.page(s) {
        for n in s.notes {
            ui.ListRow(n.title, item: n)
        }
        for c in s.cards {
            ui.ListRow(c.title, item: c)
        }
    }
}

/// A note, at its front or at its back.
view note(n: Note) {
    state side: Text = "front"
    on show front "Front": set(side, "front")
    on show back "Back": set(side, "back")
    ui.Text("{n.title}: {side}")
}

/// A card, at its front or at its back.
view card(c: Card) {
    state side: Text = "front"
    on show front "Front": set(side, "front")
    on show back "Back": set(side, "back")
    ui.Text("{c.title}: {side}")
}

/// Writes a note.
action add_note(s: Shelf, title: Text) -> Note (label: "Add note") {
    let n = Note(title: title)
    s.notes.insert(n)
    n
}

/// Writes a card.
action add_card(s: Shelf, title: Text) -> Card (label: "Add card") {
    let c = Card(title: title)
    s.cards.insert(c)
    c
}
