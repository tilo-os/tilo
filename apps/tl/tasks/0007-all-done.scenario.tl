/// A week everyone has finished: it answers with one of them, whose place is Done.
scenario "all done" -> Task {
    tasks.numbers += 3
    let passports = tasks.items.insert(
        Task(number: 1, title: "Passports", status: .done, done: true),
    )
    tasks.items.insert(Task(number: 2, title: "Chargers", status: .done, done: true))
    tasks.items.insert(Task(number: 3, title: "Sun cream", status: .done, done: true))
    passports
}
