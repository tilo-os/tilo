app test.shown "Shown" (icon: .hash, category: .utility, tagline: "Draws an item")

type Item (untitled: "Item") {
    name: Text
    touched: Bool = false
}

type Board {
    items: Collection<Item>
}

root board: Board

default view board for Board

default view item_view for Item

/// A board opens with its one item, as a browser opens on a page.
initial action start(b: Board) {
    if b.items.is_empty() {
        b.items.insert(Item(name: "the one"))
    }
}

/// What a caller does with an item: its row must be found while the window draws it.
action touch(x: Item) (label: "Touch") {
    x.touched = true
}

/// An action this workspace does not allow: its row is found, and a call of it is still refused.
action secret(x: Item) (label: "Secret") {
    require false "This workspace does not allow that"
    x.touched = true
}

view board(b: Board) {
    state drawn: Bool = true
    ui.NavShell(content_kind: .list, title: "Shown") {
        content: {
            stack {
                ui.Button(if drawn { "Put it away" } else { "Bring it back" }) {
                    on press: set(drawn, not drawn)
                }
                if drawn {
                    if let item = b.items.find(x -> true) {
                        show(item)
                    }
                }
            }
        }
    }
}

view item_view(x: Item) {
    ui.Text(x.name)
}
