/// This computer's browsers brought in, and the accounts their profiles were signed in to
/// offered to connect.
scenario "browsers signed in to accounts" -> Migration {
    let m = root Migrations
    let g = m.migrations.insert(
        Migration(
            source: "browsers",
            title: "Local browsers",
            device: "5b0e9c41d2a7f3e8",
            handle: "/home/sam",
            state: .complete,
            run: "run-1",
            run_title: "Bring 412 bookmarks, 12 passwords and the sign-ins to 38 sites",
        ),
    )
    g.items.insert(
        Item(
            key: "firefox/default-release",
            kind: "browser-profile",
            title: "Firefox · default-release",
            count: 462,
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
            key: "firefox/default-release/passwords",
            kind: "passwords",
            title: "Firefox · default-release passwords",
            count: 12,
            counts: "passwords",
            within: "firefox/default-release",
            chosen: true,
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
            chosen: true,
        ),
    )
    g.items.insert(
        Item(
            key: "firefox/default-release/account/google",
            kind: "account-to-connect",
            title: "Google",
            within: "firefox/default-release",
            note: "sam.rivera@gmail.com",
        ),
    )
    g.items.insert(
        Item(
            key: "firefox/default-release/account/microsoft",
            kind: "account-to-connect",
            title: "Microsoft",
            within: "firefox/default-release",
        ),
    )
    g.items.insert(
        Item(
            key: "firefox/default-release/account/spotify",
            kind: "account-to-connect",
            title: "Spotify",
            within: "firefox/default-release",
        ),
    )
    g.items.insert(
        Item(
            key: "firefox/default-release/account/discord",
            kind: "account-to-connect",
            title: "Discord",
            within: "firefox/default-release",
        ),
    )
    // Another profile suggests the same mailbox and app.
    g.items.insert(Item(key: "chromium/Default", kind: "browser-profile", title: "Chromium"))
    g.items.insert(
        Item(
            key: "chromium/Default/account/google",
            kind: "account-to-connect",
            title: "Google",
            within: "chromium/Default",
            note: "sam.rivera@gmail.com",
        ),
    )
    g.items.insert(
        Item(
            key: "chromium/Default/account/discord",
            kind: "account-to-connect",
            title: "Discord",
            within: "chromium/Default",
        ),
    )
    g.brought.insert(Count(kind: "bookmarks", count: 412))
    g.brought.insert(Count(kind: "passwords", count: 12))
    g.brought.insert(Count(kind: "sign-ins", count: 38))
    g
}
