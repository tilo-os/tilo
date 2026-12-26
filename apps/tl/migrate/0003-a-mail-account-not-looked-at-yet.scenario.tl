scenario "a mail account not looked at yet" -> Migration {
    let m = root Migrations
    m.migrations.insert(
        Migration(
            source: "mail",
            title: "Mail",
            device: "5b0e9c41d2a7f3e8",
            state: .offered,
            connects: true,
            asks_login: "you@example.com",
        ),
    )
}
