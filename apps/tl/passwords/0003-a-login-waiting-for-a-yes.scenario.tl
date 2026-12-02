/// A new login waiting for the person's yes, as their window points them to where they give it.
scenario "a login waiting for a yes" {
    let v = root Vault
    let mail = v.items.insert(
        Item(entry: "f7d2a1", title: "Fastmail", kind: .login, changed: 1763370000),
    )
    mail.places.add("https://app.fastmail.com")
    v.adding.insert(Adding(state: "waiting"))
}
