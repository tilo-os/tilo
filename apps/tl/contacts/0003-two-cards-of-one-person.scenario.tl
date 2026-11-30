/// Two cards of one person, written apart: the book marks each as possibly the other.
scenario "two cards of one person" -> Book {
    let ada = book.contacts.insert(
        Contact(name: "Ada Lovelace", org: "Analytical Engines", role: "Mathematician"),
    )
    ada.emails.insert(Labeled(label: "work", value: "ada@example.org"))
    let other = book.contacts.insert(Contact(name: "Ada Lovelace", org: "Analytical Engines"))
    other.emails.insert(Labeled(label: "home", value: "ada@example.org"))
    book
}
