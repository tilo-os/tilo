scenario "a grid of files" {
    let folder = "~/Workshop"
    let f = root Files
    let session = f.sessions.insert(Session(here: folder, grid: true, went: ["~"]))
    let listing = session.listings.insert(Listing(path: folder, read: true))
    listing.entries.insert(
        Entry(name: "Originals", path: "{folder}/Originals", folder: true, modified: now),
    )
    for name in [
        "Draft.pdf",
        "Budget for the November field workshop.csv",
        "WorkshopDirections2026.txt",
        "Recording.wav",
        "Trail map.jpg",
        "Interview.mp4",
        "Handouts.zip",
    ] {
        listing.entries.insert(
            Entry(
                name: name,
                path: "{folder}/{name}",
                size: if name == "Recording.wav" { 1956000 } else { 46000 },
                modified: now,
            ),
        )
    }
}
