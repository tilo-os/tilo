scenario "an empty destination" {
    let f = root Files
    let session = f.sessions.insert(
        Session(here: "~/Archive", went: ["~"], carrying: ["~/Beach.jpg"]),
    )
    session.listings.insert(Listing(path: "~/Archive", read: true))
}
