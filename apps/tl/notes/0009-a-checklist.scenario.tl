/// A project note with nested tasks and a code sample that looks like another task.
scenario "a checklist" -> Note {
    notebook.notes.insert(
        Note(
            title: "Before the field trip",
            pinned: true,
            body: RichText.from_markdown(
                "Meet at the north gate at 7:30.\n\n- [x] Pick up the keys\n- [ ] Pack the recorder\n  - [x] Charge the batteries\n  - [ ] Check the memory card\n\n## Sample entry\n\n```\n- [ ] Name of recording\n```",
            ),
        ),
    )
}
