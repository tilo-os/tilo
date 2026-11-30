/// A thread a question started: its window, the replies in it and one replying to another.
scenario "a thread" -> Thread {
    let mia = person("Mia")
    let leo = person("Leo")
    let design = new_channel(conversations, "design")
    let ask = send(design, RichText("Can we move the account step to the end?"))
    let t = start_thread(design, ask, "Account step")
    let first = invoke(
        send(t, RichText("Sign-in first keeps sync simple, but people bounce there.")),
        by: mia,
    )
    invoke(
        send(t, RichText("Then let them in first and ask once they save something."), first),
        by: leo,
    )
    t
}
