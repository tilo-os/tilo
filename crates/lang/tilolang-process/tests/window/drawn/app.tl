app test.drawn "Drawn" (icon: .hash, category: .utility, tagline: "Draws a record its control acts on")

/// A record the view draws under a control that acts on it: no page of it is shown.
type Item (untitled: "Item") {
    name: Text
    touched: Bool = false
}

type Board {
    items: Collection<Item>
}

root board: Board

default view board for Board

/// A board opens with its one item.
initial action start(b: Board) {
    if b.items.is_empty() {
        b.items.insert(Item(name: "the one"))
    }
}

/// What the drawn control runs: the record it acts on.
action touch(x: Item) (label: "Touch") {
    x.touched = true
}

view board(b: Board) {
    ui.NavShell(content_kind: .list, title: "Drawn") {
        content: {
            stack {
                if let item = b.items.find(x -> true) {
                    ui.Text(item.name)
                    ui.Button("Touch") {
                        on press: touch(item)
                    }
                }
            }
        }
    }
}
