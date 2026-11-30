/// A task the day went by on, with steps under it due the same day and later.
scenario "a task that is late" -> Task {
    tasks.numbers += 3
    let flat = tasks.projects.insert(Project(name: "Move flat"))
    let call = tasks.items.insert(
        Task(
            number: 1,
            title: "Call the landlord about the boiler",
            notes: RichText("Ask whether Tuesday morning works for the engineer."),
            project: flat,
            due: 2026-06-29,
            at: 2026-06-29T09:00,
            priority: .high,
        ),
    )
    tasks.items.insert(
        Task(
            number: 2,
            title: "Find the last service date",
            parent: call,
            project: flat,
            due: 2026-06-29,
        ),
    )
    tasks.items.insert(
        Task(
            number: 3,
            title: "Book the engineer's visit",
            parent: call,
            project: flat,
            due: 2026-07-02,
        ),
    )
    call
}
