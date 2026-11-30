/// What an agent suggested about a task, before anyone decided it: its page says what the change
/// would be and who suggested it, and its row carries the same in a line. Nothing has changed yet.
scenario "an agent's suggestion" -> Task {
    tasks.numbers += 1
    let scout = agent("Scout")
    let flat = tasks.projects.insert(Project(name: "Move flat"))
    let van = tasks.items.insert(Task(number: 1, title: "Book the van", project: flat))
    invoke(suggest schedule(van, due: 2026-07-10), by: scout)
    van
}
