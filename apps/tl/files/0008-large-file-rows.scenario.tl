scenario "large file rows" {
    let f = root Files
    let folder = "~/Survey"
    let picked = "{folder}/Field notes.md"
    let s = f.sessions.insert(
        Session(here: folder, selected: picked, chosen: [picked], went: ["~"]),
    )
    let listing = s.listings.insert(Listing(path: folder, read: true))
    listing.entries.insert(
        Entry(name: "Originals.2026", path: "{folder}/Originals.2026", folder: true, modified: now),
    )
    for name in [
        "Estuary report.pdf",
        "Field notes.md",
        "North inlet observations from the November survey.csv",
        "Recording.wav",
        "Reeds.jpg",
        "Survey materials.zip",
    ] {
        listing.entries.insert(
            Entry(name: name, path: "{folder}/{name}", size: 23400, modified: now),
        )
    }
    zoom_in(f)
}
