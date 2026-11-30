/// Two days of a discussion: two people answering one another over what they are planning.
scenario "what people said lately" {
    let mia = person("Mia")
    let leo = person("Leo")
    let ask = invoke(
        comment(comments, RichText("Should the offsite be one day or two?")),
        by: mia,
        at: 2026-06-22T09:10Z,
    )
    invoke(
        comment(comments, RichText("Two: the travel eats a day on its own.")),
        by: leo,
        at: 2026-06-22T09:41Z,
        from: ask,
    )
    invoke(
        comment(comments, RichText("Agreed, I'll book the Thursday night.")),
        by: mia,
        at: 2026-06-23T08:05Z,
        from: ask,
    )
    let plan = invoke(
        comment(comments, RichText("Who books the room for the workshop?")),
        by: leo,
        at: 2026-06-24T16:20Z,
    )
    invoke(
        comment(comments, RichText("I can, once the dates are settled.")),
        by: mia,
        at: 2026-06-25T07:15Z,
        from: plan,
    )
}
