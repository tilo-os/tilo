scenario "a busy week" -> Task {
    // Who the launch post is given to: a real workspace holds its own people and takes no other,
    // so the seed gives the post to one of them — a colleague where there is one, the person
    // running the seed otherwise — and never to an agent, whose assignment would start its work.
    // A staged window knows no people of the workspace, so Mia is one of its own, as she reads.
    let mia = if workspace.members.people.is_empty() {
        person("Mia")
    } else {
        workspace.members.people.find(p -> p.kind() == .person and p != invoker) ?? invoker
    }
    let flat = invoke(
        new_project(tasks, notes: RichText("Keys on the 15th. The van is booked for the morning.")),
    )
    invoke(rename(flat, "Move flat"))
    let launch = invoke(new_project(tasks))
    invoke(rename(launch, "Website launch"))
    invoke(new_task(tasks, title: "Take the bins out", status: .some(.done)))
    let milk = invoke(new_task(tasks, title: "Buy oat milk and eggs", due: 2026-06-30))
    let fridge = invoke(
        new_task(
            tasks,
            title: "Check what is in the fridge",
            due: 2026-06-30,
            status: .some(.done),
        ),
    )
    invoke(move_to(fridge, milk, .none))
    // What no one has sorted yet: no project, no day.
    invoke(new_task(tasks, title: "Sort the paper mail"))
    let call = invoke(
        new_task(
            tasks,
            title: "Call the landlord about the boiler",
            due: 2026-06-30,
            at: 2026-06-30T09:00,
            notes: RichText("Ask whether Tuesday morning works for the engineer."),
        ),
    )
    invoke(set_priority_high(call))
    let service = invoke(new_task(tasks, title: "Find the last service date", due: 2026-06-30))
    invoke(move_to(service, call, .none))
    let email = invoke(new_task(tasks, title: "Look through the email folder", due: 2026-06-30))
    invoke(move_to(email, service, .none))
    let tuesday = invoke(
        new_task(tasks, title: "Ask whether Tuesday morning works", due: 2026-06-30),
    )
    invoke(move_to(tuesday, call, .none))
    invoke(new_task(tasks, title: "Book a haircut", due: 2026-06-29))
    invoke(new_task(tasks, title: "Reply to Mia about Sunday lunch", due: 2026-07-01))
    invoke(new_task(tasks, p: flat, title: "Order boxes and tape", due: 2026-07-02))
    let notice = invoke(
        new_task(tasks, p: flat, title: "Give notice to the electricity company", due: 2026-07-04),
    )
    invoke(set_priority_medium(notice))
    invoke(new_task(tasks, p: flat, title: "Measure the new bedroom"))
    invoke(new_task(tasks, p: flat, title: "Pack the books", status: .some(.done)))
    let copy = invoke(
        new_task(
            tasks,
            p: launch,
            title: "Write the launch post",
            due: 2026-07-06,
            assignee: mia,
            notes: RichText("Lead with the offline editor, then sharing."),
        ),
    )
    invoke(set_priority_urgent(copy))
    let outline = invoke(new_task(tasks, p: launch, title: "Outline"))
    let quotes = invoke(new_task(tasks, p: launch, title: "Collect the beta quotes"))
    invoke(move_to(quotes, outline, .none))
    // Checked off with the step under it still open: clearing it keeps the step.
    invoke(set_status_many([outline], .done))
    let draft = invoke(new_task(tasks, p: launch, title: "First draft"))
    invoke(move_to(draft, copy, .none))
    let shots = invoke(new_task(tasks, p: launch, title: "Screenshots"))
    invoke(move_to(shots, copy, .none))
    invoke(new_task(tasks, p: launch, title: "Check the pricing page on phones", due: 2026-07-08))
    invoke(new_task(tasks, p: launch, title: "Set up the redirects", status: .some(.done)))
    call
}
