/// A note for a Thursday.
scenario "a note" -> Note {
    let n = root Note
    n.body = RichText(
        "Notes for Thursday\n\nPick up the printed tickets before noon. Ask Maria whether the studio is free on the 14th, and send Tomas the revised floor plan.\n\nIdeas for the launch talk: start with the two-minute demo, keep the slides to a handful of images, and finish on the question the audience keeps asking.",
    )
    n
}
