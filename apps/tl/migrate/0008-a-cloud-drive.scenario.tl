scenario "a cloud drive" -> Migration {
    let m = root Migrations
    m.migrations.insert(
        Migration(
            source: "gdrive",
            title: "Google Drive",
            device: "5b0e9c41d2a7f3e8",
            state: .offered,
            connects: true,
        ),
    )
}
