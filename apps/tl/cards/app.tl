app so.tilo.cards "Cards" (
    icon: .layers,
    category: .office,
    tagline: "Learn vocabulary and review flashcards by subject",
    keywords: ["flashcards", "vocabulary", "study", "revision", "Vokabeln", "Karteikarten"],
    splash_budget: 250,
)

/// A prompt and its answer, filed by subject.
type Flashcard (title: front) {
    front: Text
    back: Text
    subject: Text = ""
    example: Text = ""
    starred: Bool = false

    search {
        filter "Starred" = starred (icon: .star)
        sort front a_z
    }
}

type Library {
    cards: Collection<Flashcard>
}

root library: Library

default view library_window for Library

default view details for Flashcard

fn path(raw: Text) -> Text {
    raw.split("/").map(s -> s.trim()).filter(s -> s != "").join("/")
}

/// Create a card. Separate nested subjects with a slash.
primary action add_card(
    lib: Library,
    front: Text,
    back: Text,
    subject: Text = "",
    example: Text = "",
) -> Flashcard (icon: .plus, label: "New card", key: "Ctrl+N", did: "added a card") {
    require front.trim() != "" "Enter a prompt"
    require back.trim() != "" "Enter an answer"
    lib.cards.insert(
        Flashcard(
            front: front.trim(),
            back: back.trim(),
            subject: path(subject),
            example: example.trim(),
        ),
    )
}

action star(card: Flashcard, starred: Bool = not card.starred) (
    icon: .star,
    label: "Star",
    on: card.starred,
) {
    card.starred = starred
}

destructive action delete(lib: Library, card: Flashcard) (
    icon: .trash_2,
    label: "Delete card",
    did: "deleted a card",
) {
    lib.cards.remove(card)
}

/// Count every ancestor once per card so a parent includes all its topics.
fn subjects(lib: Library) -> Map<Int> {
    let counts = Map<Int>()
    for card in lib.cards {
        let prefix = ""
        for part in path(card.subject).split("/") {
            if part != "" {
                prefix = if prefix == "" { part } else { "{prefix}/{part}" }
                counts.put(prefix, (counts.get(prefix) ?? 0) + 1)
            }
        }
    }
    counts
}

fn within(card: Flashcard, place: Text) -> Bool {
    let name = path(card.subject)
    if place == "all" {
        true
    } else if place == "stars" {
        card.starred
    } else {
        place == "s:{name}" or "s:{name}".starts_with("{place}/")
    }
}

fn caption(name: Text) -> Text {
    name.split("/").join("  ›  ")
}

view details(card: Flashcard) {
    ui.Scroll(fill_height: true) {
        page {
            card_fields(card)
        }
    }
}

view card_fields(card: Flashcard) {
    stack(gap: .group) {
        row(align: .center, wrap: true) {
            ui.Button(
                if card.starred { "Unstar" } else { "Star" },
                icon: .star,
                toggled: card.starred,
            ) {
                on press: star(card)
            }
            spacer()
            ui.Button("Delete", icon: .trash_2, role: .destructive) {
                on press: delete(root Library, card)
            }
        }
        ui.Card(title: "Front") {
            ui.EditableLabel(bind: card.front, role: .large_title, placeholder: "Prompt")
        }
        ui.Card(title: "Back") {
            ui.EditableLabel(bind: card.back, role: .title, placeholder: "Answer")
            ui.TextInput(bind: card.example, placeholder: "Add an example or memory aid")
        }
        ui.Card(title: "Subject") {
            ui.TextInput(bind: card.subject, placeholder: "Spanish / Travel")
            ui.Text("Use / to nest one subject inside another.", role: .caption, secondary: true)
        }
    }
}

view library_window(lib: Library) {
    state place: Text = "all"
    state selected: Option<Flashcard> = .none
    state query: Text = ""
    state studying: Bool = false
    state reverse: Bool = false
    state revealed: Bool = false
    state queue: List<Flashcard> = []
    state total: Int = 0
    on show(x: Flashcard): set(place, "all")
        .then(set(selected, .some(x)))
        .then(set(studying, false))
    let counts = subjects(lib)
    let listed = lib.cards.filter(c -> within(c, place))
    let shown = if query == "" { listed } else { listed.matching(query) }
    let focus = shown.filter(c -> selected == .some(c)).first() ?? shown.first()
    let title = if place == "all" {
        "All cards"
    } else if place == "stars" { "Starred" } else { caption(place.slice(2, place.len())) }
    if studying and total > 0 {
        let pending = remaining(lib, queue)
        let done = total - pending.len()
        ui.Scroll(fill_height: true) {
            page {
                stack(gap: .group) {
                    row(align: .center, wrap: true) {
                        ui.Button("End round", icon: .x) {
                            on press: set(studying, false)
                        }
                        spacer()
                        ui.Text("{done} / {total}", numeric: true)
                    }
                    ui.ProgressBar(done.to_float() / total.to_float(), label: "Round progress")
                    if let current = pending.first() {
                        let rest = pending.filter(c -> c != current)
                        ui.Card(title: caption(path(current.subject))) {
                            stack(gap: .group) {
                                ui.Text(
                                    if reverse { "Back" } else { "Front" },
                                    role: .caption,
                                    secondary: true,
                                )
                                ui.Text(
                                    if reverse { current.back } else { current.front },
                                    role: .large_title,
                                )
                                if revealed {
                                    ui.Text(
                                        if reverse { "Front" } else { "Back" },
                                        role: .caption,
                                        secondary: true,
                                    )
                                    ui.Text(
                                        if reverse { current.front } else { current.back },
                                        role: .title,
                                    )
                                    if current.example != "" {
                                        ui.Text(current.example, secondary: true)
                                    }
                                }
                            }
                        }
                        row(gap: .related, align: .center, wrap: true) {
                            ui.Button(
                                if current.starred { "Unstar" } else { "Star" },
                                icon: .star,
                                toggled: current.starred,
                            ) {
                                on press: star(current)
                            }
                            spacer()
                            if revealed {
                                ui.Button("Again", icon: .rotate_ccw) {
                                    on press: set(queue, rest + [current])
                                        .then(
                                            set(revealed, false),
                                        )
                                }
                                ui.Button("Got it", icon: .check, role: .primary) {
                                    on press: set(queue, rest).then(set(revealed, false))
                                }
                            } else {
                                ui.Button("Show answer", role: .primary) {
                                    on press: set(revealed, true)
                                }
                            }
                        }
                    } else {
                        ui.EmptyState(
                            "Round complete",
                            message: "You’ve worked through the whole stack.",
                            icon: .check,
                            action: "Back to cards",
                        ) {
                            on act: set(studying, false)
                        }
                    }
                }
            }
        }
    } else {
        ui.NavShell(
            content_kind: .page,
            sidebar_title: "Cards",
            title: title,
            overview_title: title,
            overview_count: shown.len(),
            nothing_listed: lib.cards.is_empty(),
            actions: [add_card],
        ) {
            on search(q: Text): set(query, q)
            sidebar: {
                ui.NavList(selected: place, title: "Cards") {
                    ui.NavItem("all", "All cards", icon: .layers, count: lib.cards.len()) {
                        on select: set(place, "all")
                    }
                    ui.NavItem(
                        "stars",
                        "Starred",
                        icon: .star,
                        count: lib.cards.count(c -> c.starred),
                    ) {
                        on select: set(place, "stars")
                    }
                    ui.NavSection("Subjects") {
                        for name in counts.keys().sort_by(n -> n.lower()) {
                            ui.NavItem(
                                "s:{name}",
                                caption(name),
                                icon: .folder,
                                count: counts.get(name) ?? 0,
                            ) {
                                on select: set(place, "s:{name}")
                            }
                        }
                    }
                }
            }
            overview: {
                if shown.is_empty() {
                    ui.EmptyState("No cards here", icon: .layers, action: "New card") {
                        on act: add_card(lib)
                    }
                } else {
                    ui.VirtualList(
                        selection_follows_focus: true,
                        in_column: true,
                        narrow: space.compact,
                    ) {
                        on select(x: Flashcard): set(selected, .some(x))
                        on activate(x: Flashcard): open(x)
                        for card in shown {
                            ui.ListItem(item: card) {
                                ui.ListRow(
                                    title: card.front,
                                    secondary: card.back,
                                    mark: if card.starred { .star },
                                    item: card,
                                )
                            }
                        }
                    }
                }
            }
            content: {
                if let card = focus {
                    ui.Scroll(fill_height: true) {
                        page {
                            stack(gap: .group) {
                                row(align: .center, wrap: true, gap: .related) {
                                    ui.Button(
                                        "Study ({shown.len()})",
                                        icon: .play,
                                        role: .primary,
                                    ) {
                                        on press: set(queue, shown)
                                            .then(
                                                set(total, shown.len()),
                                            )
                                            .then(
                                                set(revealed, false),
                                            )
                                            .then(
                                                set(studying, true),
                                            )
                                    }
                                    ui.Button("Back first", toggled: reverse) {
                                        on press: set(reverse, not reverse)
                                    }
                                }
                                card_fields(card)
                            }
                        }
                    }
                } else {
                    ui.EmptyState(
                        if lib.cards.is_empty() {
                            "Make your first card"
                        } else { "No cards here" },
                        message: "Add a prompt and an answer. Organize cards with subjects like Spanish / Travel.",
                        icon: .layers,
                        action: "New card",
                    ) {
                        on act: add_card(lib)
                    }
                }
            }
        }
    }
}

scenario "Travel vocabulary" -> Library {
    let lib = root Library
    let train = add_card(
        lib,
        "el andén",
        "platform",
        "Spanish / Travel",
        "El tren sale del andén tres.",
    )
    star(train)
    add_card(lib, "el billete", "ticket", "Spanish / Travel")
    add_card(lib, "la estación", "station", "Spanish / Travel")
    add_card(lib, "la cuenta", "the bill", "Spanish / Food")
    add_card(lib, "le matin", "morning", "French")
    lib
}

fn remaining(lib: Library, queue: List<Flashcard>) -> List<Flashcard> {
    let live = Map<Bool>()
    for c in lib.cards {
        live.put(c.id(), true)
    }
    queue.filter(c -> live.get(c.id()) != .none)
}

scenario "Empty library" -> Library {
    root Library
}
