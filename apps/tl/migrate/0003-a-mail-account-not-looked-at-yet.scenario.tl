scenario "a mail account not looked at yet" -> Migration {
    let m = root Migrations
    m.migrations.insert(
        Migration(
            source: "imap",
            title: "A mail account on its server",
            device: "5b0e9c41d2a7f3e8",
            state: .offered,
            connects: true,
            asks_url: "imaps://mail.example.com",
            asks_login: "you@example.com",
        ),
    )
}
