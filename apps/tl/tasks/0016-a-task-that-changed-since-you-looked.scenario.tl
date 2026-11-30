/// A task the person looking wrote, which a colleague changed since: its page says the change is
/// unseen, and its history says who made it.
scenario "a task that changed since you looked" -> Task {
    tasks.numbers += 1
    let bo = person("Bo")
    let call = Task(
        number: 1,
        title: "Call the landlord about the boiler",
        notes: RichText("Ask whether Tuesday morning works for the engineer."),
        due: 2026-07-06,
        priority: .medium,
    )
    call = tasks.items.insert(call)
    invoke(schedule(call, 2026-06-30), by: bo, at: 2026-06-29T16:32Z)
    call
}
