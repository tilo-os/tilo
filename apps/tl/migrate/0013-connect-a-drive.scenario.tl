scenario "Connect a drive" -> Migration {
    let m = root Migrations
    m.migrations.insert(
        Migration(source: "disk", title: "Import from a drive", device: "local", state: .offered),
    )
}
