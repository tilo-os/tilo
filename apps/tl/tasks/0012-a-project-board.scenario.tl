/// A move a week away, on its project's board: a list per stage, the tasks in each.
scenario "a project board" -> Project {
    tasks.numbers += 8
    let flat = tasks.projects.insert(
        Project(name: "Move flat", notes: RichText("Keys on the 15th.")),
    )
    tasks.items.insert(Task(number: 1, title: "Measure the new bedroom", project: flat))
    tasks.items.insert(
        Task(number: 2, title: "Ask Mia about the sofa", project: flat, due: 2026-07-01),
    )
    tasks.items.insert(
        Task(number: 3, title: "Ring the letting agent", project: flat, due: 2026-06-29),
    )
    tasks.items.insert(
        Task(
            number: 4,
            title: "Order boxes and tape",
            project: flat,
            status: .in_progress,
            due: 2026-07-02,
            priority: .medium,
        ),
    )
    tasks.items.insert(
        Task(number: 5, title: "Pack the books", project: flat, status: .done, done: true),
    )
    tasks.items.insert(
        Task(
            number: 6,
            title: "Pack the kitchen",
            project: flat,
            status: .in_progress,
            due: 2026-07-10,
        ),
    )
    tasks.items.insert(
        Task(number: 7, title: "Book the van", project: flat, status: .todo, priority: .high),
    )
    tasks.items.insert(
        Task(
            number: 8,
            title: "Give notice to the electricity company",
            project: flat,
            status: .todo,
            due: 2026-07-04,
        ),
    )
    flat
}
