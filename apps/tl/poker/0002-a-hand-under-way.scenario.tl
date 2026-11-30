/// A hand under way, with the person looking to act.
scenario "a hand under way" -> Table {
    let t = root Table
    let grace = person("Grace")
    sit(t, 1)
    invoke(sit(t, 3), by: grace)
    deal(t)
    t
}
