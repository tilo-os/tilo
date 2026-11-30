/// A page brought over from another service, open: the line under its title says where it came
/// from and whose words it is, before the facts of this notebook.
scenario "a page from another service" -> Note {
    notebook.notes.insert(
        Note(
            title: "Q3 plan",
            body: RichText("Ship the offline editor, then sharing."),
            by: "Ada",
            service: "Outline",
            page: "https://outline.example/doc/q3-plan",
            created: "2025-08-01T10:00:00Z",
            updated: "2025-09-01T10:00:00Z",
        ),
    )
}
