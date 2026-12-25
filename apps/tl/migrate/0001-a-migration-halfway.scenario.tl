/// A Thunderbird profile being brought in, with an account still to connect, and this computer's home
/// folders reviewed with the documents and pictures chosen.
scenario "a migration halfway" -> Migration {
    let m = root Migrations
    let home = m.migrations.insert(
        Migration(
            source: "home",
            title: "Home folders on this computer",
            device: "5b0e9c41d2a7f3e8",
            handle: "/home/sam",
        ),
    )
    home.items.insert(
        Item(
            key: "Documents",
            kind: "folder",
            title: "Documents",
            count: 1284,
            counts: "files",
            chosen: true,
        ),
    )
    home.items.insert(
        Item(
            key: "Pictures",
            kind: "folder",
            title: "Pictures",
            count: 9312,
            counts: "files",
            chosen: true,
        ),
    )
    home.items.insert(
        Item(
            key: "Downloads",
            kind: "folder",
            title: "Downloads",
            count: 407,
            counts: "files",
            note: "Installers and archives, most of them older than a year",
        ),
    )
    home.items.insert(
        Item(key: "Music", kind: "folder", title: "Music", count: 2210, counts: "files"),
    )
    home.items.insert(
        Item(
            key: "Videos",
            kind: "folder",
            title: "Videos",
            count: 38,
            counts: "files",
            chosen: true,
        ),
    )
    let tb = m.migrations.insert(
        Migration(
            source: "thunderbird",
            title: "Thunderbird profile Personal",
            device: "5b0e9c41d2a7f3e8",
            handle: "default-release",
            state: .running,
            run: "run-2",
            run_title: "Mail, contacts and calendars",
            already_there: 14,
        ),
    )
    tb.items.insert(
        Item(
            key: "sam@rivera.example",
            kind: "account",
            title: "Connect sam@rivera.example and sync mail from its server",
            chosen: true,
        ),
    )
    tb.items.insert(
        Item(
            key: "contacts/Personal Address Book",
            kind: "contacts",
            title: "Personal Address Book",
            count: 120,
            counts: "contacts",
            chosen: true,
        ),
    )
    tb.items.insert(
        Item(
            key: "contacts/Collected Addresses",
            kind: "contacts",
            title: "Collected Addresses",
            count: 1873,
            counts: "contacts",
            note: "Everyone you ever wrote to, gathered by Thunderbird",
        ),
    )
    tb.items.insert(
        Item(
            key: "calendar/Home",
            kind: "calendar",
            title: "Home",
            count: 312,
            counts: "events",
            chosen: true,
        ),
    )
    tb.unreadable.add("Close Thunderbird to read the Work address book.")
    tb.brought.insert(Count(kind: "contacts", count: 120))
    tb.brought.insert(Count(kind: "events", count: 312))
    let earlier = tb.runs.insert(Run(run: "run-1", title: "Contacts"))
    earlier.keys.add("contacts/Personal Address Book")
    let now = tb.runs.insert(Run(run: "run-2", title: "Mail, contacts and calendars"))
    now.keys.add("calendar/Home")
    tb
}
