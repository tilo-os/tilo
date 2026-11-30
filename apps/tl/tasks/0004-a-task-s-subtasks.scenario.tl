/// A launch post half written, and the subtasks it was broken into, one of them broken into its own.
scenario "a task's subtasks" -> Task {
    tasks.numbers += 5
    let mia = person("Mia")
    let launch = tasks.projects.insert(Project(name: "Website launch"))
    let copy = tasks.items.insert(
        Task(
            number: 1,
            title: "Write the launch post",
            project: launch,
            due: 2026-07-06,
            priority: .urgent,
            notes: RichText("Lead with the offline editor, then sharing."),
            assignee: mia,
        ),
    )
    // Checked off before the subtask under it was added: clearing it keeps the subtask.
    let outline = tasks.items.insert(
        Task(number: 2, title: "Outline", status: .done, done: true, parent: copy, project: launch),
    )
    tasks.items.insert(
        Task(
            number: 3,
            title: "Collect the quotes from the beta testers",
            parent: outline,
            project: launch,
        ),
    )
    tasks.items.insert(
        Task(
            number: 4,
            title: "First draft, with the quotes from the beta testers",
            parent: copy,
            project: launch,
        ),
    )
    tasks.items.insert(Task(number: 5, title: "Screenshots", parent: copy, project: launch))
    copy
}
