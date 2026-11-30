/// A task page with the discussion under it: what two people said about the chairs, days apart.
scenario "a discussion on a task" -> Task {
    tasks.numbers += 1
    let ada = person("Ada")
    let bo = person("Bo")
    let t = tasks.items.insert(
        Task(
            number: 1,
            title: "Order the new office chairs",
            notes: RichText("Two for the windows, and four for the room."),
            due: 2026-07-01,
            assignee: ada,
        ),
    )
    invoke(
        discussion.comment(
            discussion.comments,
            RichText("The supplier quotes six weeks. Do we order before the summer?"),
        ),
        by: ada,
        at: 2026-06-24T09:12Z,
        from: t,
    )
    invoke(
        discussion.comment(discussion.comments, RichText("Yes. The room stays empty either way.")),
        by: bo,
        at: 2026-06-24T15:40Z,
        from: t,
    )
    invoke(
        discussion.comment(
            discussion.comments,
            RichText("Ordered, delivery the first week of August."),
        ),
        by: ada,
        at: 2026-06-25T08:03Z,
        from: t,
    )
    t
}
