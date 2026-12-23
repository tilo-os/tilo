/// A busy notebook with several projects, an archived pin and more tags than
/// a phone can show beside its tree.
scenario "a field notebook" {
    let coast = invoke(new_note(notebook, "North coast survey", "Access by the footbridge."))
    invoke(pin(coast, true))
    invoke(tag(coast, "fieldwork"))
    invoke(tag(coast, "maps"))
    let tide = invoke(
        new_note(
            notebook,
            "Tide tables and landing times for the outer islands",
            "Leave before dawn.",
            parent: .some(coast),
        ),
    )
    invoke(tag(tide, "crossings"))
    let gear = invoke(
        new_note(notebook, "Packing list", "Tripod and dry bags.", parent: .some(coast)),
    )
    invoke(tag(gear, "equipment"))
    let hill = invoke(new_note(notebook, "Winter bird count", "Meet at the old mill."))
    invoke(tag(hill, "winter"))
    let kit = invoke(
        new_note(notebook, "Packing list", "Thermos and binoculars.", parent: .some(hill)),
    )
    invoke(tag(kit, "equipment"))
    let old = invoke(new_note(notebook, "Last year's route", "The south gate is closed now."))
    invoke(pin(old, true))
    invoke(archive(old, true))
    invoke(tag(old, "previous seasons"))
}
