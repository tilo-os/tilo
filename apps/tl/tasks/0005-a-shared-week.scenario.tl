/// A week a person, a colleague and their agent share: who holds what, and what each did to it.
scenario "a shared week" -> Task {
    tasks.numbers += 4
    let mia = person("Mia")
    let scout = agent("Scout")
    let launch = tasks.projects.insert(Project(name: "Website launch"))
    let copy = tasks.items.insert(
        Task(
            number: 1,
            title: "Write the launch post",
            project: launch,
            due: 2026-07-06,
            assignee: mia,
        ),
    )
    let quotes = tasks.items.insert(
        Task(
            number: 2,
            title: "Collect the quotes from the beta testers",
            parent: copy,
            project: launch,
            assignee: scout,
        ),
    )
    tasks.items.insert(
        Task(
            number: 3,
            title: "Check the pricing page on phones",
            project: launch,
            due: 2026-07-08,
            assignee: invoker,
        ),
    )
    tasks.items.insert(Task(number: 4, title: "Book the van", due: 2026-07-10, assignee: mia))
    invoke(add_subtask(copy, "Ask three customers for a quote"), by: scout)
    invoke(check(quotes, true), by: mia)
    copy
}
