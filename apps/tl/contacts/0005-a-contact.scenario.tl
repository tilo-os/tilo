/// One contact on their own, open: the page a person reads of them.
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
    ada
}
