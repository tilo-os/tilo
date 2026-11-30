/// A task added but not yet named: its row is the field its title is typed in.
scenario "a task being named" {
    tasks.numbers += 2
    tasks.items.insert(Task(number: 1, title: "Book the van", due: 2026-07-10))
    tasks.items.insert(Task(number: 2, title: ""))
}
