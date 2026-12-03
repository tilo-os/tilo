app so.tilo.lang.handmade "Shelf" (icon: .bookmark, category: .office)

/// A book on a shelf, and whether it was read.
type Book {
    title: Text
    read: Bool = false
}

/// The workspace's books, and two pins a press can open at once.
type Shelf {
    books: Collection<Book>
    pins: Collection<Pin>
    first_pin: Pin
    second_pin: Pin
}

/// A place a `shelf:` link names, and whether opening it wiped it.
type Pin {
    name: Text = ""
    wiped: Bool = false
}

root Shelf

default view shelf for Shelf

default view book for Book

default view pin for Pin

/// Puts a book on the shelf.
primary action new_book(s: Shelf) -> Book (icon: .plus) {
    s.books.insert(Book(title: "Untitled"))
}

/// Puts two books on the shelf at once, as a bulk action that answers several does: the first
/// alone is what a window shows.
action new_pair(s: Shelf) -> List<Book> (icon: .plus, label: "New pair") {
    let first = Book(title: "One")
    let second = Book(title: "Two")
    s.books.insert(first)
    s.books.insert(second)
    [first, second]
}

/// Marks a book read or unread.
action mark(b: Book, read: Bool = not b.read) (
    label: if read { "Mark read" } else { "Mark unread" },
    icon: .check,
    on: b.read,
) {
    b.read = read
}

/// Takes a book off the shelf.
destructive action remove(s: Shelf, b: Book) (icon: .trash) {
    s.books.remove(b)
}

/// Opens a `shelf:<name>` link: the pin of that name, made the first time a link names it.
action open_link(s: Shelf, link: Text) -> host.Resource {
    let name = link.slice(6, link.len())
    if let p = s.pins.find(x -> x.name == name) {
        return p
    }
    s.pins.insert(Pin(name: name))
}

/// Wipes a pin: what a person's own press of it confirms first.
destructive action wipe(p: Pin) {
    p.wiped = true
}

/// Opening a pin wipes it: a run the person pressed for waits for their yes on the way, one
/// nobody pressed for runs through.
opened action arrive(p: Pin) {
    wipe(p)
}

/// The shelf's window, composed from the toolkit's components and the platform's answers
/// rather than `std.list`: a book is a row that carries its own item, and a book opens beside
/// the list. The bar's buttons and each row's menu and swipe are the host's.
view shelf(s: Shelf) {
    // A book a chosen action made opens beside the list, as a pressed row does; a signpost
    // opens the pin it points to instead.
    on show(b: Book): if b.title == "Signpost" {
        open((root Shelf).first_pin)
    } else {
        open(b)
    }
    ui.NavShell(
        content_kind: .document,
        overview_title: meta(s).title,
        overview_count: s.books.count(b -> true),
    ) {
        overview: {
            ui.VirtualList(selection_follows_focus: true, in_column: true) {
                on select(b: Book): open(b, front: false)
                on activate(b: Book): open(b)
                for b in s.books {
                    ui.ListItem(item: b) {
                        ui.ListRow(title: b.title, mark: if b.read { .check })
                    }
                }
            }
        }
        content: {
            // Two opens in one step: both show, the last in front.
            ui.Button("Open both pins") {
                on press: open(s.first_pin).then(open(s.second_pin))
            }
        }
    }
}

/// A book's window: its title, and what can be done with it behind the "…" beside it.
view book(b: Book) {
    ui.NavShell(content_kind: .document, title: meta(b).title) {
        content: {
            ui.Scroll {
                page {
                    stack(gap: .section) {
                        ui.TextInput(bind: b.title, placeholder: "Title")
                    }
                }
            }
        }
    }
}

/// A pin's window: its name, and whether opening it wiped it.
view pin(p: Pin) {
    page {
        stack {
            text(p.name)
            text(if p.wiped { "Wiped" } else { "Kept" })
        }
    }
}

/// A shelf with two books, the first one open.
scenario "two books" -> Book {
    let s = root Shelf
    let first = s.books.insert(Book(title: "Piranesi"))
    s.books.insert(Book(title: "The Dispossessed", read: true))
    first
}

/// A shelf whose two pins are named, so opening one shows it by name.
scenario "two pins" {
    let s = root Shelf
    s.first_pin = Pin(name: "Beacon")
    s.second_pin = Pin(name: "Compass")
}

/// A shelf whose one book is a signpost to its first pin.
scenario "a signpost" {
    let s = root Shelf
    s.first_pin = Pin(name: "Beacon")
    s.books.insert(Book(title: "Signpost"))
}
