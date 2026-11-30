/// One task on its own, open: the page a person reads of it, its step beside it.
scenario "a task" -> Task {
    let website = calendar.projects.insert(Project(name: "Website", color: .amber))
    let t = calendar.tasks.insert(
        Task(
            title: "Draft the release notes",
            due: .some(Date("2026-06-30")),
            priority: .high,
            project: .some(website),
        ),
    )
    calendar.tasks.insert(Task(title: "Book the room", project: .some(website), parent: .some(t)))
    t
}
