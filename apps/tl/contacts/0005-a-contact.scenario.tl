/// One contact on their own, open: the page a person reads of them, with what colleagues did to
/// the card since (a group given, a group taken), so its history reads in the same words every
/// app's does.
scenario "a contact" -> Contact {
    let ada = book.contacts.insert(
        Contact(
            name: "Ada Lovelace",
            org: "Analytical Engines",
            role: "Mathematician",
            favorite: true,
        ),
    )
    ada.emails.insert(Labeled(label: "work", value: "ada@example.org"))
    ada.phones.insert(Labeled(label: "mobile", value: "+44 20 7946 0018"))
    ada.groups.add("Work")
    book.groups.insert(Group(name: "Work"))
    invoke(group(book, ada, "Friends"), by: person("Sam"), at: 2026-06-30T09:00Z)
    invoke(ungroup(ada, "Work"), by: person("Mia"), at: 2026-06-30T09:05Z)
    ada
}
