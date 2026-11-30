/// The person's own card, with the question the session put to them about themselves waiting on
/// it: their name, what they are doing and how available they are, and the question as its card.
scenario "your own card, a question waiting" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(
        device.overlays,
        device.Overlays(
            here: "people",
            ask: "Show where you are to the people here?",
            ask_detail: "They see the window you are in, and its name.",
            ask_answer: "Show where I am",
            ask_open: true,
        ),
    )
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.people, device.People(rows: people_rows(), me: me_here(), showing: "self"))
}
