/// Today: what is due, what went by, and what is done with it.
scenario "today" -> Task {
    tasks.numbers += 6
    let flat = tasks.projects.insert(Project(name: "Move flat"))
    tasks.items.insert(Task(number: 1, title: "Buy oat milk and eggs", due: 2026-06-30))
    let call = tasks.items.insert(
        Task(
            number: 2,
            title: "Call the landlord about the boiler",
            due: 2026-06-30,
            at: 2026-06-30T09:00,
            priority: .high,
        ),
    )
    tasks.items.insert(Task(number: 3, title: "Book a haircut", due: 2026-06-29))
    tasks.items.insert(Task(number: 4, title: "Pack the kitchen", project: flat, due: 2026-06-30))
    tasks.items.insert(
        Task(number: 5, title: "Order boxes and tape", project: flat, due: 2026-07-02),
    )
    // Mine, with no day of its own: it stands in my Today because it is mine.
    tasks.items.insert(Task(number: 6, title: "Sort the paper mail", assignee: invoker))
    call
}
