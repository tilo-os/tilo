/// A day away from the week's tasks: while the person looking was out, a colleague and their agent
/// changed three of them, so the header counts what it holds unseen and the rows are marked.
scenario "while you were away" -> Task {
    tasks.numbers += 4
    // The person the window shows: named as one of the workspace's people, since a staged
    // workspace holds only the people its scenario names, and Bo gives one of them a task.
    let ada = person("ada")
    let bo = person("Bo")
    let scout = agent("Scout")
    let paper = Task(number: 1, title: "Sort the paper mail")
    let permit = Task(number: 2, title: "Ask the neighbours about the parking permit")
    let survey = Task(number: 3, title: "Read the survey responses", due: 2026-07-02)
    let milk = Task(number: 4, title: "Buy oat milk and eggs", due: 2026-06-30)
    paper = tasks.items.insert(paper)
    permit = tasks.items.insert(permit)
    survey = tasks.items.insert(survey)
    milk = tasks.items.insert(milk)
    invoke(assign(paper, ada), by: bo, at: 2026-06-29T16:20Z)
    invoke(schedule(survey, 2026-06-30), by: scout, at: 2026-06-29T17:05Z)
    invoke(check(milk, true), by: scout, at: 2026-06-29T17:12Z)
    survey
}
