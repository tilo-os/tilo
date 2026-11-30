scenario "a source this computer cannot read" -> Migration {
    let m = root Migrations
    m.migrations.insert(
        Migration(
            source: "outlook",
            title: "Outlook data files",
            device: "5b0e9c41d2a7f3e8",
            state: .offered,
            unavailable: "Outlook keeps its mail on Windows, and this computer runs Linux.",
        ),
    )
}
