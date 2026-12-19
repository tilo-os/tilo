scenario "a source preview" {
    let f = root Files
    let folder = "~/Field guide"
    let path = "{folder}/survey.toml"
    let s = f.sessions.insert(
        Session(
            here: folder,
            selected: path,
            chosen: [path],
            previewed: path,
            words: "[station]\nname = \"North inlet\"\nactive = true\n\n[tide]\nunit = \"m\"\ndepth = 1.68\ninterval = 30\n\n[sensor]\nmodel = \"S3\"\nchannel = 2",
        ),
    )
    let listing = s.listings.insert(Listing(path: folder, read: true))
    listing.entries.insert(Entry(name: "survey.toml", path: path, size: 114, modified: now))
    listing.entries.insert(
        Entry(name: "Notes.txt", path: "{folder}/Notes.txt", size: 364, modified: now),
    )
}
