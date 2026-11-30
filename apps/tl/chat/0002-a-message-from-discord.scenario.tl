/// A message made from another: the one it was made from draws the made message as a card, as
/// picking the message a menu's Make is open on makes it.
/// A conversation a bridge carries, with a message from outside it: its author as that place
/// shows them, and a custom emoji carried in their words.
scenario "a message from Discord" -> TextChannel {
    let mia = person("Mia")
    let design = invoke(new_channel(conversations, "design"))
    invoke(bridge(design, "Discord", outside_id: "456"), by: mia)
    invoke(
        relay(
            design,
            RichText("Look at this :party:!"),
            by: "Ada (Discord)",
            written_in: "Discord",
            avatar: "https://cdn.discordapp.com/avatars/1/abc.png",
            service: "Discord",
            outside_emoji: [
                OutsideEmoji(name: "party", picture: "https://cdn.discordapp.com/emojis/2.png"),
            ],
        ),
        by: mia,
    )
    design
}
