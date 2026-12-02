/// A new login the vault did not keep, as the window of the person who asked says so.
scenario "a login the vault did not keep" {
    let v = root Vault
    let mail = v.items.insert(
        Item(entry: "f7d2a1", title: "Fastmail", kind: .login, changed: 1763370000),
    )
    mail.places.add("https://app.fastmail.com")
    v.adding.insert(Adding(state: "failed"))
}
