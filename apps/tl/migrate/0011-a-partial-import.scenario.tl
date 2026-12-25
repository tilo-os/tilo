scenario "A partial import" -> Migration {
    let m = root Migrations
    let g = m.migrations.insert(
        Migration(source: "browsers", title: "Local browsers", state: .complete, run: "run-1"),
    )
    g.brought.insert(Count(kind: "bookmarks", count: 412))
    g.unreadable.add("Firefox is still using your history. Close Firefox and try again.")
    g
}
