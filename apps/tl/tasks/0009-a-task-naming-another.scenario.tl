/// A task whose notes name another one: its page draws the task it names as a card beside it.
scenario "a task naming another" -> Task {
    tasks.numbers += 2
    let flat = tasks.projects.insert(Project(name: "Move flat"))
    let van = tasks.items.insert(
        Task(number: 1, title: "Book the van", project: flat, due: 2026-07-10, priority: .high),
    )
    tasks.items.insert(
        Task(
            number: 2,
            title: "Pack the kitchen",
            project: flat,
            notes: RichText("Put everything in ", van, " before the morning."),
        ),
    )
}
