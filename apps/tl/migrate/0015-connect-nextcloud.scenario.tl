scenario "Connect Nextcloud" -> Migration {
    let m = root Migrations
    m.migrations.insert(
        Migration(
            source: "nextcloud",
            title: "Nextcloud",
            device: "local",
            state: .offered,
            connects: true,
            asks_url: "https://cloud.example.com",
            asks_login: "you",
        ),
    )
}
