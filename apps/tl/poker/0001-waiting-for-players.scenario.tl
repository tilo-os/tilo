/// A table with everyone waiting for a second player.
scenario "waiting for players" -> Table {
    let t = root Table
    let grace = person("Grace")
    sit(t)
    invoke(sit(t, 3), by: grace)
    t
}
