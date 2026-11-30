/// A reply, with the thread it stands in under what it answers: what was asked, who answered and
/// when.
scenario "a reply to a comment" -> Comment {
    let mia = person("Mia")
    let leo = person("Leo")
    let ask = invoke(
        comment(comments, RichText("Do we renew the studio lease this year?")),
        by: mia,
        at: 2026-06-24T10:02Z,
    )
    invoke(
        comment(comments, RichText("Ask the neighbours what they pay first.")),
        by: leo,
        at: 2026-06-24T11:45Z,
        from: ask,
    )
}
