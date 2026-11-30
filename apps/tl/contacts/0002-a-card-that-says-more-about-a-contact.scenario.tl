/// A book that keeps Ada, and a file's card that says more about her: the card waits for
/// someone to say which of the two is hers.
scenario "a card that says more about a contact" -> Book {
    let ada = book.contacts.insert(
        Contact(name: "Ada Lovelace", org: "Analytical Engines", role: "Mathematician"),
    )
    ada.emails.insert(Labeled(label: "work", value: "ada@example.org"))
    book.review.insert(
        ImportCard(
            card: "VERSION:3.0\nFN:Ada Lovelace\nORG:Analytical Engines\nTITLE:Countess of Lovelace\nEMAIL;TYPE=work:ada@example.org\nTEL;TYPE=cell:+44 20 7946 0018\nEND:VCARD",
            name: "Ada Lovelace",
            uid: ada.uid,
            existing: .some(ada),
        ),
    )
    book
}
