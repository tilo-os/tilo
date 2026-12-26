scenario "Review a drive" -> Migration {
    let m = root Migrations
    let home = "/run/media/sam/Windows/Users/Sam"
    drives.device = "local"
    drives.homes.insert(DiskHome(person: "Sam", location: "Windows", path: home))
    let g = m.migrations.insert(
        Migration(
            source: "disk",
            title: "Sam on Windows",
            device: "local",
            handle: home,
            state: .reviewed,
        ),
    )
    g.items.insert(
        Item(
            key: "{home}/Documents",
            kind: "folder",
            title: "Documents",
            count: 420,
            counts: "files, 312 MB",
            chosen: true,
        ),
    )
    g.items.insert(
        Item(
            key: "{home}/Pictures",
            kind: "folder",
            title: "Pictures",
            count: 1420,
            counts: "files, 4.2 GB",
            chosen: true,
        ),
    )
    g.items.insert(
        Item(
            key: "{home}/Documents/Outlook Files",
            kind: "folder",
            title: "Outlook archives",
            count: 2,
            counts: "files, 940 MB",
        ),
    )
    g.items.insert(Item(key: "browsers:firefox", kind: "browser-profile", title: "Firefox"))
    g.items.insert(
        Item(
            key: "browsers:firefox/bookmarks",
            kind: "bookmarks",
            title: "Bookmarks",
            within: "browsers:firefox",
            count: 412,
        ),
    )
    g.items.insert(
        Item(
            key: "browsers:firefox/sign-ins",
            kind: "sign-ins",
            title: "Website sign-ins",
            within: "browsers:firefox",
            count: 38,
        ),
    )
    g
}
