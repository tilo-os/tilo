/// A task made from another, which was made from a third: its page names the one it was made from
/// and draws the task made from it as a card.
scenario "a task made from another" -> Task {
    tasks.numbers += 3
    let flat = tasks.projects.insert(Project(name: "Move flat"))
    let van = tasks.items.insert(
        Task(number: 1, title: "Book the van", project: flat, due: 2026-07-10, priority: .high),
    )
    let pack = invoke(
        tasks.items.insert(
            Task(
                number: 2,
                title: "Pack the kitchen",
                project: flat,
                due: 2026-07-08,
                priority: .high,
            ),
        ),
        from: van,
    )
    invoke(
        tasks.items.insert(
            Task(number: 3, title: "Load the boxes by the API", project: flat, due: 2026-07-09),
        ),
        from: pack,
    )
    pack
}
