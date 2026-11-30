/// Two people, a week into a project: one colleague, one friend, one group between them.
scenario "a shared address book" {
    let ada = book.contacts.insert(
        Contact(
            name: "Ada Lovelace",
            org: "Analytical Engines",
            role: "Mathematician",
            website: "https://example.org/ada",
            favorite: true,
        ),
    )
    ada.emails.insert(Labeled(label: "work", value: "ada@example.org"))
    ada.phones.insert(Labeled(label: "mobile", value: "+44 20 7946 0018"))
    ada.addresses.insert(
        Address(
            label: "home",
            street: "12 St James's Square",
            city: "London",
            region: "",
            postal: "SW1Y 4JH",
            country: "United Kingdom",
        ),
    )
    ada.groups.add("Work")
    book.groups.insert(Group(name: "Work"))
    let grace = book.contacts.insert(
        Contact(name: "Grace Hopper", org: "US Navy", role: "Rear admiral"),
    )
    grace.emails.insert(Labeled(label: "work", value: "grace@example.org"))
    book.contacts.insert(Contact(name: "Sam Okafor", notes: RichText("Met at the market.")))
}
