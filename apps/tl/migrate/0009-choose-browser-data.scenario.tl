scenario "Choose browser data" -> Migration {
    let m = root Migrations
    let g = m.migrations.insert(
        Migration(
            source: "browsers",
            title: "Local browsers",
            device: "5b0e9c41d2a7f3e8",
            handle: "/home/sam",
            state: .reviewed,
        ),
    )
    g.items.insert(
        Item(
            key: "firefox/default-release",
            kind: "browser-profile",
            title: "Firefox · default-release",
            count: 669,
            counts: "things",
            chosen: true,
        ),
    )
    g.items.insert(
        Item(
            key: "firefox/default-release/bookmarks",
            kind: "bookmarks",
            title: "Firefox · default-release bookmarks",
            count: 412,
            counts: "bookmarks",
            within: "firefox/default-release",
            chosen: true,
        ),
    )
    g.items.insert(
        Item(
            key: "firefox/default-release/history",
            kind: "history",
            title: "Firefox · default-release history",
            count: 207,
            counts: "history",
            within: "firefox/default-release",
        ),
    )
    g.items.insert(
        Item(
            key: "firefox/default-release/passwords",
            kind: "passwords",
            title: "Firefox · default-release passwords",
            count: 12,
            counts: "passwords",
            within: "firefox/default-release",
        ),
    )
    g.items.insert(
        Item(
            key: "firefox/default-release/sign-ins",
            kind: "sign-ins",
            title: "Firefox · default-release sign-ins",
            count: 38,
            counts: "sites",
            within: "firefox/default-release",
        ),
    )
    g
}
