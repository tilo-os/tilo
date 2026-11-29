app so.tilo.example.localized "Localized" (icon: .globe, category: .utility)

// Localized: every word a person reads is a message, read in their language.
//
// The package writes its words once, in English, where they belong: the text of its views, its
// actions' labels, what its types and fields are called, the first sentence of each doc comment.
// The compiler makes each of them a message with a key of its own, and a translation beside the
// source (`locales/de-DE.ftl`) says them in another language. Nothing here names a key or picks
// a language.
//
// A value that varies goes into the words as an argument named after what is interpolated:
// `"Welcome, {reader}!"` is `Welcome, { $reader }!` to a translator, who decides the words
// around it, plural forms included. English chooses between its three sentences for the count
// in code; German says each of them, and could choose its own forms with a Fluent selector over
// the same argument, as a language with more plural forms than English must.
//
// A window speaks one language: the person's, when the package ships it, and English otherwise.
// A language changed in Settings relabels every word where it stands, with no rebuild.

/// A shelf of books and the person who reads them.
type Shelf (label: "Shelf") {
    /// The reader's name.
    reader: Text (label: "Reader")
    /// How many books stand on the shelf.
    books: Int merge counter
}

root Shelf

default view shelf for Shelf

/// Puts a book on the shelf.
primary action add_book(s: Shelf) (icon: .plus, label: "Put a book on the shelf", did: "put a book on the shelf") {
    s.books += 1
}

/// Takes a book off the shelf.
action remove_book(s: Shelf) (icon: .minus, label: "Take a book off the shelf", did: "took a book off the shelf") {
    require s.books > 0 "the shelf is empty"
    s.books -= 1
}

/// How the count of books reads. English has a sentence for none, one and several; each is a
/// message a translation says in its own words.
fn shelf_count(count: Int) -> Text {
    if count == 0 {
        "The shelf is empty."
    } else if count == 1 {
        "One book on the shelf."
    } else {
        "{count} books on the shelf."
    }
}

/// The shelf's window. Every literal in it is a message: a label, a placeholder, a caption.
view shelf(s: Shelf) {
    let reader = s.reader.trim()
    std.page(s) {
        section("Bookshelf") {
            ui.ControlRow(label: "Reader") {
                ui.TextInput(bind: s.reader, placeholder: "Your name", fill: 1.0) as reader_input
            }
            if reader.is_empty() {
                ui.Text("Welcome!", role: .heading) as greeting
            } else {
                ui.Text("Welcome, {reader}!", role: .heading) as greeting_named
            }
            ui.Text(shelf_count(s.books)) as book_count
            row(gap: .related) {
                button(label: "Take one off", on: remove_book(s)) as remove_button
                button(label: "Add a book", on: add_book(s)) as add_button
            }
            ui.Text("Change the system language to see this app in German.", role: .caption)
        }
    }
}
