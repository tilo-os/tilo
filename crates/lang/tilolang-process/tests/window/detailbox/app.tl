app so.tilo.lang.detailbox "Detail box" (icon: .check, category: .office)

/// A shelf whose rows open a book beside the list: a detail page that reads the field it edits.
type Book {
    title: Text
}

type Shelf {
    books: Collection<Book>
}

root shelf: Shelf

action add(s: Shelf, title: Text) -> Book {
    s.books.insert(Book(title: title))
}

default view shelf_view for Shelf

view shelf_view(s: Shelf) {
    stack {
        ui.Button("Add a book", icon: .plus) {
            on press: add(s, "Untitled")
        }
        list(s.books) { b ->
            ui.ListRow(b.title) {
                on activate: open(b)
            }
        }
    }
}

default view book_view for Book

view book_view(b: Book) {
    stack {
        if b.title != "" {
            ui.Badge("Changed", tone: .warning)
        }
        ui.TextInput(bind: b.title, placeholder: "Title")
    }
}
