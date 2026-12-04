app so.tilo.lang.board "Board" (icon: .layout_grid, category: .office)

/// A card: one thing to get done, with notes, in one column of the board.
type Card {
    title: Text
    notes: Text
    /// The column it was in, in a board whose cards were not yet kept in their columns.
    column: Column
}

/// A column of the board: a stage the cards go through, such as "Doing", with its cards in
/// order.
type Column {
    title: Text
    cards: Collection<Card>
}

/// The workspace's board: its columns, left to right, each with its cards.
type Board {
    columns: Collection<Column>
    /// Every card, in a board whose cards were not yet kept in their columns.
    cards: Collection<Card>
}

root Board

default view board for Board

default view card_page for Card

/// Puts each card of a board kept before cards stood in their columns into the column it was in,
/// in the order the board showed them.
migration action place_cards(b: Board) {
    for card in b.cards {
        let col = card.column
        col.cards.move(card, to: col.cards.len())
    }
}

/// Adds a column at the right of the board.
primary action new_column(b: Board) -> Column (icon: .plus, label: "New column") {
    b.columns.insert(Column(title: std.say("Untitled")))
}

/// Adds a card at the foot of a column, under the title typed in the entry that adds there: a
/// card is named where it is made, not left "Untitled". An entry with nothing but space in it
/// makes no card: it never runs this.
action new_card(col: Column, title: Text = "") -> Card (icon: .plus, label: "New card") {
    col.cards.insert(Card(title: title))
}

/// Moves a card to the foot of a column.
action move_to(card: Card, col: Column) (icon: .arrow_right, label: "Move to {col.title}") {
    col.cards.move(card, to: col.cards.len())
}

/// Moves a card to just above another, in that card's column.
action move_before(col: Column, card: Card, next: Card) {
    col.cards.move(card, before: next)
}

/// Deletes a card.
destructive action delete_card(col: Column, card: Card) (icon: .trash, label: "Delete") {
    col.cards.remove(card)
}

/// Renames a column.
action rename_column(col: Column, title: Text) (icon: .pencil, label: "Rename column") {
    col.title = title
}

/// Deletes a column and its cards from the board.
destructive action delete_column(b: Board, col: Column) (icon: .trash, label: "Delete column") {
    b.columns.remove(col)
}

/// Sets up a board with three starter columns: To do, Doing, and Done.
action setup_starter_board(b: Board) (icon: .layout_grid, label: "Create starter columns") {
    require b.columns.is_empty() "Board already has columns"
    b.columns.insert(Column(title: std.say("To do")))
    b.columns.insert(Column(title: std.say("Doing")))
    b.columns.insert(Column(title: std.say("Done")))
}

/// The board's window: a list per column with its cards, each card its title and the start of
/// its notes. A card is dragged to another place or column, or moved from its menu, which also
/// holds its actions, and opens in a page of its own.
view board(b: Board) {
    state renaming: Option<Column> = .none
    std.page(b, canvas: true, fill: true, empty: b.columns.is_empty()) {
        header: {
            if b.columns.is_empty() {
                ui.Button("Create starter columns", icon: .layout_grid) {
                    on press: setup_starter_board(b)
                }
            }
        }
        ui.Scroll(across: true, fill_height: true) {
            ui.Board {
                for col in b.columns {
                    let col_title = if col.title != "" { col.title } else { std.say("Untitled") }
                    // A column adds at its foot, in its own place: typing there puts the card
                    // in that column.
                    ui.BoardList(col, title: col_title, count: col.cards.len()) {
                        on drop(moved: Card): move_to(moved, col)
                        foot: {
                            stack(gap: .tight) {
                                std.add_entry("New card", new_card(col))
                                if renaming == .some(col) {
                                    row(gap: .tight, align: .center) {
                                        ui.TextInput(
                                            bind: col.title,
                                            placeholder: "Column name",
                                            fill,
                                        ) {
                                            on submit: set(renaming, .none)
                                        }
                                        ui.Button(
                                            "Done",
                                            icon: .check,
                                            size: .small,
                                            role: .primary,
                                        ) {
                                            on press: set(renaming, .none)
                                        }
                                    }
                                } else {
                                    row(gap: .tight, align: .center) {
                                        ui.Button(
                                            "Rename",
                                            icon: .pencil,
                                            role: .plain,
                                            size: .small,
                                        ) {
                                            on press: set(renaming, .some(col))
                                        }
                                        spacer
                                        ui.Button(
                                            "Delete column",
                                            icon: .trash,
                                            role: .plain,
                                            size: .small,
                                            icon_only: true,
                                        ) {
                                            on press: delete_column(b, col)
                                        }
                                    }
                                }
                            }
                        }
                        for card in col.cards {
                            card_tile(b, col, card)
                        }
                    }
                }
            }
        }
    }
}

/// A card on the board: its title and the start of its notes, as a row. It opens in a page,
/// takes a card dropped on it to just above it, and its menu moves it to another column or runs
/// its actions.
view card_tile(b: Board, col: Column, card: Card) {
    ui.BoardCard(card) {
        on activate: open(card)
        on drop(moved: Card): move_before(col, moved, card)
        menu: {
            for other in b.columns {
                if other != col {
                    let target_title = if other.title != "" {
                        other.title
                    } else { std.say("Untitled") }
                    ui.MenuItem("Move to {target_title}", icon: .arrow_right) {
                        on choose: move_to(card, other)
                    }
                }
            }
            ui.MenuItem("Delete", icon: .trash, destructive: true) {
                on choose: delete_card(col, card)
            }
        }
        card_row(card)
    }
}

/// A card as its row, which the card shows as a card: its title, and the start of its notes.
view card_row(card: Card) {
    let title = if card.title != "" { card.title } else { std.say("Untitled card") }
    let notes = if card.notes != "" { card.notes }
    row(title, secondary: notes)
}

/// A card's page: its title and its notes.
view card_page(card: Card) {
    std.document(card) {
        ui.TextInput(bind: card.title, placeholder: "Title", title: true)
        ui.BlockEditor(bind: card.notes, placeholder: "Notes")
    }
}

/// A team's board a week into a release: three columns with cards in each.
scenario "a release board" {
    let b = root Board
    let todo = b.columns.insert(Column(title: "To do"))
    let doing = b.columns.insert(Column(title: "Doing"))
    let done = b.columns.insert(Column(title: "Done"))
    todo.cards.insert(
        Card(
            title: "Write the release notes",
            notes: "Lead with the sync fix, then the new board.",
        ),
    )
    todo.cards.insert(Card(title: "Screenshots for the docs"))
    todo.cards.insert(Card(title: "Translate the onboarding", notes: "German and French first."))
    todo.cards.insert(Card(title: "Check the importer on large tables"))
    doing.cards.insert(
        Card(title: "Fix the sidebar at large text", notes: "It collapses too early above 150%."),
    )
    doing.cards.insert(Card(title: "Review the sharing dialog"))
    done.cards.insert(Card(title: "Bump the version"))
    done.cards.insert(Card(title: "Merge the offline queue", notes: "Landed on Tuesday."))
    done.cards.insert(Card(title: "Plan the next cycle"))
}
