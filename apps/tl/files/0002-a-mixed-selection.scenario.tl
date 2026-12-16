scenario "a mixed selection" {
    let folder = "~/Photos"
    let first = "South beach at the last low tide before sunrise in November.jpg"
    let second = "Reeds.jpg"
    let f = root Files
    let session = f.sessions.insert(
        Session(
            here: folder,
            went: ["~"],
            chosen: ["{folder}/{first}", "{folder}/{second}"],
            selected: "{folder}/{second}",
            carrying: ["~/Desktop/Sunset.jpg"],
        ),
    )
    let listing = session.listings.insert(Listing(path: folder, read: true))
    listing.entries.insert(
        Entry(name: "Originals", path: "{folder}/Originals", folder: true, modified: now),
    )
    for name in [first, second, "Thumbnails.zip"] {
        listing.entries.insert(
            Entry(
                name: name,
                path: "{folder}/{name}",
                size: if name == first { 18760000 } else { 63055 },
                modified: now,
            ),
        )
    }
}
