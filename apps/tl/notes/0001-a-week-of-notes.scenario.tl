/// A notebook a week into a project: two branches of notes, one of them three deep, a few of
/// them pinned.
scenario "a week of notes" {
    let plan = invoke(new_note(notebook, "Q3 plan", "Ship the offline editor, then sharing."))
    invoke(pin(plan, true))
    invoke(tag(plan, "planning"))
    let standups = invoke(
        new_note(notebook, "Standups", "Ten minutes, every morning.", parent: .some(plan)),
    )
    invoke(new_note(notebook, "Monday", "Ada is on the sync bug.", parent: .some(standups)))
    invoke(
        new_note(notebook, "Tuesday", "The importer handles tables now.", parent: .some(standups)),
    )
    invoke(new_note(notebook, "Interviews", "Two rounds, a pairing each.", parent: .some(plan)))
    let home = invoke(new_note(notebook, "Home", "What the flat needs, and what we cook in it."))
    invoke(new_note(notebook, "Groceries", "Oat milk, eggs, two lemons.", parent: .some(home)))
    let soup = invoke(
        new_note(
            notebook,
            "Lentil soup",
            "Onion, carrot, red lentils, cumin, lemon at the end.",
            parent: .some(home),
        ),
    )
    invoke(pin(soup, true))
}
