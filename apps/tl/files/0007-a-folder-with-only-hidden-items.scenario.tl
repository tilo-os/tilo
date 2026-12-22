scenario "a folder with only hidden items" {
    let f = root Files
    let session = f.sessions.insert(Session(here: "~/Projects", went: ["~"]))
    session.listings.insert(Listing(path: "~/Projects", read: true, only_hidden: true))
}
