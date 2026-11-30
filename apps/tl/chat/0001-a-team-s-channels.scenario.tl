/// A team's chat two mornings in: categories of channels, a busy channel with replies and a
/// thread, its last messages the next day.
scenario "a team's channels" -> TextChannel {
    let mia = person("Mia")
    let leo = person("Leo")
    let ada = person("Ada")
    let general = invoke(new_channel(conversations, "general", topic: "Anything, really"))
    invoke(new_channel(conversations, "random"))
    let team = invoke(new_category(conversations, "Team"))
    let design = invoke(
        new_channel(conversations, "design", topic: "Reviews and critique", category: .some(team)),
    )
    invoke(new_channel(conversations, "release", category: .some(team)))
    invoke(new_channel(conversations, "planning", category: .some(team)))
    invoke(new_voice_channel(conversations, "Standup", category: .some(team)))
    let social = invoke(new_category(conversations, "Social"))
    invoke(new_channel(conversations, "weekend", category: .some(social)))
    invoke(new_channel(conversations, "books", category: .some(social)))
    invoke(new_voice_channel(conversations, "Lounge"))
    // The conversation with yourself: your notes, which the sidebar labels as yours. Your own
    // steps come first: in a workspace a seed does only what you do, and stops at the first
    // step taken as someone else.
    let notes = invoke(message_person(conversations, invoker))
    invoke(send(notes, RichText("Ask Leo about the walk on Saturday.")))
    invoke(
        send(design, RichText("The new onboarding build is on the test machines.")),
        by: mia,
        at: 2026-06-29T07:02Z,
    )
    let launch = invoke(
        send(design, RichText("First launch is down to a second and a half on the old ThinkPad.")),
        by: mia,
        at: 2026-06-29T07:03Z,
    )
    invoke(react(launch, "🎉"), by: leo, at: 2026-06-29T07:05Z)
    invoke(react(launch, "🎉"), by: ada, at: 2026-06-29T07:06Z)
    invoke(react(launch, "🚀"), by: ada, at: 2026-06-29T07:06Z)
    invoke(pin(launch), by: ada, at: 2026-06-29T07:06Z)
    invoke(react(launch, "👍"), by: mia, at: 2026-06-29T07:07Z)
    let ask = invoke(
        send(design, RichText("Can we move the account step to the end?")),
        by: leo,
        at: 2026-06-29T07:20Z,
    )
    let t = invoke(start_thread(design, ask, "Account step"), by: ada, at: 2026-06-29T07:31Z)
    invoke(
        send(t, RichText("Sign-in first keeps sync simple, but people bounce there.")),
        by: ada,
        at: 2026-06-29T07:31Z,
    )
    invoke(
        send(t, RichText("Then let them in first and ask once they save something.")),
        by: leo,
        at: 2026-06-29T07:40Z,
    )
    invoke(
        send(design, RichText("Agreed. I'll update the flow this afternoon."), ask),
        by: leo,
        at: 2026-06-29T07:44Z,
    )
    invoke(
        send(design, RichText("Shots of the new sidebar are in the review folder.")),
        by: ada,
        at: 2026-06-30T08:10Z,
    )
    invoke(
        send(design, RichText("The spacing above the categories looks right now.")),
        by: mia,
        at: 2026-06-30T08:12Z,
    )
    invoke(
        send(general, RichText("Coffee machine on the third floor is fixed.")),
        by: leo,
        at: 2026-06-29T08:30Z,
    )
    design
}
