scenario "a message made from another" -> TextChannel {
    let design = new_channel(conversations, "design")
    let ask = send(design, RichText("Can we move the account step to the end?"))
    invoke(
        send(design, RichText("Then let them in first and ask once they save something.")),
        from: ask,
    )
    design
}
