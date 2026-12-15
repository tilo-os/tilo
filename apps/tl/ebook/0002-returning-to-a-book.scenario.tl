/// Three books added in the same day. The last one read is neither the first
/// alphabetically nor the most recently imported.
scenario "returning to a book" {
    let lib = root Library
    let sea = lib.books.insert(
        Book(
            title: "The Winter Sea",
            author: "Sofia Ahn",
            subject: "",
            source: "winter",
            added: 2026-03-10,
            imported_at: .some(2026-03-10T09:30),
        ),
    )
    sea.chapters.insert(
        Chapter(title: "The pier", body: RichText("The ferry arrived before dawn."), book: sea),
    )
    sea.chapters.insert(
        Chapter(title: "Snow", body: RichText("Snow fell on the quiet water."), book: sea),
    )
    sea.progress.insert(
        Progress(
            who: invoker,
            chapter: 0,
            block: 0,
            page: 0,
            pages: 1,
            place: 0.0,
            at: 2026-03-10,
            last_read: .some(2026-03-10T17:15),
        ),
    )
    let atlas = lib.books.insert(
        Book(
            title: "An Atlas of the Night Sky",
            author: "Clare Vega",
            subject: "",
            source: "stars",
            added: 2026-03-10,
            imported_at: .some(2026-03-10T11:30),
        ),
    )
    atlas.chapters.insert(
        Chapter(title: "Polaris", body: RichText("Find the North Star."), book: atlas),
    )
    atlas.progress.insert(
        Progress(
            who: invoker,
            chapter: 0,
            block: 0,
            page: 0,
            pages: 1,
            place: 0.0,
            at: 2026-03-10,
            last_read: .some(2026-03-10T12:15),
            finished: true,
        ),
    )
    let hills = lib.books.insert(
        Book(
            title: "Hills of Home",
            author: "Jon Bell",
            subject: "",
            source: "hills",
            added: 2026-03-10,
            imported_at: .some(2026-03-10T18:00),
        ),
    )
    hills.chapters.insert(
        Chapter(title: "Home", body: RichText("We took the hill road."), book: hills),
    )
    let club = lib.collections.insert(BookCollection(name: "Book club"))
    invoke(set_membership(sea, club, true))
    invoke(set_membership(atlas, club, true))
    invoke(rename_collection(club, "Winter reading"))
    invoke(set_membership(atlas, club, false))
    invoke(collect_book(hills, "Weekend reads"))
}
