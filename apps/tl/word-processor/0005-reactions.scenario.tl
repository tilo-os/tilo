/// A document people reacted to, as the bar's pills show.
scenario "reactions" {
    let d = root Document
    d.title = "Thank you"
    d.body = RichText.from_markdown(
        "# Thank you\n\nFor a year of patient reports, careful screenshots and the two of you who rebuilt the importer on a weekend. The lounge stands because you kept telling us what broke.\n",
    )
    let ada = person("Ada")
    let grace = person("Grace")
    let leo = person("Leo")
    invoke(react(d, "🎉"), by: ada, at: 2026-06-22T10:00Z)
    invoke(react(d, "🎉"), by: grace, at: 2026-06-22T10:04Z)
    invoke(react(d, "🎉"), by: leo, at: 2026-06-22T10:09Z)
    invoke(react(d, "❤️"), by: grace, at: 2026-06-22T10:05Z)
}
