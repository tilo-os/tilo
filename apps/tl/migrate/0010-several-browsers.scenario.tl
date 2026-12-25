scenario "Several browsers" -> Migration {
    let m = root Migrations
    let g = m.migrations.insert(
        Migration(source: "browsers", title: "Local browsers", state: .reviewed),
    )
    for profile in ["Firefox", "Chromium"] {
        g.items.insert(Item(key: profile, kind: "browser-profile", title: profile, chosen: true))
        g.items.insert(
            Item(
                key: "{profile}/bookmarks",
                kind: "bookmarks",
                title: "Bookmarks",
                within: profile,
                chosen: true,
                count: 134,
            ),
        )
        g.items.insert(
            Item(
                key: "{profile}/history",
                kind: "history",
                title: "History",
                within: profile,
                chosen: profile == "Firefox",
                count: 503,
            ),
        )
        g.items.insert(
            Item(
                key: "{profile}/passwords",
                kind: "passwords",
                title: "Passwords",
                within: profile,
                count: 16,
            ),
        )
        g.items.insert(
            Item(
                key: "{profile}/sign-ins",
                kind: "sign-ins",
                title: "Sign-ins",
                within: profile,
                count: 12,
            ),
        )
    }
    g
}
