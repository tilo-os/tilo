scenario "a folder with a selection" {
    let folder = "~/Field guide"
    let path = "{folder}/Field notes.txt"
    let f = root Files
    let session = f.sessions.insert(
        Session(
            here: folder,
            selected: path,
            chosen: [path],
            previewed: path,
            words: "Where the tide turns\n\nAt first light the path follows the old sea wall. The water recedes slowly here, leaving a mosaic of shallow pools and narrow channels between the islands of grass.",
        ),
    )
    let listing = session.listings.insert(Listing(path: folder, read: true))
    for name in ["Field notes.txt", "North inlet.csv", "Marsh at dawn.wav", "Print proof.pdf"] {
        listing.entries.insert(
            Entry(
                name: name,
                path: "{folder}/{name}",
                size: if name == "Field notes.txt" {
                    1840
                } else if name == "North inlet.csv" {
                    28065
                } else if name == "Marsh at dawn.wav" { 13842000 } else { 742118 },
                modified: now,
            ),
        )
    }
}
