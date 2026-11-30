/// The week's log: what was finished on each day, newest first. It answers with one of them, whose
/// place is Done, so the window stands in Done with it open where it stands.
scenario "what got done this week" -> Task {
    tasks.numbers += 6
    let mia = person("Mia")
    let flat = tasks.projects.insert(Project(name: "Move flat"))
    let van = tasks.items.insert(
        Task(number: 1, title: "Book the van", project: flat, due: 2026-07-02),
    )
    let boxes = tasks.items.insert(Task(number: 2, title: "Order boxes and tape", project: flat))
    let notice = tasks.items.insert(
        Task(number: 3, title: "Give notice to the electricity company", project: flat),
    )
    let passports = tasks.items.insert(Task(number: 4, title: "Find the passports"))
    tasks.items.insert(Task(number: 5, title: "Buy oat milk and eggs", due: 2026-06-30))
    tasks.items.insert(Task(number: 6, title: "Measure the new bedroom", project: flat))
    invoke(check(passports, true), by: mia, at: 2026-06-23T12:00Z)
    invoke(check(van, true), by: mia, at: 2026-06-29T12:00Z)
    invoke(check(boxes, true), by: mia, at: 2026-06-29T15:40Z)
    invoke(check(notice, true), by: mia, at: 2026-06-30T07:15Z)
    passports
}
