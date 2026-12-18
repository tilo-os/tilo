scenario "a table preview" {
    let f = root Files
    let folder = "~/Field guide"
    let path = "{folder}/North inlet.csv"
    let sample = TableSample(
        columns: 3,
        rows: 4,
        cells: [
            SampleCell(address: "A1", text: "Time"),
            SampleCell(address: "B1", text: "Depth (m)"),
            SampleCell(address: "C1", text: "Location"),
            SampleCell(address: "A2", text: "10:00"),
            SampleCell(address: "B2", text: "1.24"),
            SampleCell(address: "C2", text: "Pier, east"),
            SampleCell(address: "A3", text: "11:00"),
            SampleCell(address: "B3", text: "1.68"),
            SampleCell(address: "C3", text: "Marsh"),
            SampleCell(address: "A4", text: "12:00"),
            SampleCell(address: "B4", text: "1.96"),
            SampleCell(address: "C4", text: "Sea wall"),
        ],
    )
    let s = f.sessions.insert(
        Session(
            here: folder,
            selected: path,
            chosen: [path],
            previewed: path,
            table: .some(sample),
        ),
    )
    let listing = s.listings.insert(Listing(path: folder, read: true))
    listing.entries.insert(Entry(name: "North inlet.csv", path: path, size: 28065, modified: now))
    listing.entries.insert(
        Entry(name: "Tides.txt", path: "{folder}/Tides.txt", size: 1482, modified: now),
    )
}
