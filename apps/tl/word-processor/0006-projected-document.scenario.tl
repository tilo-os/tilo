/// A document with active .docx and .odt file projections.
scenario "a projected document" -> Document {
    let d = root Document
    d.title = "Quarterly Plan"
    d.body = RichText.from_markdown(
        "# Quarterly Plan\n\nLive edits in Writer stay in sync with both **Quarterly Plan.docx** and **Quarterly Plan.odt**.",
    )
    d.projections.insert(
        Projection(
            path: "Reports/Quarterly Plan.docx",
            format: "docx",
            auto_sync: true,
            state: "synced",
        ),
    )
    d.projections.insert(
        Projection(
            path: "Reports/Quarterly Plan.odt",
            format: "odt",
            auto_sync: true,
            state: "pulled",
            detail: "Imported external edits from Reports/Quarterly Plan.odt",
        ),
    )
    d
}
