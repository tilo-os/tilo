scenario "Only saved passwords" -> Migration {
    let m = root Migrations
    let g = m.migrations.insert(
        Migration(source: "browsers", title: "Local browsers", state: .complete, run: "run-1"),
    )
    g.brought.insert(Count(kind: "passwords", count: 12))
    g
}
