/// The notebook whose open note says its sections: the tree of notes, and under it the outline
/// of the note open beside them.
scenario "the notebook and a note's outline" -> Notebook {
    notebook.notes.insert(
        Note(
            title: "Autumn plan",
            body: RichText.from_markdown(
                "## Ship the editor\n\nOffline first, then sharing.\n\n## Grow the garden\n\nTomatoes along the south wall.",
            ),
        ),
    )
    notebook
}
