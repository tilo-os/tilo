scenario "A profile from an old drive" -> Migration {
    let m = root Migrations
    let g = m.migrations.insert(
        Migration(
            source: "disk",
            title: "Import from a drive",
            device: "local",
            handle: "/media/Windows/Users/Sam",
            state: .complete,
            run: "run-1",
        ),
    )
    g.brought.insert(Count(kind: "files", count: 1840))
    g.brought.insert(Count(kind: "pages of history", count: 207))
    g.brought.insert(Count(kind: "passwords", count: 52))
    g
}
