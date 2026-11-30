/// A draft two people are reading: one comment waiting, one answered, one taken care of.
scenario "a commented draft" {
    let d = root Document
    d.title = "Launch note"
    d.body = RichText.from_markdown(
        "# Launch note\n\nWe are opening the lounge to everyone in the alpha on the first of next month. The first week is invite only, so the people who waited longest come first.\n\n## What opens\n\nThe lounge, the notes app and the shared files. Chat stays with the first group until November.\n\n## What we ask\n\nRead it once on your phone before the morning it opens.\n",
    )
    let ada = person("Ada")
    let grace = person("Grace")
    // One remark is anchored to the words it is about: its mark is in the page and its marker
    // stands in the margin beside it.
    invoke(
        comment_on(d, RichText("Say which morning, in which zone."), at: "¶2", start: 0, end: 2),
        by: grace,
        at: 2026-06-23T09:12Z,
    )
    let answered = invoke(
        comment_on(d, RichText("Is the notes app the old one or the new one?")),
        by: ada,
        at: 2026-06-23T09:20Z,
    )
    invoke(
        discussion.reply(answered, RichText("The new one: the shared notebook.")),
        by: grace,
        at: 2026-06-23T09:31Z,
    )
    let settled = invoke(
        comment_on(d, RichText("The header should say the month.")),
        by: ada,
        at: 2026-06-23T08:40Z,
    )
    invoke(discussion.resolve(settled, true), by: ada, at: 2026-06-23T08:55Z)
}
